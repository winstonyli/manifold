use super::*;

/// A seed's calls: `open` of them still unanswered, every call issued.
fn calls(cookies: usize, open: usize) -> SeedCalls {
    let calls = SeedCalls::new(cookies);
    for _ in 0..open {
        calls.asking();
    }
    calls.issued_all();
    calls
}

fn resize(width: u32) -> HostToView {
    HostToView::Resize { width, height: 2, dpi_scale: 1.0 }
}

fn kinds(replay: &[HostToView]) -> Vec<String> {
    replay
        .iter()
        .map(|m| match m {
            HostToView::Resize { width, .. } => format!("resize {width}"),
            HostToView::SetVisible(v) => format!("visible {v}"),
            HostToView::Navigate { url, .. } => format!("navigate {url}"),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn messages_before_creation_replay_in_order() {
    let t0 = Instant::now();
    let mut wait = SeedWait::start(t0);
    let none = ControlSeed::default();
    for msg in [
        resize(10),
        HostToView::SetVisible(true),
        HostToView::Navigate { url: "https://a.test".into(), referrer: None },
        resize(20),
    ] {
        assert!(matches!(wait.offer(msg), Offer::Taken));
    }
    assert!(wait.poll(t0, &none).is_none(), "nothing ends the wait yet");
    let Some(Ready::Create { replay }) = wait.poll(t0 + COOKIE_SEED_WAIT, &none) else {
        panic!("the deadline ends it")
    };
    assert_eq!(kinds(&replay), ["resize 10", "visible true", "navigate https://a.test", "resize 20"]);
    // Afterwards everything passes straight through.
    assert!(matches!(wait.offer(resize(30)), Offer::Pass(HostToView::Resize { width: 30, .. })));
}

#[test]
fn seed_wait_ends_on_seed_or_deadline_and_reports_once() {
    let t0 = Instant::now();
    let none = ControlSeed::default();

    // A seed whose calls complete ends the wait at once, once.
    let mut wait = SeedWait::start(t0);
    assert!(matches!(wait.offer(HostToView::Seed("{}".into())), Offer::Seed { late: false, .. }));
    let seed = calls(1, 1);
    wait.issued(seed.clone());
    assert!(wait.poll(t0, &none).is_none(), "a call is still unanswered");
    seed.answered();
    assert!(matches!(wait.poll(t0, &none), Some(Ready::Create { .. })));
    assert!(wait.poll(t0, &none).is_none(), "reported once");
    assert!(wait.poll(t0 + COOKIE_SEED_WAIT, &none).is_none());

    // A seed that never completes stops holding the browser at the deadline.
    let mut wait = SeedWait::start(t0);
    let _ = wait.offer(HostToView::Seed("{}".into()));
    wait.issued(calls(1, 1));
    assert!(wait.poll(t0 + COOKIE_SEED_WAIT - Duration::from_millis(1), &none).is_none());
    assert!(matches!(wait.poll(t0 + COOKIE_SEED_WAIT, &none), Some(Ready::Create { .. })));
    assert!(wait.poll(t0 + COOKIE_SEED_WAIT, &none).is_none());

    // A seed after the end is a merge: reported as late, with the calls not awaited.
    assert!(matches!(wait.offer(HostToView::Seed("{}".into())), Offer::Seed { late: true, .. }));
    assert!(matches!(wait.offer(HostToView::GetState), Offer::Pass(HostToView::GetState)));
}

#[test]
fn a_pull_behind_the_seed_waits_for_its_sets() {
    let t0 = Instant::now();
    let none = ControlSeed::default();
    let mut wait = SeedWait::start(t0);
    assert!(matches!(wait.offer(HostToView::Seed("{}".into())), Offer::Seed { .. }));
    // The seed's calls are not all issued yet.
    let seed = SeedCalls::new(2);
    seed.asking();
    wait.issued(seed.clone());
    assert!(matches!(wait.offer(HostToView::Pull { last: false, deep: false }), Offer::Taken));
    assert!(matches!(wait.offer(HostToView::Pull { last: true, deep: true }), Offer::Taken), "the newest pull wins");
    assert_eq!(wait.take_pull(), None, "the sets are still being issued");
    seed.issued_all();
    assert_eq!(wait.take_pull(), Some((true, true)), "once every set was issued, though not yet answered");
    assert_eq!(wait.take_pull(), None, "at most once");
    assert!(wait.poll(t0, &none).is_none(), "the wait itself still waits for the answers");

    // With no seed the pull starts when the wait is over.
    let mut wait = SeedWait::start(t0);
    let _ = wait.offer(HostToView::Pull { last: true, deep: false });
    assert_eq!(wait.take_pull(), None);
    assert!(matches!(wait.poll(t0 + COOKIE_SEED_WAIT, &none), Some(Ready::Create { .. })));
    assert_eq!(wait.take_pull(), Some((true, false)));
}

#[test]
fn a_shutdown_during_the_seed_wait_creates_no_browser() {
    let t0 = Instant::now();
    let none = ControlSeed::default();
    let mut wait = SeedWait::start(t0);
    assert!(matches!(wait.offer(resize(10)), Offer::Taken));
    assert!(matches!(wait.offer(HostToView::Shutdown), Offer::Taken));
    assert!(matches!(wait.poll(t0, &none), Some(Ready::Closed)), "at once, not at the deadline");
    assert!(wait.poll(t0, &none).is_none(), "reported once");
}

#[test]
fn browsers_wait_for_the_control_seed() {
    let t0 = Instant::now();
    let mut control = ControlSeed::default();
    assert!(control.ended(t0), "no control seed, nothing to wait for");
    assert!(control.deadline(t0).is_none());
    assert!(!control.may_hold_cookies());

    let seed = calls(3, 1);
    control.arrive(t0, seed.clone());
    assert!(control.may_hold_cookies());
    assert!(!control.ended(t0));
    assert_eq!(control.deadline(t0), Some(t0 + COOKIE_SEED_WAIT));

    // A browser whose own seed completed still waits for the process's.
    let mut wait = SeedWait::start(t0);
    let _ = wait.offer(HostToView::Seed("{}".into()));
    wait.issued(calls(0, 0));
    assert!(wait.poll(t0, &control).is_none());
    seed.answered();
    assert!(matches!(wait.poll(t0, &control), Some(Ready::Create { .. })), "the control seed completed");

    // A control seed that never completes holds a browser for `COOKIE_SEED_WAIT` from its own arrival.
    let mut control = ControlSeed::default();
    control.arrive(t0 + Duration::from_secs(1), calls(1, 1));
    let mut wait = SeedWait::start(t0);
    assert!(wait.poll(t0 + COOKIE_SEED_WAIT, &control).is_none(), "its deadline is not the browser's");
    assert!(matches!(wait.poll(t0 + Duration::from_secs(1) + COOKIE_SEED_WAIT, &control), Some(Ready::Create { .. })));
}

#[test]
fn process_exits_only_on_control_shutdown() {
    let t0 = Instant::now();
    let mut life = Lifecycle::default();
    // No browser yet, and a last browser closing, are not reasons to leave.
    assert_eq!(life.exit(t0, 0), None);
    assert_eq!(life.exit(t0 + Duration::from_secs(3600), 0), None);
    assert_eq!(life.exit(t0, 3), None);
    assert_eq!(life.deadline(), None);

    assert!(life.control_shutdown(t0), "the first one starts the clock");
    assert!(!life.control_shutdown(t0 + Duration::from_secs(1)), "a repeat does not restart it");
    assert_eq!(life.deadline(), Some(t0 + SHUTDOWN_GRACE));
    assert_eq!(life.exit(t0, 2), None);
    assert_eq!(life.exit(t0 + SHUTDOWN_GRACE - Duration::from_millis(1), 2), None);
    assert_eq!(life.exit(t0 + SHUTDOWN_GRACE, 2), Some(Exit::Forced));
    assert_eq!(life.exit(t0 + Duration::from_secs(1), 0), Some(Exit::Clean));
    assert_eq!(life.exit(t0, 0), Some(Exit::Clean));
}

#[test]
fn a_last_pull_queued_with_a_shutdown_in_the_seed_wait_still_answers() {
    let t0 = Instant::now();
    let none = ControlSeed::default();
    // The pull behind the shutdown, then the shutdown behind the pull: either way the wait ends closed and hands the
    // pull out in the same turn.
    for pull_first in [false, true] {
        let mut wait = SeedWait::start(t0);
        let pull = || HostToView::Pull { last: true, deep: false };
        if pull_first {
            assert!(matches!(wait.offer(pull()), Offer::Taken));
        }
        assert!(matches!(wait.offer(HostToView::Shutdown), Offer::Taken));
        if !pull_first {
            assert!(matches!(wait.offer(pull()), Offer::Taken));
        }
        assert!(matches!(wait.poll(t0, &none), Some(Ready::Closed)));
        assert_eq!(
            wait.take_pull(),
            Some((true, false)),
            "the pull starts in the turn the wait ends (pull first: {pull_first})"
        );
    }

    // A browser that was never made stays until that pull has answered, then goes; CEF's own close never waits.
    assert!(!finished(true, true, false), "never made, pull running: stays");
    assert!(finished(true, false, false), "never made, pull answered: goes");
    assert!(!finished(false, false, false), "a live browser");
    assert!(finished(false, true, true), "closed by CEF");

    // The process leaves once that last browser is dropped, and no sooner than its pull, up to the grace.
    let mut life = Lifecycle::default();
    assert!(life.control_shutdown(t0));
    assert_eq!(life.exit(t0 + Duration::from_millis(100), 1), None, "the pull is still running");
    assert_eq!(life.exit(t0 + Duration::from_millis(200), 0), Some(Exit::Clean), "answered, browser dropped");
    assert_eq!(life.exit(t0 + SHUTDOWN_GRACE, 1), Some(Exit::Forced), "a pull that never answers cannot hold it");
}

#[test]
fn a_print_without_a_browser_is_answered_once() {
    let pending = crate::print::Pending::default();
    crate::print::start(None, "C:/c/1.pdf".into(), manifold_view_protocol::Paper::A4, &pending);
    let sent = pending.borrow();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(matches!(&sent[0], ViewToHost::Printed { path, error: Some(_) } if path == "C:/c/1.pdf"), "{:?}", sent[0]);
}
