use super::*;
use crate::card_id::testutil::node;
use crate::card_id::CardId;
use crate::session_sync::tests::{add_group, add_note, app_on, closed_ids, group_with_note, stored};
use crate::store::model::{field, FieldType, FieldValue};
use crate::store::tree::{self, Leaf, TreePath};

fn fold(tag: NodeId) -> UndoKind {
    UndoKind::Fold(vec![Folded { group: tag, dest: None, anchors: Vec::new() }])
}

/// A new record empties `redo`; undoing and redoing only move an entry between the lists.
#[test]
fn a_record_empties_redo_but_a_step_does_not() {
    let mut h = UndoHistory::default();
    let a = h.record("a".into(), fold(node(1)));
    let b = h.record("b".into(), fold(node(2)));
    let entry = h.take(None, false).expect("newest");
    assert_eq!(entry.serial, b);
    h.put(entry, true);
    assert_eq!(h.redo.len(), 1);
    let entry = h.take(Some(a), false).expect("by serial");
    h.put(entry, true);
    assert_eq!(h.redo.len(), 2, "a second undo keeps the first redo");
    h.record("c".into(), fold(node(3)));
    assert!(h.redo.is_empty(), "a fresh record clears redo");
}

/// The oldest entry goes past the cap, and serials are never reused.
#[test]
fn the_history_is_capped_and_serials_never_repeat() {
    let mut h = UndoHistory::default();
    let serials: Vec<u64> = (0..UNDO_DEPTH + 3).map(|i| h.record(i.to_string(), fold(node(4)))).collect();
    assert_eq!(h.undo.len(), UNDO_DEPTH);
    assert!(h.take(Some(serials[0]), false).is_none(), "the oldest is gone");
    assert!(serials.windows(2).all(|w| w[0] < w[1]));
}

/// "Dissolve Group" closes the emptied group holding its members' ids: Undo (or the Recently Closed row) reopens
/// the same group, with its name, around the members still at its level.
#[test]
fn dissolve_group_is_undone_by_reopening_the_same_group() {
    use crate::node_menu::NodeAction;
    let ctx = egui::Context::default();
    for from_toast in [true, false] {
        let path = store::testutil::temp_dir("dissolve-undo").join("session.mnf");
        let mut app = app_on(&path, 1);
        let (g, inner) = group_with_note(&mut app);
        let moved_on = add_note(&mut app, "moved on");
        app.edit_group(moved_on, Some(g));
        app.edit_name(g, "Research");
        assert!(app.save_session());
        app.apply_node_action(&ctx, g, NodeAction::Dissolve);
        let (message, serial, _) = app.toasts.undo.clone().expect("the dissolve offers an undo");
        assert!(message.starts_with("Dissolved"), "{message}");
        // A member the user put elsewhere meanwhile stays there.
        let elsewhere = add_group(&mut app, "Elsewhere");
        app.edit_group(moved_on, Some(elsewhere));
        if from_toast {
            app.step_history(Some(serial), false);
        } else {
            app.reopen_node(g);
        }
        assert_eq!(app.doc.mirror.group(inner), Some(g), "back in the same group (toast: {from_toast})");
        assert_eq!(app.doc.mirror.group(moved_on), Some(elsewhere));
        assert_eq!(app.doc.mirror.name(g), "Research");
        assert!(closed_ids(&app).is_empty());
        assert_eq!(stored(&app, g, field::HELD), FieldValue::absent(FieldType::Held), "forgotten once restored");
    }
}

