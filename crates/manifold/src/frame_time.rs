//! The one clock everything drawn runs on: egui's frame time (`egui::Context::time`), in seconds. A live window's is
//! the wall clock at the frame's start (egui-winit sets it). A headless window's steps `HEADLESS_FRAME_STEP` a frame
//! whatever the wall clock did, so anything timed (egui's fades, tooltips and scroll easing; the camera's ease and
//! glide; the view transition; toasts) depends only on how many frames the debug commands drew, and two runs of one
//! script draw the same pictures. Timers that wait on the outside world (an engine's first frame, a trail move, a
//! fetch, a click's double-click window) stay on the wall clock.

use std::time::Duration;

/// How far a headless frame moves the clock: one frame of a 60 Hz display.
pub(crate) const HEADLESS_FRAME_STEP: f32 = 1.0 / 60.0;

/// A headless frame's input: no time of its own, so egui takes the last frame's plus `predicted_dt`.
pub(crate) fn step_headless(raw_input: &mut egui::RawInput) {
    raw_input.time = None;
    raw_input.predicted_dt = HEADLESS_FRAME_STEP;
}

/// The time the frame about to run on `raw_input` will have (egui's rule in `InputState::begin_pass`).
pub(crate) fn of_input(ctx: &egui::Context, raw_input: &egui::RawInput) -> f64 {
    raw_input.time.unwrap_or_else(|| ctx.time() + f64::from(raw_input.predicted_dt))
}

/// How long it is from frame time `start` to frame time `now`, never negative.
pub(crate) fn since(start: f64, now: f64) -> Duration {
    Duration::from_secs_f64((now - start).max(0.0))
}

/// Eased progress from 0 at `start` to 1 once `duration` has passed: smoothstep, so it eases in and out rather than
/// moving at a constant speed.
pub(crate) fn smoothstep(start: f64, now: f64, duration: Duration) -> f32 {
    let t = (since(start, now).as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_frames_step_the_clock_whatever_the_wall_clock_says() {
        let ctx = egui::Context::default();
        let mut times = Vec::new();
        for wall in [0.0, 5.0, 5.001, 90.0] {
            let mut input = egui::RawInput { time: Some(wall), ..Default::default() };
            step_headless(&mut input);
            let expected = of_input(&ctx, &input);
            ctx.run_ui(input, |_| {}).textures_delta.clear();
            assert_eq!(ctx.time(), expected, "of_input predicts the frame's time");
            times.push(ctx.time());
        }
        let steps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps.iter().all(|s| (s - f64::from(HEADLESS_FRAME_STEP)).abs() < 1e-9), "{steps:?}");
    }

    /// Drawing files that read the wall clock, and how many times: each read waits on the outside world, not on what is
    /// drawn. Only shrinks; a new read in a drawing file uses frame time (`egui::Context::time`) instead.
    const WALL_CLOCK_ALLOWED: &[(&str, usize)] = &[
        ("card/tab_body.rs", 1), // an engine's unresponsive deadline
        ("chrome_ui.rs", 2),     // the failure notices' merge window, which waits on engines' failures arriving
        ("node_menu.rs", 1),     // the same unresponsive deadline
        ("settings/page.rs", 3), // the last save's age, the disk-size cache's age, a screenshot's file name
    ];

    /// A file that draws (names `egui::Ui` or `egui::Painter`) times what it draws on frame time, so a headless shot of
    /// it repeats.
    #[test]
    fn drawing_files_read_frame_time_not_the_wall_clock() {
        let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        for path in crate::src_scan::src_files() {
            let rel = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
            if rel.ends_with("tests.rs") || rel.contains("/tests/") || rel == "frame_time.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let prod = text.split("#[cfg(test)]").next().unwrap_or_default();
            if !["egui::Ui", "egui::Painter"].iter().any(|t| prod.contains(t)) {
                continue;
            }
            let reads =
                ["Instant::now()", "SystemTime::now()", ".elapsed()"].iter().map(|n| prod.matches(n).count()).sum();
            if reads > 0 {
                found.push((rel, reads));
            }
        }
        found.sort();
        let allowed: Vec<(String, usize)> = WALL_CLOCK_ALLOWED.iter().map(|(p, n)| (p.to_string(), *n)).collect();
        assert_eq!(found, allowed, "drawing files reading the wall clock (path, reads)");
    }

    #[test]
    fn smoothstep_runs_from_zero_to_one_and_holds() {
        let d = Duration::from_millis(200);
        assert_eq!(smoothstep(10.0, 9.0, d), 0.0, "before the start");
        assert_eq!(smoothstep(10.0, 10.1, d), 0.5);
        assert_eq!(smoothstep(10.0, 10.2, d), 1.0);
        assert_eq!(smoothstep(10.0, 11.0, d), 1.0);
    }
}
