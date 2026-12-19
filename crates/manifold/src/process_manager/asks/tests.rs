use super::*;
use crate::process_manager::ViewKind;
use manifold_view_protocol::{DialogKind, Rect, SelectItem};

fn confirm(text: &str) -> Ask {
    Ask::Dialog { message: text.into(), kind: DialogKind::Confirm, origin: None }
}

fn list(items: &[(bool, bool)]) -> Ask {
    let items = items.iter().map(|&(group, enabled)| SelectItem { label: "x".into(), group, enabled }).collect();
    Ask::Select { rect: Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, items, selected: None }
}

fn ids(tab: &ViewTab) -> Vec<u32> {
    tab.asks
        .iter()
        .filter_map(|a| match a.origin {
            AskOrigin::Host(id) => Some(id),
            AskOrigin::Close => None,
        })
        .collect()
}

#[test]
fn asks_queue_in_arrival_order_and_withdraw_by_id() {
    let (mut tab, mut peer) = ViewTab::fake(ViewKind::Servo);
    for id in [1, 2, 3] {
        tab.receive_ask(id, confirm("m"), "");
    }
    assert_eq!(ids(&tab), [1, 2, 3]);
    tab.withdraw_ask(2);
    assert_eq!(ids(&tab), [1, 3], "the front is unchanged");
    tab.withdraw_ask(9);
    assert_eq!(ids(&tab), [1, 3], "an id it does not hold changes nothing");
    assert!(peer.sent().is_empty(), "a withdraw sends no answer");
}

#[test]
fn answering_removes_that_ask_and_sends_its_answer() {
    let (mut tab, mut peer) = ViewTab::fake(ViewKind::Servo);
    for id in [1, 2, 3] {
        tab.receive_ask(id, confirm("m"), "");
    }
    assert_eq!(tab.answer_at(1, Answer::Ok), Some(AskOrigin::Host(2)));
    assert_eq!(ids(&tab), [1, 3]);
    assert_eq!(tab.answer_at(5, Answer::Ok), None);
    assert!(matches!(peer.sent().as_slice(), [HostToView::Answer { id: 2, answer: Answer::Ok }]));
}

#[test]
fn the_seventeenth_waiting_ask_is_answered_with_its_default() {
    let (mut tab, mut peer) = ViewTab::fake(ViewKind::Servo);
    for id in 1..=16 {
        tab.receive_ask(id, confirm("m"), "");
    }
    assert_eq!(tab.asks.len(), MAX_WAITING_ASKS);
    assert!(peer.sent().is_empty());
    tab.receive_ask(17, confirm("m"), "");
    assert_eq!(tab.asks.len(), MAX_WAITING_ASKS, "not queued");
    assert!(matches!(peer.sent().as_slice(), [HostToView::Answer { id: 17, answer: Answer::Cancel }]));
}

#[test]
fn an_alert_past_the_cap_is_answered_ok() {
    let (mut tab, mut peer) = ViewTab::fake(ViewKind::Servo);
    for id in 1..=16 {
        tab.receive_ask(id, confirm("m"), "");
    }
    tab.receive_ask(17, Ask::Dialog { message: "m".into(), kind: DialogKind::Alert, origin: None }, "");
    assert!(matches!(peer.sent().as_slice(), [HostToView::Answer { id: 17, answer: Answer::Ok }]));
}

#[test]
fn a_select_with_nothing_pickable_is_answered_cancel_at_once() {
    let (mut tab, mut peer) = ViewTab::fake(ViewKind::Servo);
    tab.receive_ask(1, list(&[]), "");
    tab.receive_ask(2, list(&[(true, true), (false, false)]), "");
    assert!(tab.asks.is_empty());
    assert!(matches!(
        peer.sent().as_slice(),
        [HostToView::Answer { id: 1, answer: Answer::Cancel }, HostToView::Answer { id: 2, answer: Answer::Cancel }]
    ));
    tab.receive_ask(3, list(&[(true, true), (false, true)]), "");
    assert_eq!(ids(&tab), [3], "one enabled item is enough");
}

#[test]
fn only_the_choices_that_hand_the_page_something_approve() {
    let approving =
        [Choice::Save { replaces: None }, Choice::Pick("id".into()), Choice::Allow, Choice::SignIn, Choice::Upload];
    let safe = [Choice::Block, Choice::Cancel, Choice::Disk];
    assert!(approving.iter().all(Choice::approves), "{approving:?}");
    assert!(safe.iter().all(|c| !c.approves()), "{safe:?}");
}