/// A merge closes the source group holding its members: Undo reopens it around them, and a member the user moved
/// on stays where it went. The target keeps the members that stay.
#[test]
fn a_merge_is_undone_by_reopening_the_source_group() {
    let path = store::testutil::temp_dir("merge-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (source, kept) = group_with_note(&mut app);
    let (_, left) = group_with_note(&mut app);
    app.edit_group(left, Some(source));
    let target = add_group(&mut app, "T");
    assert!(app.save_session());
    app.merge_groups(source, target);
    assert_eq!(app.doc.mirror.group(kept), Some(target));
    assert!(closed_ids(&app).contains(&source));
    let (message, serial, _) = app.toasts.undo.clone().expect("the merge offers an undo");
    assert!(message.starts_with("Merged"), "{message}");
    app.edit_group(left, None);
    app.step_history(Some(serial), false);
    assert_eq!(app.doc.mirror.group(kept), Some(source), "back in the source group");
    assert_eq!(app.doc.mirror.group(left), None, "a member moved on stays");
    assert!(app.nodes.contains_key(&source) && closed_ids(&app).is_empty());
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(kept), Some(target), "redo merges again");
    assert!(closed_ids(&app).contains(&source));
}

/// Ungroup All offers one Undo for every group it dissolved.
#[test]
fn ungroup_all_is_undone_in_one_step() {
    let path = store::testutil::temp_dir("ungroup-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g1, n1) = group_with_note(&mut app);
    let (g2, n2) = group_with_note(&mut app);
    app.ungroup(&[g1, g2]);
    assert!(app.doc.mirror.group(n1).is_none() && app.doc.mirror.group(n2).is_none());
    let (message, serial, _) = app.toasts.undo.clone().expect("an undo");
    assert_eq!(message, "Ungrouped 2 groups");
    app.step_history(Some(serial), false);
    assert_eq!(app.doc.mirror.group(n1), Some(g1));
    assert_eq!(app.doc.mirror.group(n2), Some(g2));
    app.step_history(None, true);
    assert!(app.doc.mirror.group(n1).is_none() && app.doc.mirror.group(n2).is_none(), "redo ungroups both again");
}

/// Reopening a folded group from Recently Closed goes round the history, so there is nothing to redo.
#[test]
fn a_reopen_from_recently_closed_leaves_nothing_to_redo() {
    let path = store::testutil::temp_dir("redo-after-reopen").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, inner) = group_with_note(&mut app);
    app.ungroup(&[g]);
    app.reopen_node(g);
    assert_eq!(app.doc.mirror.group(inner), Some(g));
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(inner), Some(g), "nothing to redo: the reopen did not go through the history");
}

/// Ctrl+Z on a fold whose group is already reopened changes nothing and does not offer a redo.
#[test]
fn an_undo_of_an_already_reopened_fold_does_nothing() {
    let path = store::testutil::temp_dir("undo-after-reopen").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, inner) = group_with_note(&mut app);
    app.ungroup(&[g]);
    app.reopen_node(g);
    app.step_history(None, false);
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(inner), Some(g), "the group was not dissolved again");
}

/// Join: a tab dropped into a group is back at the top level, at its old position, by Undo; Redo puts it in again.
#[test]
fn a_join_is_undone_and_redone() {
    let path = store::testutil::temp_dir("join-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, _) = group_with_note(&mut app);
    let n = add_note(&mut app, "loose");
    app.edit_pos(n, Some(egui::vec2(40.0, 50.0)));
    app.interaction.drag_origin = vec![(CardId::from(n), app.doc.mirror.pos(n), None)];
    app.edit_pos(n, Some(egui::vec2(300.0, 300.0)));
    app.snap_layout(n, egui::vec2(300.0, 300.0));
    app.apply_drop(CardId::from(n), Some((DropEffect::Join, Some(CardId::from(g)))));
    assert_eq!(app.doc.mirror.group(n), Some(g));
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(n), None);
    assert_eq!(app.doc.mirror.pos(n), Some(egui::vec2(40.0, 50.0)), "back where the drag began");
    assert_eq!(app.layout_pos(n), egui::vec2(40.0, 50.0), "and drawn there");
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(n), Some(g));
    assert_eq!(app.doc.mirror.pos(n), Some(egui::vec2(300.0, 300.0)));
    assert_eq!(app.layout_pos(n), egui::vec2(300.0, 300.0));
}

