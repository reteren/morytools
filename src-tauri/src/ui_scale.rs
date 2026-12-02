//! Page zoom for screens too small for the layout (D-098).
//!
//! The layout is drawn for at least 1180 × 810 CSS px (D-058). Windows scale
//! makes a screen smaller in those units: a 1080p laptop at 150 % has about
//! 1280 × 688 of work area, so the window ran off the bottom of the screen.
//! There the whole page is zoomed out, the way a browser zooms: CSS px,
//! layout, hit areas and every tool stay exactly as they are, only drawn
//! smaller, just enough to fit. The zoom follows the monitor the window is on
//! (its Windows scale and work area) and never the window's own size, so
//! dragging the window's edge never shrinks the page.

use std::sync::atomic::{AtomicU64, Ordering};

use tauri::{PhysicalSize, WebviewWindow, WindowEvent};

/// The smallest page the layout is drawn for, in CSS px (D-058).
pub const MIN_PAGE: (f64, f64) = (1180.0, 810.0);

/// Below this the text is too small to read; a screen that would need less
/// gets this zoom and a window that runs past its edge, as before D-098.
const MIN_ZOOM: f64 = 0.5;

/// The zoom in effect, as `f64` bits; 0 until the first `fit`.
static ZOOM: AtomicU64 = AtomicU64::new(0);

/// Zoom that fits a `MIN_PAGE` page into `area` (physical px) at Windows
/// scale `scale`, leaving `border` physical px for the window's invisible
/// resize borders. 1.0 when the page fits as it is; rounded down to hundredths
/// so the window never ends a pixel past the screen.
pub fn zoom_for(area: (u32, u32), scale: f64, border: (u32, u32)) -> f64 {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let w = f64::from(area.0.saturating_sub(border.0)) / (MIN_PAGE.0 * scale);
    let h = f64::from(area.1.saturating_sub(border.1)) / (MIN_PAGE.1 * scale);
    let fit = w.min(h).min(1.0);
    ((fit * 100.0).floor() / 100.0).max(MIN_ZOOM)
}

/// Zooms the main window for its monitor before it is first shown, and again
/// whenever it moves to another monitor or Windows changes the scale.
pub fn install(window: &WebviewWindow) {
    fit(window, true);
    let w = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. }) {
            // Later on the event loop: on a scale change tao resizes the
            // window itself after this handler, which would undo ours.
            let again = w.clone();
            let _ = w.run_on_main_thread(move || fit(&again, false));
        }
    });
}

fn fit(window: &WebviewWindow, first: bool) {
    let monitor = match window.current_monitor() {
        Ok(Some(m)) => m,
        _ => match window.primary_monitor() {
            Ok(Some(m)) => m,
            _ => return,
        },
    };
    let scale = monitor.scale_factor();
    let area = work_area(monitor.work_area().size, scale);
    let border = borders(window);
    let zoom = zoom_for(area, scale, border);
    let previous = f64::from_bits(ZOOM.load(Ordering::Relaxed));
    if !first && (zoom - previous).abs() < 0.005 {
        return;
    }
    ZOOM.store(zoom.to_bits(), Ordering::Relaxed);
    tracing::info!("page zoom {zoom} (scale {scale}, work area {}x{})", area.0, area.1);
    if let Err(e) = window.set_zoom(zoom) {
        tracing::warn!("page zoom: {e}");
    }

    // The page itself, in physical px, at this zoom. Rounded up: 810 × 0.81
    // = 656.1 px rounded to 656 left the page 809.9 CSS px tall.
    let page = PhysicalSize::new(
        (MIN_PAGE.0 * zoom * scale).ceil() as u32,
        (MIN_PAGE.1 * zoom * scale).ceil() as u32,
    );
    // tao applies the minimum to the whole window rect, invisible resize
    // borders included (author, 2.4.1): add the borders back.
    let _ = window.set_min_size(Some(PhysicalSize::new(page.width + border.0, page.height + border.1)));

    let maximized = window.is_maximized().unwrap_or(false) || window.is_fullscreen().unwrap_or(false);
    if maximized {
        return;
    }
    if first {
        // tauri.conf.json opens the window at 1180 × 810 logical, which on
        // a small screen is taller than the screen: open it at the page size.
        let work = monitor.work_area();
        if zoom < 1.0 {
            let _ = window.set_size(page);
            center(window, work, PhysicalSize::new(page.width + border.0, page.height + border.1));
        }
        tracing::info!(
            "window at {:?} size {:?}; work area at {:?} size {:?}",
            window.outer_position().ok(),
            window.outer_size().ok(),
            work.position,
            work.size
        );
    } else if let (Ok(inner), Ok(outer)) = (window.inner_size(), window.outer_size()) {
        if outer.width > area.0 || outer.height > area.1 {
            // Windows scale raised while running, or a smaller screen: the
            // window keeps its size in logical px and runs off the screen.
            let _ = window.set_size(page);
        } else if inner.width < page.width || inner.height < page.height {
            // From a small screen to a bigger one: the page grows back to 1:1
            // and the window with it, so the layout never gets less than its
            // minimum.
            let _ = window
                .set_size(PhysicalSize::new(inner.width.max(page.width), inner.height.max(page.height)));
        }
    }
}

