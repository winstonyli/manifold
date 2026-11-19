use super::LoadState;
use crate::ask::{flatten, held_until, URL_WAIT};
use servo::{SelectElementOption, SelectElementOptionOrOptgroup};
use std::time::{Duration, Instant};

/// A load's url is pending from the load until the history changes; a parsed head alone is not the url.
#[test]
fn a_loads_url_is_pending_until_the_history_changes() {
    let mut s = LoadState::default();
    assert!(!s.url_pending(), "no load");
    s.load_sent();
    assert!(s.url_pending());
    s.head_parsed();
    assert!(s.url_pending(), "a parsed head is not the url");
    s.history_changed();
    assert!(!s.url_pending());
    s.load_sent();
    s.history_changed();
    assert!(!s.url_pending(), "the url came before the head");
}

/// A dialog waits for a pending url at most `URL_WAIT` from its arrival, and not at all when no url is pending.
#[test]
fn a_dialog_waits_for_a_pending_url_at_most_url_wait() {
    let at = Instant::now();
    assert_eq!(held_until(true, at, at), Some(at + URL_WAIT));
    assert_eq!(held_until(true, at, at + URL_WAIT - Duration::from_millis(1)), Some(at + URL_WAIT));
    assert_eq!(held_until(true, at, at + URL_WAIT), None, "the wait is over");
    assert_eq!(held_until(false, at, at), None, "no url pending");
}

#[test]
fn a_sent_load_is_not_in_place() {
    let mut s = LoadState::default();
    assert!(s.load_in_place() && s.history_in_place());
    s.load_sent();
    assert!(!s.load_in_place());
}

#[test]
fn a_parsed_head_and_a_history_change_clear_a_load_in_either_order() {
    let mut s = LoadState::default();
    s.load_sent();
    s.head_parsed();
    s.history_changed();
    assert!(s.load_in_place() && s.history_in_place());
    s.load_sent();
    s.history_changed();
    s.head_parsed();
    assert!(s.load_in_place() && s.history_in_place());
}

/// The old document sends `HeadParsed` when a script binds a new body, and a history change at `pushState`: neither
/// alone shows the new document arrived.
#[test]
fn either_signal_alone_keeps_a_load_pending() {
    let mut s = LoadState::default();
    s.load_sent();
    s.head_parsed();
    assert!(!s.load_in_place());
    let mut s = LoadState::default();
    s.load_sent();
    s.history_changed();
    assert!(!s.load_in_place());
}

#[test]
fn a_new_load_forgets_the_signals_before_it() {
    let mut s = LoadState::default();
    s.load_sent();
    s.head_parsed();
    s.load_sent();
    s.history_changed();
    assert!(!s.load_in_place());
}

#[test]
fn a_pending_load_blocks_a_back_in_place() {
    let mut s = LoadState::default();
    s.load_sent();
    assert!(!s.history_in_place());
}

#[test]
fn an_open_traversal_blocks_a_load_until_complete() {
    let mut s = LoadState::default();
    s.traversal_started();
    assert!(!s.load_in_place());
    s.traversal_complete();
    assert!(s.load_in_place());
}

#[test]
fn an_open_traversal_does_not_block_a_back() {
    let mut s = LoadState::default();
    s.traversal_started();
    assert!(s.history_in_place());
}

#[test]
fn traversal_complete_never_goes_below_zero() {
    let mut s = LoadState::default();
    s.traversal_complete();
    s.traversal_started();
    assert!(!s.load_in_place(), "one open traversal after a stray complete");
}

fn option(id: usize, label: &str) -> SelectElementOption {
    SelectElementOption { id, label: label.into(), is_disabled: false }
}

/// A group's label is an item of its own, and a pick's option id is the count of options before it (Risks P4).
#[test]
fn a_select_tree_flattens_in_page_order() {
    let tree = [
        SelectElementOptionOrOptgroup::Option(option(0, "a")),
        SelectElementOptionOrOptgroup::Optgroup { label: "g".into(), options: vec![option(1, "b"), option(2, "c")] },
        SelectElementOptionOrOptgroup::Option(option(3, "d")),
    ];
    let (items, ids) = flatten(&tree);
    let shown: Vec<(&str, bool)> = items.iter().map(|i| (i.label.as_str(), i.group)).collect();
    assert_eq!(shown, [("a", false), ("g", true), ("b", false), ("c", false), ("d", false)]);
    assert_eq!(ids, [Some(0), None, Some(1), Some(2), Some(3)]);
}
