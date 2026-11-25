//! The scripts' `check` and the `TIMING` format: `PASS:`/`FAIL:` lines, a failure count that becomes the exit code, and
//! `TIMING` lines for `gate all` (timing.rs).
//!
//! `gate all` counts the lines containing `PASS` or `FAIL` in a stage's log, so nothing else the runner prints
//! may contain either word (section names included).

use std::fmt::Display;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static FAILURES: AtomicU32 = AtomicU32::new(0);
static SKIPS: AtomicU32 = AtomicU32::new(0);

/// Prints `SKIP: label` and counts it: a case the machine refused to run (no foreground, say). A stage with a skip
/// and no failure ends `skipped`, never `ok`, and exits 3, so a run that checked nothing cannot read as a pass. The
/// one way to print `SKIP:` (`only_skip_prints_skip` holds the gate's sources to it).
pub fn skip(label: &str) {
    println!("SKIP: {label}");
    SKIPS.fetch_add(1, Ordering::SeqCst);
}

pub fn skips() -> u32 {
    SKIPS.load(Ordering::SeqCst)
}

/// `PASS: label` (the old scripts/lib.sh `check`).
pub fn pass_line(label: &str) -> String {
    format!("PASS: {label}")
}

/// `FAIL: label: got [got], wanted [want]` (the old scripts/lib.sh `check`).
pub fn fail_eq_line(label: &str, want: &dyn Display, got: &dyn Display) -> String {
    format!("FAIL: {label}: got [{got}], wanted [{want}]")
}

/// `FAIL: label` (headless-smoke-test.sh `failed`, a check with no got/wanted pair).
pub fn fail_line(label: &str) -> String {
    format!("FAIL: {label}")
}

/// Prints `PASS: label` or `FAIL: label`; a failure is counted and the run goes on (the scripts use `set -u`, not
/// `-e`).
pub fn check(label: &str, ok: bool) -> bool {
    if ok {
        println!("{}", pass_line(label));
    } else {
        println!("{}", fail_line(label));
        FAILURES.fetch_add(1, Ordering::SeqCst);
    }
    ok
}

/// `check` of `want == got`, printing both on a failure.
pub fn check_eq<T: PartialEq + Display>(label: &str, want: T, got: T) -> bool {
    let ok = want == got;
    if ok {
        println!("{}", pass_line(label));
    } else {
        println!("{}", fail_eq_line(label, &want, &got));
        FAILURES.fetch_add(1, Ordering::SeqCst);
    }
    ok
}

/// `check_eq` for values that only print with `{:?}` (an `Option`, a `Vec`, a tuple).
pub fn check_is<T: PartialEq + std::fmt::Debug>(label: &str, want: T, got: T) -> bool {
    let ok = want == got;
    if ok {
        println!("{}", pass_line(label));
    } else {
        println!("FAIL: {label}: got {got:?}, wanted {want:?}");
        FAILURES.fetch_add(1, Ordering::SeqCst);
    }
    ok
}

/// Counts a failure the runner detected itself (a timeout, a launch error) after printing its own `FAIL:` line.
pub fn note_failure() {
    FAILURES.fetch_add(1, Ordering::SeqCst);
}

pub fn failures() -> u32 {
    FAILURES.load(Ordering::SeqCst)
}

/// The process exit code: 1 when a check failed, else 3 when a case was skipped, else 0.
pub fn exit_code() -> std::process::ExitCode {
    std::process::ExitCode::from(exit_value(failures(), skips()))
}

fn exit_value(failures: u32, skips: u32) -> u8 {
    if failures > 0 {
        1
    } else if skips > 0 {
        3
    } else {
        0
    }
}

/// `TIMING <name> <secs>.<ms> <start epoch>`, the `TIMING` format timing.rs reads: whole seconds, then
/// the milliseconds truncated (not rounded) to 3 digits, then the step's start in whole epoch seconds.
pub fn timing_line(name: &str, elapsed: Duration, start_epoch: u64) -> String {
    let us = elapsed.as_micros();
    format!("TIMING {name} {}.{:03} {start_epoch}", us / 1_000_000, us % 1_000_000 / 1000)
}