/// Centres a window of `outer` size in the work area. On a Mac `set_size`
/// takes effect later, and `center()` used the old size: the 1180 px window
/// opened at x = −78 on a 1024 px screen (CI, macOS 15).
#[cfg(target_os = "macos")]
fn center(window: &WebviewWindow, work: &tauri::PhysicalRect<i32, u32>, outer: PhysicalSize<u32>) {
    let x = work.position.x + (work.size.width.saturating_sub(outer.width) / 2) as i32;
    let y = work.position.y + (work.size.height.saturating_sub(outer.height) / 2) as i32;
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
}

#[cfg(not(target_os = "macos"))]
fn center(window: &WebviewWindow, _work: &tauri::PhysicalRect<i32, u32>, _outer: PhysicalSize<u32>) {
    let _ = window.center();
}

/// Width and height of the window's invisible resize borders, physical px.
fn borders(window: &WebviewWindow) -> (u32, u32) {
    match (window.outer_size(), window.inner_size()) {
        (Ok(outer), Ok(inner)) => {
            (outer.width.saturating_sub(inner.width), outer.height.saturating_sub(inner.height))
        }
        _ => (0, 0),
    }
}

/// The monitor's work area, physical px. Debug builds take
/// `MORY_WORK_AREA=<w>x<h>` (logical px) instead, to try a laptop screen on a
/// big monitor.
fn work_area(size: PhysicalSize<u32>, scale: f64) -> (u32, u32) {
    #[cfg(debug_assertions)]
    if let Some((w, h)) = std::env::var("MORY_WORK_AREA").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?))
    }) {
        return ((w * scale).round() as u32, (h * scale).round() as u32);
    }
    let _ = scale;
    (size.width, size.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Work area of a monitor with a 48 px (at 100 %) taskbar, physical px.
    fn screen(w: u32, h: u32, scale: f64) -> (u32, u32) {
        (w, h - (48.0 * scale).round() as u32)
    }

    #[test]
    fn big_screens_keep_the_page_as_it_is() {
        assert_eq!(zoom_for(screen(1920, 1080, 1.0), 1.0, (0, 0)), 1.0);
        assert_eq!(zoom_for(screen(1920, 1080, 1.25), 1.25, (0, 0)), 1.0);
        assert_eq!(zoom_for(screen(2560, 1440, 1.5), 1.5, (16, 8)), 1.0);
        assert_eq!(zoom_for(screen(3840, 2160, 1.5), 1.5, (16, 8)), 1.0);
        assert_eq!(zoom_for(screen(3840, 2160, 2.0), 2.0, (16, 8)), 1.0);
    }

    #[test]
    fn a_laptop_at_150_percent_zooms_out_just_enough() {
        let area = screen(1920, 1080, 1.5);
        let zoom = zoom_for(area, 1.5, (0, 0));
        assert_eq!(zoom, 0.82);
        // The page at that zoom fits the work area, and 0.01 more would not.
        assert!(MIN_PAGE.1 * zoom * 1.5 <= f64::from(area.1));
        assert!(MIN_PAGE.1 * (zoom + 0.01) * 1.5 > f64::from(area.1));
    }

    #[test]
    fn small_and_very_scaled_screens() {
        // 1366 × 768 at 100 %: a little short of 810.
        assert_eq!(zoom_for(screen(1366, 768, 1.0), 1.0, (0, 0)), 0.88);
        // 1080p at 175 %.
        assert_eq!(zoom_for(screen(1920, 1080, 1.75), 1.75, (0, 0)), 0.7);
        // The resize borders come off the area too.
        assert!(zoom_for(screen(1920, 1080, 1.5), 1.5, (16, 24)) < 0.82);
    }

    #[test]
    fn never_below_the_floor_or_broken_by_a_bad_scale() {
        assert_eq!(zoom_for((640, 480), 2.0, (0, 0)), MIN_ZOOM);
        assert_eq!(zoom_for((0, 0), 1.0, (100, 100)), MIN_ZOOM);
        assert_eq!(zoom_for(screen(1920, 1080, 1.0), 0.0, (0, 0)), 1.0);
        assert_eq!(zoom_for(screen(1920, 1080, 1.0), f64::NAN, (0, 0)), 1.0);
    }
}
