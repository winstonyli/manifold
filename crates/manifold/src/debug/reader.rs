//! The stdin reader thread, the headless-mode state it feeds, and the UI-thread side that runs its jobs.

use super::*;

/// Runs one reader-thread op. `false` when the event loop is gone.
fn run_reader_op(proxy: &EventLoopProxy<UserEvent>, op: ReaderOp) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    // `explain`, sent on a timeout, prints what the app was still waiting on.
    let (timeout, waiting_for, job, explain): (_, String, Job, Option<Job>) = match op {
        // The slept time passes on the headless clock too, in the frame the job draws (`frame_time`): what a script
        // sleeps through (a transition, an ease, a toast) has run its course after, as on the wall clock.
        ReaderOp::Sleep(duration) => {
            std::thread::sleep(duration);
            (
                std::time::Duration::from_secs(30),
                "SLEEP: the clock not moved after 30 s; continuing".to_owned(),
                Box::new(move |app, _| {
                    *app.debug.clock_step.get_or_insert(0.0) += duration.as_secs_f64();
                    let _ = tx.send(());
                }),
                None,
            )
        }
        // The app sends `()` on `tx` once `tab_spawns_in_flight` is zero.
        ReaderOp::WaitTabs(timeout) => (
            timeout,
            format!("WAITTABS: tab spawns still in flight after {timeout:?}; continuing"),
            Box::new(move |app, _| {
                if app.spawns.tab_spawns_in_flight == 0 {
                    let _ = tx.send(());
                } else {
                    app.spawns.tabs_spawned_waiters.push(tx);
                }
            }),
            None,
        ),
        // The app sends `()` on `tx` once `App::debug_idle` holds, checked when it arrives and at the end of every
        // frame.
        ReaderOp::WaitIdle(timeout) => (
            timeout,
            format!("WAITIDLE: input or a load still pending after {timeout:?}; continuing"),
            Box::new(move |app, _| {
                app.debug.idle_waiters.push(tx);
                app.debug.idle_frames = 0;
                app.debug.idle_wait_from = (app.egui_ctx.cumulative_pass_nr(), app.egui_ctx.time());
                // Pending input needs frames to land, and the check runs at the end of each.
                app.release_idle_waiters();
            }),
            Some(Box::new(|app, _| {
                let mut why = app.debug_idle_blockers().join(", ");
                if app.debug.egui_wants_frame {
                    // The `request_repaint` calls of the last pass, as `file:line reason`: what keeps egui asking.
                    let causes: Vec<String> = app.egui_ctx.repaint_causes().iter().map(ToString::to_string).collect();
                    why = format!("{why} ({})", causes.join(" | "));
                }
                let (pass, time) = app.debug.idle_wait_from;
                let passes = app.egui_ctx.cumulative_pass_nr().saturating_sub(pass);
                let moved = app.egui_ctx.time() - time;
                eprintln!(
                    "WAITIDLE: still waiting on {why}; {passes} egui passes and {moved:.3} s of clock since it began"
                );
            })),
        ),
        // The app sends `()` on `tx` once `App::index_settled` holds, checked when it arrives and at the end of every
        // frame. Every engine host answers `QueryPageText`; one that didn't would hold it to the timeout.
        ReaderOp::WaitIndex(timeout) => (
            timeout,
            format!("WAITINDEX: the index still behind after {timeout:?}; continuing"),
            Box::new(move |app, _| {
                app.debug.index_waiters.push(tx);
                app.release_index_waiters();
            }),
            None,
        ),
        // Frames can stall for seconds and the app holds one pending screenshot, so an unblocked second
        // `SCREENSHOT` (or a `QUIT`) would drop the first.
        ReaderOp::Screenshot(path) => (
            std::time::Duration::from_secs(30),
            format!("SCREENSHOT: {path} not taken after 30 s; continuing"),
            Box::new(move |app, _| {
                app.debug.pending_screenshot = Some(path);
                app.debug.screenshot_waiter = Some(tx);
                app.ask_frame();
            }),
            None,
        ),
    };
    if proxy.send_event(UserEvent::Debug(DebugJob::new(false, job))).is_err() {
        return false;
    }
    if rx.recv_timeout(timeout).is_err() {
        eprintln!("{waiting_for}");
        if let Some(explain) = explain {
            let _ = proxy.send_event(UserEvent::Debug(DebugJob::new(false, explain)));
        }
    }
    true
}

