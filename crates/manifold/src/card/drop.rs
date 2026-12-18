//! Graph view's drag-and-drop rules: what a card released over a target does.

use super::*;

/// What a dragged card was released over (see `App::drop_target`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DropTarget {
    /// The toolbar's back button, inside a group.
    BackButton,
    Card(CardKind),
}

/// What a drop does (`App::apply_drop`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DropEffect {
    /// Out of its group, one level up.
    Eject,
    /// A group onto a group: its members move into the target, and it goes.
    Merge,
    /// Into the target group.
    Join,
    /// A tab onto a tab at the top level: a new group of both.
    GroupWith,
    /// A tab onto a sibling tab inside a group: the target becomes its
    /// parent.
    Reparent,
    /// A file card onto a tab asking for a file: the card answers the ask and stays where it is. Never from
    /// `drop_action`: it needs the target's ask (`App::drop_target`).
    Give,
}

impl DropEffect {
    /// What a drop says it will do, naming the target after it: "Merge into Research". Eject has no target card.
    pub(crate) fn hint(self, target: &str) -> String {
        match self {
            DropEffect::Eject => "Move out of group".to_owned(),
            DropEffect::Merge => format!("Merge into {target}"),
            DropEffect::Join => format!("Move into {target}"),
            DropEffect::GroupWith => format!("Group with {target}"),
            DropEffect::Reparent => format!("Make child of {target}"),
            DropEffect::Give => format!("Give to {target}"),
        }
    }
}

/// Every drag-and-drop rule in Graph view, for every kind. A group dropped on a group merges into it; the
/// node menu's "Move into <group>" (`NodeAction::MoveToGroup`) is always a Join, so it nests one instead.
pub(crate) fn drop_action(dragged: CardKind, target: DropTarget, inside_group: bool) -> Option<DropEffect> {
    // A tab, live or sleeping, on both sides of a tab-onto-tab drop.
    let tabs = |onto: CardKind| dragged.ty == TYPE_TAB && onto.ty == TYPE_TAB;
    match (target, inside_group) {
        (DropTarget::BackButton, true) => Some(DropEffect::Eject),
        (DropTarget::Card(onto), _) if is_container(dragged.ty) && is_container(onto.ty) => Some(DropEffect::Merge),
        (DropTarget::Card(onto), _) if can_contain(dragged, onto) => Some(DropEffect::Join),
        (DropTarget::Card(onto), false) if tabs(onto) => Some(DropEffect::GroupWith),
        (DropTarget::Card(onto), true) if tabs(onto) => Some(DropEffect::Reparent),
        // A virtual card is carried, never moved or contained: dropped on any card that takes drops it is a Join, and
        // its source decides what that means (`VirtualSource::on_drop`).
        (DropTarget::Card(_), _) if dragged.ty.starts_with(crate::store::model::TYPE_VIRTUAL_PREFIX) => {
            Some(DropEffect::Join)
        }
        _ => None,
    }
}
