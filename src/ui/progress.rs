use crate::ui::output::{get_render_mode, RenderMode};
use console::Term;
use std::cell::Cell;
use std::time::{Duration, Instant};

const UPDATE_INTERVAL: Duration = Duration::from_millis(50);

struct DownloadProgress {
    term: Term,
    active: bool,
    rich: bool,
    started: Instant,
    last_update: Cell<Option<Instant>>,
    last_done: Cell<u64>,
    last_total: Cell<Option<u64>>,
}

impl DownloadProgress {
    fn new() -> Self {
        let term = Term::stderr();
        let active = term.is_term();
        let rich = get_render_mode() == RenderMode::Rich;
        Self {
            term,
            active,
            rich,
            started: Instant::now(),
            last_update: Cell::new(None),
            last_done: Cell::new(0),
            last_total: Cell::new(None),
        }
    }

    fn update(&self, done: u64, total: Option<u64>) {
        self.last_done.set(done);
        self.last_total.set(total);
        if !self.active {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_update.get() {
            if now.duration_since(last) < UPDATE_INTERVAL {
                return;
            }
        }
        self.last_update.set(Some(now));
        let width = self.term.size().1 as usize;
        let line = render_line(done, total, self.started.elapsed(), false, width, self.rich);
        let _ = self.term.clear_line();
        let _ = self.term.write_str(&line);
    }

    fn finish(&self) {
        if !self.active {
            return;
        }
        let done = self.last_done.get();
        let total = self.last_total.get();
        // If total is known show it as 100%; if not, treat done bytes as the total.
        let display_total = total.or(if done > 0 { Some(done) } else { None });
        let width = self.term.size().1 as usize;
        let line = render_line(
            done,
            display_total,
            self.started.elapsed(),
            true,
            width,
            self.rich,
        );
        let _ = self.term.clear_line();
        let _ = self.term.write_str(&line);
        let _ = self.term.write_line("");
    }
}

impl Drop for DownloadProgress {
    fn drop(&mut self) {
        // Safety net: if finish() was not called (e.g. on error), clear the partial line.
        if self.active && self.last_update.get().is_some() {
            let _ = self.term.clear_line();
        }
    }
}

/// Download `url` to `dest`: a `Downloading <file>` step, then a progress line on
/// stderr. Every command that downloads goes through here, so all downloads look
/// the same. On failure the partial line is cleared (by `Drop`) instead of being
/// drawn as finished.
pub fn download(url: &str, dest: &std::path::Path) -> anyhow::Result<()> {
    use anyhow::Context;
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    crate::ui::output::print_step_start("Downloading", &name);
    let progress = DownloadProgress::new();
    let mut cb = |done, total| progress.update(done, total);
    crate::http::download(url, dest, Some(&mut cb as &mut dyn FnMut(u64, Option<u64>)))
        .with_context(|| format!("download {url}"))?;
    progress.finish();
    Ok(())
}

/// Speed is only shown once there's enough data for it to mean something.
const MIN_ELAPSED_FOR_RATE: Duration = Duration::from_millis(300);

/// Widest bar drawn; narrower terminals get a shorter one.
const MAX_BAR: usize = 30;
/// Widest size string `fmt_in_unit` makes (`1023.9 MB`).
const SIZE_W: usize = 9;

/// One progress line, e.g.
///   `  ▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬   27%     4.1 MB / 14.8 MB     8.2 MB/s    1s left`
///   `  ▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬  100%    14.8 MB / 14.8 MB     9.1 MB/s  in 1.6s`
/// The bar comes first and every field after it has a fixed width, so the bar
/// starts in the same column and has the same length for every download,
/// whatever the file size, and nothing shifts while one runs.
/// The rich bar uses `▬`, which is one cell wide in every terminal (unlike
/// `━`/`░`, which some terminals draw two cells wide, wrapping the line).
fn render_line(
    done: u64,
    total: Option<u64>,
    elapsed: Duration,
    finished: bool,
    term_width: usize,
    rich: bool,
) -> String {
    let secs = elapsed.as_secs_f64();
    let rate = (elapsed >= MIN_ELAPSED_FOR_RATE && done > 0).then(|| done as f64 / secs);
    let rate_str = rate
        .map(|r| format!("{}/s", fmt_bytes(r as u64)))
        .unwrap_or_default();
    let total = total.filter(|&t| t > 0);

    let (pct, sizes) = match total {
        Some(t) => (
            ((done as f64 / t as f64) * 100.0).min(100.0) as u32,
            format!(
                "{:>SIZE_W$} / {:<SIZE_W$}",
                fmt_in_unit(done, t),
                fmt_in_unit(t, t)
            ),
        ),
        None => (
            0,
            format!("{:>SIZE_W$} / {:<SIZE_W$}", fmt_bytes(done), "?"),
        ),
    };
    let pct_str = if total.is_some() {
        format!("{pct:>3}%")
    } else {
        "    ".to_string()
    };
    let tail = if finished {
        format!("in {}", fmt_duration(secs))
    } else {
        match (rate, total) {
            (Some(r), Some(t)) if r > 0.0 => {
                format!("{} left", fmt_duration(t.saturating_sub(done) as f64 / r))
            }
            _ => String::new(),
        }
    };
    let fields = format!("  {pct_str}  {sizes}  {rate_str:>11}  {tail:>9}");

    // Size the bar from the full fixed-width field text (not the trimmed line),
    // so it is the same length on every line in a given terminal.
    let bar_w = term_width.saturating_sub(2 + fields.len()).min(MAX_BAR);
    if bar_w <= 2 {
        // Narrow terminal: drop the bar, keep the numbers.
        return format!("  {}", fields.trim()).trim_end().to_string();
    }
    let filled = if total.is_some() {
        (pct as usize * bar_w / 100).min(bar_w)
    } else {
        0
    };
    let empty = bar_w - filled;
    let bar = if rich {
        format!(
            "{}{}",
            // The two halves differ only by color, so gate it on stderr (where
            // the bar is drawn), not on stdout as `style` does by default.
            console::style("▬".repeat(filled)).for_stderr().cyan(),
            console::style("▬".repeat(empty)).for_stderr().dim()
        )
    } else {
        format!("[{}{}]", "#".repeat(filled), "-".repeat(empty))
    };
    format!("  {bar}{fields}").trim_end().to_string()
}

/// `bytes` in the unit `reference` would be shown in, so `done` and `total`
/// read alike (`4.1 MB / 14.8 MB`, never `900.0 KB / 14.8 MB`).
fn fmt_in_unit(bytes: u64, reference: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if reference < 1024 {
        format!("{bytes} B")
    } else if reference < 1024 * 1024 {
        format!("{:.1} KB", b / KB)
    } else if reference < 1024 * 1024 * 1024 {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

/// `0.4s`, `12s`, `3m05s`.
fn fmt_duration(secs: f64) -> String {
    if secs < 10.0 {
        format!("{secs:.1}s")
    } else if secs < 60.0 {
        format!("{}s", secs.round() as u64)
    } else {
        let s = secs.round() as u64;
        format!("{}m{:02}s", s / 60, s % 60)
    }
}

pub fn fmt_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_bytes_ranges() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(1023), "1023 B");
        assert_eq!(fmt_bytes(1024), "1.0 KB");
        assert_eq!(fmt_bytes(1536), "1.5 KB");
        assert_eq!(fmt_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(fmt_bytes(1024 * 1024 * 10), "10.0 MB");
        assert_eq!(fmt_bytes(1024 * 1024 * 1024), "1.00 GB");
    }

    const NO_TIME: Duration = Duration::ZERO;

    #[test]
    fn render_line_with_known_total() {
        let line = render_line(512 * 1024, Some(1024 * 1024), NO_TIME, false, 80, false);
        assert!(line.starts_with("  ["), "got: {line}");
        assert!(line.contains("0.5 MB / 1.0 MB"), "got: {line}");
        assert!(line.contains(" 50%"), "got: {line}");
    }

    #[test]
    fn render_line_width_is_stable_while_downloading() {
        // Prefix and total length must not change between first and last byte,
        // or the bar would jump around.
        let total = 45 * 1024 * 1024u64;
        let t = Duration::from_secs(2);
        let lines: Vec<String> = [0, total / 100, total / 2, total - 1]
            .iter()
            .map(|&d| render_line(d, Some(total), t, false, 100, false))
            .collect();
        let bar_at = |s: &str| s.find('[').unwrap();
        for l in &lines {
            assert_eq!(bar_at(l), bar_at(&lines[0]), "bar moved: {l:?}");
        }
    }

    #[test]
    fn render_line_layout_is_the_same_for_any_file_size() {
        // Downloads of very different sizes, one after another (as in `dot
        // upgrade`): the bar, the percentage and the speed must line up.
        let t = Duration::from_secs(2);
        let kb = 1024u64;
        let lines: Vec<String> = [
            (300, 900),
            (400 * kb, 900 * kb),
            (4 * kb * kb, 15 * kb * kb),
            (900 * kb * kb, 1000 * kb * kb),
            (2 * kb * kb * kb, 3 * kb * kb * kb),
        ]
        .iter()
        .map(|&(d, total)| render_line(d, Some(total), t, false, 120, false))
        .collect();
        let col = |s: &str, c: char| s.find(c).unwrap();
        for l in &lines {
            assert_eq!(
                col(l, ']'),
                col(&lines[0], ']'),
                "bar length differs: {l:?}"
            );
            assert_eq!(col(l, '%'), col(&lines[0], '%'), "percent moved: {l:?}");
            assert_eq!(col(l, '/'), col(&lines[0], '/'), "sizes moved: {l:?}");
        }
        // Finished lines keep the same layout as running ones.
        let done = render_line(900, Some(900), t, true, 120, false);
        assert_eq!(col(&done, ']'), col(&lines[0], ']'), "got: {done:?}");
    }

    #[test]
    fn render_line_rich_bar_has_only_narrow_glyphs() {
        let line = render_line(1024, Some(2048), NO_TIME, false, 80, true);
        let plain = console::strip_ansi_codes(&line);
        assert!(plain.contains('▬'), "got: {plain}");
        assert!(!plain.contains('━') && !plain.contains('░'), "got: {plain}");
    }

    #[test]
    fn render_line_shows_speed_and_time_left() {
        let mb = 1024 * 1024u64;
        let line = render_line(
            4 * mb,
            Some(10 * mb),
            Duration::from_secs(2),
            false,
            120,
            false,
        );
        assert!(line.contains("2.0 MB/s"), "got: {line}");
        assert!(line.contains("3.0s left"), "got: {line}");
    }

    #[test]
    fn render_line_finished_shows_elapsed() {
        let mb = 1024 * 1024u64;
        let line = render_line(
            10 * mb,
            Some(10 * mb),
            Duration::from_secs(4),
            true,
            120,
            false,
        );
        assert!(line.contains("100%"), "got: {line}");
        assert!(line.contains("in 4.0s"), "got: {line}");
    }

    #[test]
    fn render_line_narrow_terminal_drops_bar() {
        let line = render_line(512, Some(1024), NO_TIME, false, 20, false);
        assert!(!line.contains('['), "got: {line}");
        assert!(line.contains("50%"), "got: {line}");
    }

    #[test]
    fn render_line_without_total() {
        let line = render_line(2 * 1024 * 1024, None, NO_TIME, false, 80, false);
        assert!(line.contains("2.0 MB / ?"), "got: {line}");
    }

    #[test]
    fn render_line_zero_total_falls_back() {
        let line = render_line(4096, Some(0), NO_TIME, false, 80, false);
        assert!(line.contains("4.0 KB / ?"), "got: {line}");
    }

    #[test]
    fn fmt_duration_ranges() {
        assert_eq!(fmt_duration(0.44), "0.4s");
        assert_eq!(fmt_duration(12.4), "12s");
        assert_eq!(fmt_duration(185.0), "3m05s");
    }
}