/// Spawns the stdin-reading thread for headless mode — one command per
/// line, forwarded to the app via `proxy` (the same `EventLoopProxy`
/// mechanism winit itself uses for user events, so commands land on the
/// real event loop like any other event). Stdin EOF (the driving script/
/// process closed its write end) sends `Quit` so a headless run driven by a
/// piped script exits cleanly instead of hanging forever.
pub fn spawn_stdin_reader(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        // `--script <file>` reads the commands from a file instead of stdin,
        // for a run that has no stdin to pipe (the elevated `Samply` task).
        let args: Vec<String> = std::env::args().collect();
        let script = args.iter().position(|a| a == "--script").and_then(|i| args.get(i + 1));
        let input: Box<dyn std::io::BufRead> = match script {
            Some(path) => match std::fs::File::open(path) {
                Ok(file) => Box::new(std::io::BufReader::new(file)),
                Err(e) => {
                    eprintln!("--script {path}: {e}");
                    let _ = proxy.send_event(UserEvent::Debug(DebugJob::quit()));
                    return;
                }
            },
            None => Box::new(std::io::stdin().lock()),
        };
        for line in input.lines() {
            let Ok(line) = line else { break };
            match parse_line(&line) {
                Some(Line::Reader(op)) => {
                    if !run_reader_op(&proxy, op) {
                        break;
                    }
                }
                Some(Line::Run(job)) => {
                    if proxy.send_event(UserEvent::Debug(job)).is_err() {
                        break;
                    }
                }
                // A blank line (an artifact of the stream itself, not
                // something anyone typed) stays silent; anything else that
                // failed to parse gets a visible error instead of a
                // same-as-success no-op, so a typo doesn't read as "this
                // command does nothing."
                None if !line.trim().is_empty() => {
                    eprintln!("Unrecognized debug command: {line:?} -- try HELP");
                }
                None => {}
            }
        }
        let _ = proxy.send_event(UserEvent::Debug(DebugJob::quit()));
    });
}

/// Senders of the headless waits (`WAITTABS`, `WAITIDLE`, `WAITINDEX`) parked until their condition holds.
#[derive(Default)]
pub(crate) struct Waiters(Vec<std::sync::mpsc::Sender<()>>);