/// What a drag does to `n` (the layout follows the pointer), then its release.
fn drag_and_release(app: &mut App, n: NodeId, to: egui::Vec2) {
    app.interaction.dragging = Some(CardId::from(n));
    app.interaction.drag_moved = vec![CardId::from(n)];
    app.snap_layout(n, to);
    app.release_drag();
}

/// A card dropped earlier, dragged again and released into a group: Undo puts back its pre-drag position and its
/// earlier drop anchor (not the one the release wrote), Redo the Join, whose move released the anchor.
#[test]
fn undo_of_a_drag_then_join_restores_the_pre_drag_anchor() {
    let path = store::testutil::temp_dir("join-anchor-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, _) = group_with_note(&mut app);
    let n = add_note(&mut app, "loose");
    app.snap_layout(n, egui::vec2(40.0, 50.0));
    app.drop_at(n);
    let earlier = app.doc.mirror.anchor(n);
    assert!(earlier.is_some());
    drag_and_release(&mut app, n, egui::vec2(300.0, 300.0));
    app.apply_drop(CardId::from(n), Some((DropEffect::Join, Some(CardId::from(g)))));
    assert_eq!((app.doc.mirror.group(n), app.doc.mirror.anchor(n)), (Some(g), None), "the move released the drop");
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(n), None);
    assert_eq!(app.doc.mirror.pos(n), Some(egui::vec2(40.0, 50.0)));
    assert_eq!(app.doc.mirror.anchor(n), earlier, "the earlier drop, not the release's");
    app.step_history(None, true);
    assert_eq!((app.doc.mirror.group(n), app.doc.mirror.anchor(n)), (Some(g), None));
}

/// Undo skips a card dropped again since the step: its anchor is no longer the one the step left.
#[test]
fn an_undo_skips_a_card_dropped_again_since() {
    let path = store::testutil::temp_dir("join-anchor-skip").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, _) = group_with_note(&mut app);
    let n = add_note(&mut app, "loose");
    drag_and_release(&mut app, n, egui::vec2(300.0, 300.0));
    app.apply_drop(CardId::from(n), Some((DropEffect::Join, Some(CardId::from(g)))));
    let pos = app.doc.mirror.pos(n);
    app.drop_at(n); // dropped again inside the group, at the same point
    assert_eq!(app.doc.mirror.pos(n), pos, "only the anchor differs");
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(n), Some(g), "left where the user put it");
}

/// Dissolve releases the members' drop anchors; Undo reopens the group and puts each back, Redo releases them again
/// (and the record keeps what it released), a second Undo puts them back again.
#[test]
fn a_fold_is_undone_with_its_members_anchors() {
    let path = store::testutil::temp_dir("fold-anchor-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, inner) = group_with_note(&mut app);
    app.snap_layout(inner, egui::vec2(70.0, 80.0));
    app.drop_at(inner);
    let dropped = app.doc.mirror.anchor(inner);
    assert_eq!(dropped.map(|a| a.group), Some(Some(g)));
    app.ungroup(&[g]);
    assert_eq!((app.doc.mirror.group(inner), app.doc.mirror.anchor(inner)), (None, None));
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(inner), Some(g));
    assert_eq!(app.doc.mirror.anchor(inner), dropped, "the drop is back with the card");
    app.step_history(None, true);
    assert_eq!((app.doc.mirror.group(inner), app.doc.mirror.anchor(inner)), (None, None));
    app.step_history(None, false); // a second undo restores what the redo's fold released
    assert_eq!((app.doc.mirror.group(inner), app.doc.mirror.anchor(inner)), (Some(g), dropped));
}

/// Undo never writes a card into a group that is closed: it would vanish from every level.
#[test]
fn an_undo_into_a_closed_group_is_refused() {
    let path = store::testutil::temp_dir("undo-closed-dest").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, inner) = group_with_note(&mut app);
    let other = add_note(&mut app, "other");
    app.edit_group(other, Some(g));
    app.apply_drop(CardId::from(inner), Some((DropEffect::Eject, None)));
    assert_eq!(app.doc.mirror.group(inner), None);
    assert!(app.toasts.undo.is_some(), "recorded");
    app.close_node(g);
    assert!(!app.nodes.contains_key(&g), "closed");
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(inner), None, "the group is closed, so the card stays out");
    assert!(app.toasts.undo.as_ref().is_none_or(|(_, _, redo)| !redo), "nothing was undone, so no Redo is offered");
}