/// A timed step: prints its `TIMING` line when dropped (also on a panic or an early return, like the old
/// scripts' EXIT trap). `Marks` opens one after another.
pub struct Section {
    name: String,
    t0: Instant,
    epoch: u64,
}

impl Section {
    /// `name` is one word and must not contain PASS or FAIL.
    pub fn start(name: &str) -> Section {
        debug_assert!(!name.contains("PASS") && !name.contains("FAIL") && !name.contains(char::is_whitespace));
        let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Section { name: name.to_string(), t0: Instant::now(), epoch }
    }
}

impl Drop for Section {
    fn drop(&mut self) {
        println!("{}", timing_line(&self.name, self.t0.elapsed(), self.epoch));
    }
}

/// Replaces the verdict words, so a log line that happens to contain one is not counted by gate all.
pub(crate) fn no_verdict_words(text: &str) -> String {
    text.replace("PASS", "P-ASS").replace("FAIL", "F-AIL")
}

/// The timing marks: opening one ends the previous, `end` closes the last.
#[derive(Default)]
pub struct Marks(Option<Section>);

impl Marks {
    pub fn mark(&mut self, name: &str) {
        drop(self.0.take());
        self.0 = Some(Section::start(name));
    }

    pub fn end(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_match_the_scripts() {
        assert_eq!(pass_line("a card"), "PASS: a card");
        assert_eq!(fail_line("a card"), "FAIL: a card");
        assert_eq!(fail_eq_line("count", &3, &5), "FAIL: count: got [5], wanted [3]");
        assert_eq!(fail_eq_line("url", &"a", &""), "FAIL: url: got [], wanted [a]");
    }

    #[test]
    fn timing_line_truncates_to_milliseconds() {
        assert_eq!(
            timing_line("setup", Duration::from_micros(1_234_999), 1_760_000_000),
            "TIMING setup 1.234 1760000000"
        );
        assert_eq!(timing_line("run1-link", Duration::from_micros(61_000_000), 5), "TIMING run1-link 61.000 5");
        assert_eq!(timing_line("x", Duration::from_micros(999), 0), "TIMING x 0.000 0");
        assert_eq!(timing_line("x", Duration::from_micros(5_000), 0), "TIMING x 0.005 0");
    }

    #[test]
    fn a_mark_on_empty_marks_opens_a_section() {
        let mut m = Marks::default();
        assert!(m.0.is_none());
        m.mark("a");
        assert_eq!(m.0.as_ref().map(|s| s.name.as_str()), Some("a"));
        m.mark("b");
        assert_eq!(m.0.as_ref().map(|s| s.name.as_str()), Some("b"));
        m.end();
        assert!(m.0.is_none());
        m.mark("c");
        assert_eq!(m.0.as_ref().map(|s| s.name.as_str()), Some("c"), "a mark after end opens a section");
    }

    #[test]
    fn diagnostics_never_carry_the_verdict_words() {
        let t = no_verdict_words("PASS: x\nFAIL: y");
        assert!(!t.contains("PASS") && !t.contains("FAIL"));
    }

    #[test]
    fn a_failed_check_is_counted() {
        let before = failures();
        assert!(check("passes", true));
        assert_eq!(failures(), before);
        assert!(!check_eq("fails on purpose in the unit test", 1, 2));
        assert!(failures() > before);
    }

    #[test]
    fn a_skip_without_a_failure_exits_3() {
        assert_eq!((exit_value(0, 0), exit_value(0, 2), exit_value(1, 2), exit_value(1, 0)), (0, 3, 1, 1));
    }

    #[test]
    fn only_skip_prints_skip() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("check.rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    if text.contains("\"SKIP:") {
                        offenders.push(p.display().to_string());
                    }
                }
            }
        }
        assert!(offenders.is_empty(), "print skips through check::skip: {offenders:?}");
    }
}