impl Waiters {
    pub(crate) fn push(&mut self, waiter: std::sync::mpsc::Sender<()>) {
        self.0.push(waiter);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Sends `()` to every waiter and forgets them.
    pub(crate) fn release(&mut self) {
        for waiter in self.0.drain(..) {
            let _ = waiter.send(());
        }
    }
}

/// The headless debug channel's pending work (`App::debug`): synthetic input, deferred quits and the capture/idle
/// waiters.
#[derive(Default)]
pub(crate) struct HeadlessDebug {
    /// Key events from headless `ENTER`/`ESCAPE`/`ARROWDOWN`/`ARROWUP`,
    /// added to the next frame's egui input exactly like real key presses
    /// (see `run_egui_frame`), so they take the same code paths and, like
    /// a real key, last one frame whether or not anything reads them.
    pub(crate) debug_input_events: Vec<egui::Event>,
    /// Text from a headless `ADDRESSBAR`, typed (select-all, then the text)
    /// once the address bar actually has egui focus: the command requests
    /// focus through `pending_focus`, which only takes hold in
    /// the frame after, so typing waits for a frame where
    /// `address_bar.focused` is true.
    pub(crate) debug_address_bar_typing: Option<String>,
    /// Set by a headless `QUIT` that arrived while debug input above (or
    /// `pending_screenshot`) was still waiting for a frame — e.g. `ENTER`+`QUIT`,
    /// or `SCREENSHOT`+`QUIT`, sent back-to-back with no delay. Exiting
    /// immediately in that case could drop the pending command/screenshot
    /// before any frame ever consumed it (`event_loop.exit()` gives no
    /// guarantee a `RedrawRequested` runs first). Holds how many more frames
    /// to wait: `headless_end_of_frame` exits once nothing is pending, or when
    /// this runs out (an `ADDRESSBAR` needs two frames, focus then typing;
    /// a screenshot on a stalled surface might never land).
    pub(crate) quit_after_redraws: Option<u8>,
    /// How far the next frame moves the headless clock (`frame_time`), when the debug commands asked for it
    /// (`App::ask_frame`, `App::draw_asked_frame`, plus what a `SLEEP` slept); `None` holds it, for a frame an engine
    /// or the OS caused.
    pub(crate) clock_step: Option<f64>,
    /// The scale a headless `SCALE n` set, which `App::ppp` returns in place of the window's.
    pub(crate) scale: Option<f64>,
    /// Set by a headless `SCREENSHOT` command; consumed on the next
    /// `RedrawRequested` and passed into `gpu::GpuState::render` (`render_frame`).
    pub(crate) pending_screenshot: Option<String>,
    /// The stdin reader waiting on `pending_screenshot` (see
    /// `ReaderOp::Screenshot`); sent `()` once it's been attempted.
    pub(crate) screenshot_waiter: Option<std::sync::mpsc::Sender<()>>,
    /// "Print to PDF": (temp PNG, PDF): the capture `start_print_to_pdf`
    /// asked for, and where its PDF goes. Paired so an unrelated screenshot
    /// can't take the PDF target. Set alongside `pending_screenshot` so the
    /// GPU capture needn't know PDF exists; once that capture completes
    /// (`handle_screenshot_result`), the temp PNG is converted via
    /// `pdf::write_image_as_pdf` and deleted. `None` the rest of the time,
    /// including for an ordinary "Screenshot" button click.
    pub(crate) pending_print_to_pdf: Option<(String, String)>,
    /// The headless `WAITIDLE` commands waiting for `debug_idle`.
    pub(crate) idle_waiters: Waiters,
    /// The headless `WAITINDEX` commands waiting for `index_settled`.
    pub(crate) index_waiters: Waiters,
    /// Consecutive frame ends at which `debug_idle` held, while `idle_waiters` waits; `QUIET_FRAMES` releases them.
    pub(crate) idle_frames: u8,
    /// egui's pass count and clock when the last `WAITIDLE` began, so a timed-out wait says whether frames were drawn
    /// and the headless clock moved meanwhile (gate `two`'s 60 s waits on a fade that should end in 33 frames).
    pub(crate) idle_wait_from: (u64, f64),
    /// Whether the last frame's egui output asked for the next frame at once: an animation, a smooth scroll or a
    /// layout still settling (a new `Area` or `Grid` measures itself over several frames).
    pub(crate) egui_wants_frame: bool,
    /// The named controls the last frame drew (`identity::controls_in`), for `EXPORTSTATE`'s `controls`. Filled
    /// only while accesskit is on: always under `--headless` or `--debug-commands`.
    pub(crate) controls: Vec<crate::identity::DrawnControl>,
    /// What `App::open_outside` recorded instead of opening it (a test or `--headless` run), for `EXPORTSTATE`'s
    /// `opened`.
    pub(crate) opened: Vec<String>,
}

impl App {
    /// Runs one parsed debug line (`DebugJob`). A view transition ends on frame time (`frame_time`), so the last frame
    /// already ended any that had run out.
    pub(crate) fn run_debug_job(&mut self, event_loop: &ActiveEventLoop, job: DebugJob) {
        (job.run)(self, event_loop);
    }
}

/// A key press as egui receives it from a keyboard, for headless key
/// commands (see `App::debug_input_events`).
pub(crate) fn debug_key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}
