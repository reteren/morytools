//! Spawning a sidecar, streaming its output, honouring cancel.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use mory_core::{JobContext, MoryError, MoryResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Default)]
pub struct RunOutput {
    /// Last lines of stderr, kept for the error message when the exit code is
    /// non-zero. Bounded so a chatty program cannot eat memory.
    pub stderr_tail: Vec<String>,
}

const TAIL_LINES: usize = 40;

/// Runs `program args…`, calling `on_line` for every output line, killing
/// the process when `ctx` is cancelled. Returns once the process exited.
///
/// `on_line` returns an optional progress fraction which is forwarded to
/// `ctx.progress`. Lines are split on `\n` *and* `\r`, because encoders
/// redraw their status line with carriage returns.
pub fn run(
    program: &Path,
    args: &[String],
    ctx: &JobContext,
    on_line: impl FnMut(Stream, &str) -> Option<f32>,
) -> MoryResult<RunOutput> {
    run_env(program, args, &[], ctx, on_line)
}

/// `run` with extra environment variables for the program.
pub fn run_env(
    program: &Path,
    args: &[String],
    env: &[(&str, &Path)],
    ctx: &JobContext,
    mut on_line: impl FnMut(Stream, &str) -> Option<f32>,
) -> MoryResult<RunOutput> {
    let name = program.file_stem().and_then(|s| s.to_str()).unwrap_or("sidecar").to_string();
    if !program.exists() {
        return Err(MoryError::Sidecar { tool: name, message: format!("not found: {}", program.display()) });
    }

    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.envs(env.iter().map(|(k, v)| (*k, *v)));
    hide_console(&mut cmd);

    tracing::info!(program = %program.display(), ?args, "sidecar start");
    let mut child =
        cmd.spawn().map_err(|e| MoryError::Sidecar { tool: name.clone(), message: e.to_string() })?;

    let (tx, rx) = mpsc::channel::<(Stream, String)>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(spawn_reader(out, Stream::Stdout, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(spawn_reader(err, Stream::Stderr, tx.clone()));
    }
    drop(tx);

    let mut output = RunOutput::default();
    let status = loop {
        if ctx.cancel_token().is_cancelled() {
            kill_tree(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Err(MoryError::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((stream, line)) => {
                if let Some(f) = on_line(stream, &line) {
                    ctx.progress(f);
                }
                if stream == Stream::Stderr {
                    if output.stderr_tail.len() == TAIL_LINES {
                        output.stderr_tail.remove(0);
                    }
                    output.stderr_tail.push(line);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(status) = child.try_wait()? {
                    // Drain whatever is still buffered before reporting.
                    while let Ok((stream, line)) = rx.recv_timeout(Duration::from_millis(20)) {
                        if let Some(f) = on_line(stream, &line) {
                            ctx.progress(f);
                        }
                        if stream == Stream::Stderr {
                            output.stderr_tail.push(line);
                        }
                    }
                    break status;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break child.wait()?,
        }
    };
    for r in readers {
        let _ = r.join();
    }
    // A long line can still have been on its way when the process ended.
    for (stream, line) in rx.try_iter() {
        if let Some(f) = on_line(stream, &line) {
            ctx.progress(f);
        }
        if stream == Stream::Stderr {
            output.stderr_tail.push(line);
        }
    }

    if status.success() {
        Ok(output)
    } else {
        Err(MoryError::Sidecar {
            tool: name,
            message: format!("exit {status}: {}", output.stderr_tail.join(" | ")),
        })
    }
}

fn spawn_reader(
    source: impl Read + Send + 'static,
    stream: Stream,
    tx: mpsc::Sender<(Stream, String)>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = BufReader::new(source);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            // Read up to '\n'; then split on '\r' too.
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    for part in text.split(['\r', '\n']).filter(|p| !p.trim().is_empty()) {
                        if tx.send((stream, part.to_string())).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    })
}

/// Programs that start their own worker (LibreOffice's soffice.com runs
/// soffice.bin) leave it behind on a plain kill: take the whole tree.
#[cfg(windows)]
fn kill_tree(pid: u32) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null());
    hide_console(&mut cmd);
    let _ = cmd.status();
}

#[cfg(not(windows))]
fn kill_tree(_pid: u32) {}

/// No black console window flashing up for every FFmpeg call.
#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}
