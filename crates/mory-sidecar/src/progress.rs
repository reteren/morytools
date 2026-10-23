//! Turning a sidecar's output lines into a fraction `0.0..=1.0`.

/// Real-ESRGAN-ncnn-vulkan (and Upscayl's fork of it) prints one line per
/// finished tile on stderr: `fprintf(stderr, "%.2f%%\n", ...)`. Same for the
/// waifu2x/realcugan family.
pub fn parse_percent_line(line: &str) -> Option<f32> {
    let t = line.trim();
    let num = t.strip_suffix('%')?;
    let v: f32 = num.trim().replace(',', ".").parse().ok()?;
    if v.is_finite() {
        Some((v / 100.0).clamp(0.0, 1.0))
    } else {
        None
    }
}

/// FFmpeg with `-progress pipe:1 -nostats` prints `key=value` lines. The one
/// that matters is `out_time_us` (microseconds written so far); with the
/// input duration from ffprobe it becomes a fraction. (`out_time_ms` is, despite
/// the name, also microseconds — use `out_time_us`.)
pub fn parse_ffmpeg_progress(line: &str, duration_us: u64) -> Option<f32> {
    let value = line.trim().strip_prefix("out_time_us=")?;
    let us: i64 = value.parse().ok()?;
    if duration_us == 0 || us < 0 {
        return None;
    }
    Some((us as f64 / duration_us as f64).clamp(0.0, 1.0) as f32)
}

/// `progress=end` marks the last block FFmpeg prints.
pub fn is_ffmpeg_end(line: &str) -> bool {
    line.trim() == "progress=end"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_lines() {
        assert_eq!(parse_percent_line("0.00%"), Some(0.0));
        assert_eq!(parse_percent_line("  50.00%\r"), Some(0.5));
        assert_eq!(parse_percent_line("100.00%"), Some(1.0));
        assert_eq!(parse_percent_line("12,5%"), Some(0.125));
        assert_eq!(parse_percent_line("[0 NVIDIA GeForce RTX 4070]"), None);
        assert_eq!(parse_percent_line("%"), None);
    }

    #[test]
    fn ffmpeg_lines() {
        assert_eq!(parse_ffmpeg_progress("out_time_us=5000000", 10_000_000), Some(0.5));
        assert_eq!(parse_ffmpeg_progress("out_time_us=N/A", 10), None);
        assert_eq!(parse_ffmpeg_progress("out_time_us=-1", 10), None);
        assert_eq!(parse_ffmpeg_progress("frame=10", 10), None);
        assert_eq!(parse_ffmpeg_progress("out_time_us=5", 0), None);
        assert!(is_ffmpeg_end("progress=end\n"));
    }
}
