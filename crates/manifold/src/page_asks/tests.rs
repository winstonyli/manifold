use super::*;
use crate::process_manager::{FakePeer, ViewKind};
use crate::session_sync::tests::live_tab;
use crate::view_modes::{Transition, TransitionKind, ViewMode};
use manifold_view_protocol::{DialogKind, HostToView, Rect, SelectItem, ViewToHost};

fn confirm() -> Ask {
    Ask::Dialog { message: "m".into(), kind: DialogKind::Confirm }
}

fn select() -> Ask {
    let items = vec![SelectItem { label: "a".into(), group: false, enabled: true }];
    Ask::Select { rect: Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, items, selected: None }
}

/// The host raises ask `ask_id` on tab `id`, as its pipe would deliver it.
fn raise(app: &mut App, id: NodeId, ask_id: u32, ask: Ask) {
    app.handle_view_message(id, ViewToHost::Ask { id: ask_id, ask });
}

fn queued(app: &App, id: NodeId) -> usize {
    app.nodes.get(&id).and_then(|n| n.as_tab()).unwrap().tab.asks.len()
}

/// The answers the app sent so far, in order.
fn answers(peer: &mut FakePeer) -> Vec<(u32, Answer)> {
    peer.sent()
        .into_iter()
        .filter_map(|m| if let HostToView::Answer { id, answer } = m { Some((id, answer)) } else { None })
        .collect()
}

/// Two live tabs, the first focused in Tab view.
fn rig() -> (App, NodeId, FakePeer, NodeId, FakePeer) {
    let mut app = App::default();
    let (a, pa) = live_tab(&mut app, ViewKind::Servo, "https://a/");
    let (b, pb) = live_tab(&mut app, ViewKind::Servo, "https://b/");
    app.focused = Some(a);
    (app, a, pa, b, pb)
}

#[test]
fn a_select_not_at_the_front_of_a_shown_tab_is_cancelled() {
    let (mut app, a, mut pa, b, mut pb) = rig();

    // On a tab that is not shown.
    raise(&mut app, b, 1, select());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pb), [(1, Answer::Cancel)]);
    assert_eq!(queued(&app, b), 0);

    // Behind a dialog.
    raise(&mut app, a, 2, confirm());
    raise(&mut app, a, 3, select());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(3, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 1, "the dialog stays");
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.answer_at(0, Answer::Ok);
    answers(&mut pa);

    // Shown and alone: it stays.
    raise(&mut app, a, 4, select());
    app.sweep_page_asks();
    assert_eq!(queued(&app, a), 1);
    assert!(answers(&mut pa).is_empty());

    // A new ask queued behind it cancels it.
    raise(&mut app, a, 5, confirm());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(4, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 1);
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.answer_at(0, Answer::Ok);
    answers(&mut pa);

    // Shown, then its tab stops being shown.
    raise(&mut app, a, 6, select());
    app.sweep_page_asks();
    assert_eq!(queued(&app, a), 1);
    app.focused = Some(b);
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(6, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 0);

    // Of two selects queued in one drain, the second shows.
    app.focused = Some(a);
    raise(&mut app, a, 7, select());
    raise(&mut app, a, 8, select());
    app.sweep_page_asks();
    assert_eq!(answers(&mut pa), [(7, Answer::Cancel)]);
    assert_eq!(queued(&app, a), 1);
}

#[test]
fn a_split_tabs_ask_shows_and_a_hidden_tabs_waits() {
    let (mut app, a, _pa, b, mut pb) = rig();
    assert!(!app.tab_shows_ask(a), "no ask, nothing to show");
    raise(&mut app, a, 1, confirm());
    raise(&mut app, b, 2, confirm());
    assert!(app.tab_shows_ask(a), "the focused tab in Tab view");
    assert!(!app.tab_shows_ask(b), "a tab in the background");

    app.split_tab = Some(b);
    assert!(app.tab_shows_ask(b), "the split pane's tab");
    assert!(app.tab_shows_ask(a), "both panes show their dialogs");

    app.transition = Some(Transition { node_id: a, kind: TransitionKind::ToGraph, start: app.egui_ctx.time() });
    assert!(!app.tab_shows_ask(a) && !app.tab_shows_ask(b), "mid-transition");
    app.transition = None;

    app.view_mode = ViewMode::Graph;
    assert!(!app.tab_shows_ask(a) && !app.tab_shows_ask(b), "in graph view");
    app.view_mode = ViewMode::Item;
    assert!(app.tab_shows_ask(a));

    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.set_visible(false);
    assert!(!app.tab_shows_ask(a), "a hidden tab");
    app.sweep_page_asks();
    assert_eq!(queued(&app, a), 1, "its dialog stays queued");

    // The split pane's tab, hidden (a minimized window): its dialog waits and its list is cancelled.
    app.nodes.get_mut(&a).and_then(|n| n.as_tab_mut()).unwrap().tab.set_visible(true);
    let split = app.nodes.get_mut(&b).and_then(|n| n.as_tab_mut()).unwrap();
    split.tab.set_visible(false);
    assert!(!app.tab_shows_ask(b), "a hidden split tab");
    app.sweep_page_asks();
    assert_eq!(queued(&app, b), 1, "its dialog stays queued");
    raise(&mut app, b, 3, select());
    app.sweep_page_asks();
    assert_eq!(queued(&app, b), 1, "the list was cancelled, the dialog stays");
    assert_eq!(answers(&mut pb), [(3, Answer::Cancel)]);
}
