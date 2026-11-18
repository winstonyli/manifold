use super::LoadState;
use crate::ask::flatten;
use servo::{SelectElementOption, SelectElementOptionOrOptgroup};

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
