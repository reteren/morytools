//! The batch queue (Phase 12): many files through one tool at once.
//!
//! Every file goes into a *lane* by what it loads: the processor, the
//! graphics card, the shared Remove-background model, FFmpeg, or a pack
//! that must run alone (LibreOffice shares one profile, Calibre and Inkscape
//! eat a whole machine each). A lane runs as many files at a time as it can
//! hold; the lanes themselves run side by side, so a mixed batch keeps the
//! processor and the card busy together.
//!
//! The policy (which file goes where) lives in `mory_tools::batch`; this
//! module has the lanes, their sizes and a scheduler for the headless quick
//! actions. The window runs the same lanes in `src/lib/batch.svelte.ts`,
//! with the sizes from here (`batch_plan`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lane {
    /// Pure computation in this process: one file per core (up to 8, so a
    /// batch of huge photos does not hold dozens of them in memory).
    Cpu,
    /// The graphics card through an external program (Real-ESRGAN): one at a
    /// time, it already takes the whole card.
    Gpu,
    /// The Remove-background model, one session shared in process: two, so
    /// one file decodes and encodes while the other is in the model.
    Model,
    /// FFmpeg: it threads by itself, and NVENC takes a few sessions.
    Media,
    /// A pack that cannot run twice at once (LibreOffice, Calibre, Inkscape…).
    Single,
}

impl Lane {
    pub const ALL: [Lane; 5] = [Lane::Cpu, Lane::Gpu, Lane::Model, Lane::Media, Lane::Single];

    /// How many files of this lane run at a time on a machine with `cores`.
    pub fn capacity(self, cores: usize) -> usize {
        match self {
            Lane::Cpu => cores.clamp(1, 8),
            Lane::Gpu | Lane::Single => 1,
            Lane::Model | Lane::Media => 2,
        }
    }
}

/// Logical cores of this machine (2 when it cannot be told).
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get())
}

/// Every lane's size on this machine, for the window's queue.
pub fn capacities() -> BTreeMap<Lane, usize> {
    let cores = cores();
    Lane::ALL.iter().map(|&lane| (lane, lane.capacity(cores))).collect()
}

/// Runs `work` on every item, at most `capacity(lane)` of a lane at a time,
/// all lanes side by side; blocks until all are done. Results come back in
/// the items' order. Cancelling is the work's business (a `JobContext`).
pub fn run_lanes<T: Sync, R: Send>(
    items: &[T],
    lane_of: impl Fn(&T) -> Lane,
    capacity: impl Fn(Lane) -> usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let mut groups: BTreeMap<Lane, Vec<usize>> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        groups.entry(lane_of(item)).or_default().push(i);
    }
    let groups: Vec<(Lane, Vec<usize>)> = groups.into_iter().collect();
    let counters: Vec<AtomicUsize> = groups.iter().map(|_| AtomicUsize::new(0)).collect();
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for ((lane, indices), next) in groups.iter().zip(&counters) {
            let workers = capacity(*lane).max(1).min(indices.len());
            for _ in 0..workers {
                let (results, work) = (&results, &work);
                scope.spawn(move || loop {
                    let k = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&i) = indices.get(k) else { break };
                    let r = work(&items[i]);
                    results.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r);
                });
            }
        }
    });
    results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .map(|r| r.expect("every item is worked on exactly once"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::Duration;

    #[test]
    fn capacities_follow_the_machine() {
        assert_eq!(Lane::Cpu.capacity(1), 1);
        assert_eq!(Lane::Cpu.capacity(6), 6);
        assert_eq!(Lane::Cpu.capacity(32), 8);
        assert_eq!(Lane::Gpu.capacity(32), 1);
        assert_eq!(Lane::Single.capacity(32), 1);
        assert_eq!(Lane::Model.capacity(32), 2);
        assert_eq!(capacities().len(), Lane::ALL.len());
    }

    #[test]
    fn lanes_never_run_more_than_they_hold_and_keep_order() {
        let items: Vec<(usize, Lane)> =
            (0..40).map(|i| (i, if i % 3 == 0 { Lane::Gpu } else { Lane::Cpu })).collect();
        let running: Mutex<HashMap<Lane, (usize, usize)>> = Mutex::new(HashMap::new());
        let out = run_lanes(
            &items,
            |item| item.1,
            |lane| if lane == Lane::Cpu { 3 } else { 1 },
            |item| {
                {
                    let mut r = running.lock().unwrap();
                    let e = r.entry(item.1).or_insert((0, 0));
                    e.0 += 1;
                    e.1 = e.1.max(e.0);
                }
                std::thread::sleep(Duration::from_millis(3));
                running.lock().unwrap().get_mut(&item.1).unwrap().0 -= 1;
                item.0 * 2
            },
        );
        assert_eq!(out, (0..40).map(|i| i * 2).collect::<Vec<_>>());
        let r = running.lock().unwrap();
        assert_eq!(r[&Lane::Gpu].1, 1, "the card runs one file at a time");
        assert!(r[&Lane::Cpu].1 <= 3, "the processor lane never exceeds its size");
        assert!(r[&Lane::Cpu].1 >= 2, "the processor lane runs files side by side");
    }

    #[test]
    fn empty_batch_is_fine() {
        let out: Vec<u8> = run_lanes(&[] as &[u8], |_| Lane::Cpu, |_| 4, |_| 0);
        assert!(out.is_empty());
    }
}