/// A menu "Move into" on a selection has no drag, yet every card it moved is on the step.
#[test]
fn a_menu_join_of_a_selection_records_every_card() {
    let path = store::testutil::temp_dir("menu-join-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, _) = group_with_note(&mut app);
    let (a, b) = (add_note(&mut app, "a"), add_note(&mut app, "b"));
    app.interaction.selected = [CardId::from(a), CardId::from(b)].into_iter().collect();
    app.apply_drop(CardId::from(a), Some((DropEffect::Join, Some(CardId::from(g)))));
    assert_eq!(app.doc.mirror.group(b), Some(g));
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(a), None);
    assert_eq!(app.doc.mirror.group(b), None, "the other selected card comes back too");
}

/// A release that no drop follows (the window lost focus mid-drag) leaves no origin for a later drop to find.
#[test]
fn a_focus_loss_mid_drag_leaves_no_stale_origin() {
    let path = store::testutil::temp_dir("focus-origin").join("session.mnf");
    let mut app = app_on(&path, 1);
    let n = add_note(&mut app, "n");
    app.interaction.dragging = Some(CardId::from(n));
    app.interaction.drag_moved = vec![CardId::from(n)];
    app.on_window_focus(false);
    assert!(app.interaction.drag_origin.is_empty());
}

/// A selection dropped together comes back together, and a card moved on since is left alone.
#[test]
fn a_selection_join_reverts_each_card_and_skips_one_that_moved_on() {
    let path = store::testutil::temp_dir("join-selection-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, _) = group_with_note(&mut app);
    let (a, b) = (add_note(&mut app, "a"), add_note(&mut app, "b"));
    app.interaction.selected = [CardId::from(a), CardId::from(b)].into_iter().collect();
    app.interaction.drag_origin = vec![(CardId::from(a), None, None), (CardId::from(b), None, None)];
    app.apply_drop(CardId::from(a), Some((DropEffect::Join, Some(CardId::from(g)))));
    assert_eq!(app.doc.mirror.group(b), Some(g));
    let elsewhere = add_group(&mut app, "Elsewhere");
    app.edit_group(b, Some(elsewhere));
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(a), None, "restored");
    assert_eq!(app.doc.mirror.group(b), Some(elsewhere), "moved on, so left alone");
}

/// GroupWith: Undo ungroups both and closes the group it made; Redo brings back the same group id.
#[test]
fn a_group_with_is_undone_and_redone_with_the_same_group() {
    let path = store::testutil::temp_dir("groupwith-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (a, b) = (add_note(&mut app, "a"), add_note(&mut app, "b"));
    app.apply_drop(CardId::from(a), Some((DropEffect::GroupWith, Some(CardId::from(b)))));
    let made = app.doc.mirror.group(a).expect("grouped");
    assert_eq!(app.doc.mirror.group(b), Some(made));
    app.step_history(None, false);
    assert!(app.doc.mirror.group(a).is_none() && app.doc.mirror.group(b).is_none());
    assert!(!app.nodes.contains_key(&made), "the made group is closed");
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(a), Some(made), "the same group id");
    assert_eq!(app.doc.mirror.group(b), Some(made));
}

/// Eject from a nested group goes up one level; Undo puts it back, Redo ejects again.
#[test]
fn an_eject_is_undone_and_redone() {
    let path = store::testutil::temp_dir("eject-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, inner) = group_with_note(&mut app);
    app.apply_drop(CardId::from(inner), Some((DropEffect::Eject, None)));
    assert_eq!(app.doc.mirror.group(inner), None);
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.group(inner), Some(g));
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(inner), None);
}

