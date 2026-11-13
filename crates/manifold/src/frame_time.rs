//! The one clock everything drawn runs on: egui's frame time (`egui::Context::time`), in seconds. A live window's is
//! the wall clock at the frame's start (egui-winit sets it). A headless window's moves only in the frames the debug
//! commands ask for: `HEADLESS_FRAME_STEP` each, plus whatever a `SLEEP` slept. A frame an engine or the OS caused
//! holds it. So anything timed (egui's fades, tooltips and scroll easing; the camera's ease and glide; the view
//! transition; toasts) depends only on the script, and two runs of one script draw the same pictures. Timers that wait
//! on the outside world (an engine's first frame, a trail move, a fetch, failures merging into one toast) stay on the
//! wall clock.
//!
//! An animation starts when it is asked for, on this clock (`now`): between frames a live window's clock runs on from
//! its last frame, which may be seconds old after an idle wait.

use std::time::Duration;

/// How far an asked-for headless frame moves the clock: one frame of a 60 Hz display.
pub(crate) const HEADLESS_FRAME_STEP: f64 = 1.0 / 60.0;

/// A headless frame's input: the last frame's time moved by `step`, which is `None` (held) for a frame the debug
/// commands didn't ask for, so those move nothing timed however many of them the machine had time for.
pub(crate) fn headless_input(ctx: &egui::Context, raw_input: &mut egui::RawInput, step: Option<f64>) {
    raw_input.time = Some(ctx.time() + step.unwrap_or(0.0));
    raw_input.predicted_dt = HEADLESS_FRAME_STEP as f32;
}

/// The time the frame about to run on `raw_input` will have (egui's rule in `InputState::begin_pass`).
pub(crate) fn of_input(ctx: &egui::Context, raw_input: &egui::RawInput) -> f64 {
    raw_input.time.unwrap_or_else(|| ctx.time() + f64::from(raw_input.predicted_dt))
}

/// Where `now` keeps a live frame's start.
fn mark_id() -> egui::Id {
    egui::Id::new("frame_time::live_frame_start")
}

/// Marks the start of the live frame about to run on `raw_input`, so `now` can run on from it between frames.
pub(crate) fn mark_live(ctx: &egui::Context, raw_input: &egui::RawInput) {
    mark(ctx, of_input(ctx, raw_input), std::time::Instant::now());
}

/// Records that a live frame's time `time` was read at `at`.
pub(crate) fn mark(ctx: &egui::Context, time: f64, at: std::time::Instant) {
    ctx.data_mut(|d| d.insert_temp(mark_id(), (time, at)));
}

/// The frame clock now, the start of anything asked for: in a frame, about its time; between frames, a live window's
/// last frame time plus the wall time since that frame began, and a headless window's held clock (it is never
/// marked). Asked for after an idle wait, a live animation still plays in full, and a headless one starts where the
/// commands have moved the clock, whatever frames the machine drew in between.
pub(crate) fn now(ctx: &egui::Context) -> f64 {
    match ctx.data(|d| d.get_temp::<(f64, std::time::Instant)>(mark_id())) {
        Some((time, at)) => time + at.elapsed().as_secs_f64(),
        None => ctx.time(),
    }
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
    fn asked_headless_frames_step_the_clock_and_others_hold_it() {
        let ctx = egui::Context::default();
        let mut times = Vec::new();
        // Asked frames step; the unasked one between them (wall 5.001) holds; the last follows a `SLEEP 2`.
        let step = Some(HEADLESS_FRAME_STEP);
        for (wall, step) in [(0.0, step), (5.0, step), (5.001, None), (90.0, step), (91.0, Some(2.0))] {
            let mut input = egui::RawInput { time: Some(wall), ..Default::default() };
            headless_input(&ctx, &mut input, step);
            let expected = of_input(&ctx, &input);
            ctx.run_ui(input, |_| {}).textures_delta.clear();
            assert_eq!(ctx.time(), expected, "of_input predicts the frame's time");
            times.push(ctx.time());
        }
        let steps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
        let step = HEADLESS_FRAME_STEP;
        assert_eq!(steps.len(), 4);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(steps[0], step) && steps[1] == 0.0 && near(steps[2], step) && near(steps[3], 2.0), "{steps:?}");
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
        let mut found = Vec::new();
        for (rel, prod) in crate::src_scan::prod_texts() {
            if rel == "frame_time.rs" || !["egui::Ui", "egui::Painter"].iter().any(|t| prod.contains(t)) {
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

    /// Between frames a live window's clock runs on from the last frame's start, so an animation asked for after an
    /// idle wait starts then and plays in full; a headless one (never marked) holds at the last frame.
    #[test]
    fn now_runs_on_live_and_holds_headless() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput { time: Some(10.0), ..Default::default() }, |_| {}).textures_delta.clear();
        assert_eq!(now(&ctx), 10.0, "headless: the held clock");
        mark(&ctx, 10.0, std::time::Instant::now() - Duration::from_secs(2));
        let live = now(&ctx);
        assert!((12.0..13.0).contains(&live), "live: 2 s on from the frame's start, got {live}");
    }

    /// Every animation start (a camera ease or pan, a view transition) reads `now`, not the last frame's time, which an
    /// idle live window can have left seconds behind.
    #[test]
    fn animations_start_at_now() {
        let mut found = Vec::new();
        for (rel, prod) in crate::src_scan::prod_texts() {
            for start in [".ease_to(", ".pan_to(", "kind: TransitionKind::"] {
                for (at, _) in prod.match_indices(start) {
                    let call = prod[at..].split(';').next().unwrap_or_default();
                    // `pan_to` hands its own `now` on to `ease_to`.
                    if !call.contains("frame_time::now(") && !call.ends_with(", now)") {
                        found.push(format!("{rel}: {}", call.lines().next().unwrap_or_default()));
                    }
                }
            }
        }
        assert!(found.is_empty(), "animation starts not read from frame_time::now: {found:#?}");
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
