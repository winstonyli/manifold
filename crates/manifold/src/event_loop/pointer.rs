//! The page's press: which tab the buttons went down on, and which of them are still down. A release of a held
//! button goes to that tab wherever it lands (a release over the toolbar would otherwise never reach the page, and
//! the engine would keep the button held), and each move to that tab carries the held set as
//! `InputEvent::MouseMove::buttons`, so hosts keep no button state of their own.

use crate::store::model::NodeId;

/// A press forwarded to a page whose buttons are not all released yet (`PageInput::press`). `held` is a
/// `manifold_view_protocol::buttons` set and never empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Press {
    pub(crate) page: NodeId,
    pub(crate) held: u8,
}

/// `bit` went down on `page`: added to the press on the same page, or the start of a press when none is held. A
/// press on another page while one is held leaves it alone: the first page still holds its buttons and must get their
/// releases (the page cursor spec's focus-change cancel ends that case); the new page's release then goes by the
/// content rule, as before.
pub(crate) fn pressed(press: Option<Press>, page: NodeId, bit: u8) -> Press {
    match press {
        Some(p) if p.page == page => Press { page, held: p.held | bit },
        Some(p) => p,
        None => Press { page, held: bit },
    }
}

/// `bit` came up: the page its press went to, if `bit` was held. The press ends when no button is left.
pub(crate) fn released(press: &mut Option<Press>, bit: u8) -> Option<NodeId> {
    let p = press.as_mut().filter(|p| p.held & bit != 0)?;
    let page = p.page;
    p.held &= !bit;
    if p.held == 0 {
        *press = None;
    }
    Some(page)
}

/// The buttons a move to `page` carries: the held set of a press on that page, else none.
pub(crate) fn held_on(press: Option<Press>, page: NodeId) -> u8 {
    press.filter(|p| p.page == page).map_or(0, |p| p.held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::model::ActorId;
    use manifold_view_protocol::buttons::{LEFT, MIDDLE, RIGHT};

    fn page(n: u64) -> NodeId {
        NodeId { actor: ActorId(1), counter: n }
    }

    #[test]
    fn a_second_button_on_the_same_page_joins_the_press() {
        let p = pressed(None, page(1), LEFT);
        assert_eq!(p, Press { page: page(1), held: LEFT });
        assert_eq!(pressed(Some(p), page(1), RIGHT), Press { page: page(1), held: LEFT | RIGHT });
    }

    #[test]
    fn a_press_on_another_page_leaves_the_first_page_holding_its_buttons() {
        let p = Press { page: page(1), held: LEFT | MIDDLE };
        assert_eq!(pressed(Some(p), page(2), RIGHT), p, "page 1 still gets its releases");
    }

    #[test]
    fn a_held_release_goes_to_the_press_page_and_the_last_ends_the_press() {
        let mut p = Some(Press { page: page(3), held: LEFT | RIGHT });
        assert_eq!(released(&mut p, LEFT), Some(page(3)));
        assert_eq!(p, Some(Press { page: page(3), held: RIGHT }));
        assert_eq!(released(&mut p, RIGHT), Some(page(3)));
        assert_eq!(p, None);
    }

    #[test]
    fn a_release_of_a_button_not_held_has_no_page() {
        let mut p = Some(Press { page: page(3), held: LEFT });
        assert_eq!(released(&mut p, MIDDLE), None);
        assert_eq!(p, Some(Press { page: page(3), held: LEFT }));
        assert_eq!(released(&mut None, LEFT), None);
    }

    #[test]
    fn moves_carry_the_held_set_only_to_the_press_page() {
        let p = Some(Press { page: page(1), held: LEFT | MIDDLE });
        assert_eq!(held_on(p, page(1)), LEFT | MIDDLE);
        assert_eq!(held_on(p, page(2)), 0);
        assert_eq!(held_on(None, page(1)), 0);
    }
}