/// Reparent is an edge: Undo restores the old parent.
#[test]
fn a_reparent_is_undone() {
    let path = store::testutil::temp_dir("reparent-undo").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, a) = group_with_note(&mut app);
    let b = add_note(&mut app, "b");
    app.edit_group(b, Some(g));
    let before = app.doc.mirror.parent(a);
    app.apply_drop(CardId::from(a), Some((DropEffect::Reparent, Some(CardId::from(b)))));
    assert_eq!(app.doc.mirror.parent(a), Some(b));
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.parent(a), before);
}

/// A plain move (no effect) adds no entry; a fresh drop empties redo.
#[test]
fn only_effect_drops_are_recorded_and_a_drop_clears_redo() {
    let path = store::testutil::temp_dir("drop-record").join("session.mnf");
    let mut app = app_on(&path, 1);
    let (g, _) = group_with_note(&mut app);
    let (a, b) = (add_note(&mut app, "a"), add_note(&mut app, "b"));
    app.apply_drop(CardId::from(a), None);
    assert!(app.toasts.undo.is_none(), "a plain move is not recorded");
    app.apply_drop(CardId::from(a), Some((DropEffect::Join, Some(CardId::from(g)))));
    app.step_history(None, false);
    app.apply_drop(CardId::from(b), Some((DropEffect::Join, Some(CardId::from(g)))));
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.group(a), None, "the redo list was emptied by the second drop");
}

/// A merge drops the source group from the selection with the rest of its UI state (`forget_id`).
#[test]
fn a_merged_away_group_leaves_the_selection() {
    let mut app = App::default();
    let (source, target) = (add_group(&mut app, "S"), add_group(&mut app, "T"));
    app.interaction.selected.extend([CardId::from(source), CardId::from(target)]);
    app.merge_groups(source, target);
    assert!(!app.nodes.contains_key(&source));
    assert_eq!(app.interaction.selected, HashSet::from([CardId::from(target)]));
}

/// A Join (or a menu's Move into) onto a group another replica closed after the menu opened is a no-op: the node
/// stays where it is rather than vanishing into the hidden group. A merge onto it is refused the same way.
#[test]
fn a_join_onto_a_group_closed_remotely_does_nothing() {
    use crate::card::DropEffect;
    let path = store::testutil::temp_dir("closed-join-hidden").join("session.mnf");
    let mut app = app_on(&path, 1);
    let g = add_group(&mut app, "G");
    let (n, other_group) = (add_note(&mut app, "n"), add_group(&mut app, "H"));
    assert!(app.save_session());
    let mut other = store::journal::Journal::open(&path, store::model::ActorId(2)).unwrap();
    crate::session_sync::tests::remote_set(&mut other, g, field::CLOSED, FieldValue::Replica(99));
    assert!(app.save_session());
    assert!(!app.nodes.contains_key(&g), "closed remotely, so not shown");
    app.apply_drop(CardId::from(n), Some((DropEffect::Join, Some(CardId::from(g)))));
    app.apply_node_action(&egui::Context::default(), n, crate::node_menu::NodeAction::MoveToGroup(g));
    assert_eq!(app.doc.mirror.group(n), None, "still at the top level");
    assert!(app.nodes.contains_key(&n));
    app.apply_drop(CardId::from(other_group), Some((DropEffect::Merge, Some(CardId::from(g)))));
    assert!(app.nodes.contains_key(&other_group), "the merge into a hidden group is refused");
}

fn path_of(segs: &[&str]) -> TreePath {
    TreePath::of(&segs.iter().map(|s| tree::Seg::Key((*s).to_owned())).collect::<Vec<_>>())
}

fn app_with_card() -> (App, NodeId) {
    let mut app = app_on(&store::testutil::temp_dir("props-undo").join("session.mnf"), 1);
    let card = add_note(&mut app, "n");
    assert!(app.save_session());
    (app, card)
}

fn prop(app: &mut App, card: NodeId, segs: &[&str], leaf: Option<Leaf>) -> PropEdit {
    app.edit_prop(card, field::PROPS, path_of(segs), leaf).expect("a change")
}

#[test]
fn a_property_edit_is_undone_and_redone() {
    let (mut app, card) = app_with_card();
    let edit = prop(&mut app, card, &["a"], Some(Leaf::Int(1)));
    app.record_undo("Set a".into(), UndoKind::Props(vec![edit]));
    app.step_history(None, false);
    assert!(app.doc.mirror.tree(card, field::PROPS).is_none());
    app.step_history(None, true);
    assert_eq!(app.doc.mirror.tree(card, field::PROPS).unwrap().len(), 1);
}

#[test]
fn undoing_a_subtree_delete_restores_every_nested_leaf() {
    let (mut app, card) = app_with_card();
    prop(&mut app, card, &["a", "b"], Some(Leaf::Int(1)));
    prop(&mut app, card, &["a", "c", "d"], Some(Leaf::Str("x".into())));
    let before = app.doc.mirror.trees_of(card);
    let edit = prop(&mut app, card, &["a"], None);
    assert!(app.doc.mirror.tree(card, field::PROPS).is_none());
    app.record_undo("Delete a".into(), UndoKind::Props(vec![edit]));
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.trees_of(card), before);
    app.step_history(None, true);
    assert!(app.doc.mirror.tree(card, field::PROPS).is_none());
}

#[test]
fn an_undo_skips_an_edit_whose_register_changed_since() {
    let (mut app, card) = app_with_card();
    let edit = prop(&mut app, card, &["a"], Some(Leaf::Int(1)));
    app.record_undo("Set a".into(), UndoKind::Props(vec![edit]));
    prop(&mut app, card, &["a"], Some(Leaf::Int(2))); // changed again (or by another replica)
    app.step_history(None, false);
    assert_eq!(app.doc.mirror.tree(card, field::PROPS).unwrap()[&path_of(&["a"])], Leaf::Int(2));
    assert!(app.undo.take(None, false).is_none(), "an entry that restored nothing is dropped");
}

#[test]
fn an_undo_of_a_closed_card_does_nothing() {
    let (mut app, card) = app_with_card();
    let edit = prop(&mut app, card, &["a"], Some(Leaf::Int(1)));
    app.record_undo("Set a".into(), UndoKind::Props(vec![edit]));
    app.remove_node(card);
    app.step_history(None, false);
    assert!(app.undo.take(None, false).is_none(), "nothing was restored, so the entry is dropped");
    assert!(!app.doc.writes.tree_queued(card, field::PROPS));
}

#[test]
fn undoing_a_body_edit_refreshes_the_open_level() {
    let mut app = App::default();
    let id = app.alloc_node_id();
    app.insert_inline_json_at(id, None);
    let path = crate::store::body::pointer_path(app.doc.mirror.tree(id, field::BODY).unwrap(), "").unwrap();
    let edit = app.edit_prop(id, field::BODY, path, Some(Leaf::Int(7))).unwrap();
    app.record_undo("Edit".into(), UndoKind::Props(vec![edit]));
    app.refresh_inline(id);
    app.current_group = Some(id);
    app.sync_json_level();
    assert_eq!(*app.json_level.as_ref().unwrap().value, serde_json::json!(7));
    app.step_history(None, false);
    assert_eq!(*app.json_level.as_ref().unwrap().value, serde_json::json!({}));
}

/// `clear_undo` (the `CLEARUNDO` verb) leaves nothing to undo or redo and no Undo on the toast.
#[test]
fn clearing_undo_empties_both_lists_and_the_toast() {
    let mut app = App::default();
    app.record_undo("a".into(), fold(node(1)));
    app.record_undo("b".into(), fold(node(2)));
    let entry = app.undo.take(None, false).expect("newest");
    app.undo.put(entry, true);
    app.clear_undo();
    assert!(app.undo.take(None, false).is_none() && app.undo.take(None, true).is_none());
    assert!(app.toasts.undo.is_none());
}
