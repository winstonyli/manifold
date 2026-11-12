//! The page's mouse cursor as an engine reports it: the CSS cursor keywords, closed and payload-free.

use serde::{Deserialize, Serialize};

/// A CSS cursor keyword a page's cursor resolved to (`ViewToHost::Cursor`). `Default` is the arrow and the type's
/// `Default`. There is no `auto`: every engine resolves it before reporting. Hosts write `PageCursor::None` in
/// full, never a glob import, so `None` does not shadow `Option::None`. The variant order is the wire form.
#[rustfmt::skip]
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PageCursor {
    None,
    #[default]
    Default,
    Pointer,
    ContextMenu,
    Help,
    Progress,
    Wait,
    Cell,
    Crosshair,
    Text,
    VerticalText,
    Alias,
    Copy,
    Move,
    NoDrop,
    NotAllowed,
    Grab,
    Grabbing,
    EResize,
    NResize,
    NeResize,
    NwResize,
    SResize,
    SeResize,
    SwResize,
    WResize,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
    AllScroll,
    ZoomIn,
    ZoomOut,
}

impl PageCursor {
    /// Every cursor, in declaration order.
    pub const ALL: [PageCursor; 35] = [
        PageCursor::None,
        PageCursor::Default,
        PageCursor::Pointer,
        PageCursor::ContextMenu,
        PageCursor::Help,
        PageCursor::Progress,
        PageCursor::Wait,
        PageCursor::Cell,
        PageCursor::Crosshair,
        PageCursor::Text,
        PageCursor::VerticalText,
        PageCursor::Alias,
        PageCursor::Copy,
        PageCursor::Move,
        PageCursor::NoDrop,
        PageCursor::NotAllowed,
        PageCursor::Grab,
        PageCursor::Grabbing,
        PageCursor::EResize,
        PageCursor::NResize,
        PageCursor::NeResize,
        PageCursor::NwResize,
        PageCursor::SResize,
        PageCursor::SeResize,
        PageCursor::SwResize,
        PageCursor::WResize,
        PageCursor::EwResize,
        PageCursor::NsResize,
        PageCursor::NeswResize,
        PageCursor::NwseResize,
        PageCursor::ColResize,
        PageCursor::RowResize,
        PageCursor::AllScroll,
        PageCursor::ZoomIn,
        PageCursor::ZoomOut,
    ];

    /// The CSS keyword: the one copy of the 35 names, used by `EXPORTSTATE` and the gate's expectation table.
    pub fn css_name(self) -> &'static str {
        match self {
            PageCursor::None => "none",
            PageCursor::Default => "default",
            PageCursor::Pointer => "pointer",
            PageCursor::ContextMenu => "context-menu",
            PageCursor::Help => "help",
            PageCursor::Progress => "progress",
            PageCursor::Wait => "wait",
            PageCursor::Cell => "cell",
            PageCursor::Crosshair => "crosshair",
            PageCursor::Text => "text",
            PageCursor::VerticalText => "vertical-text",
            PageCursor::Alias => "alias",
            PageCursor::Copy => "copy",
            PageCursor::Move => "move",
            PageCursor::NoDrop => "no-drop",
            PageCursor::NotAllowed => "not-allowed",
            PageCursor::Grab => "grab",
            PageCursor::Grabbing => "grabbing",
            PageCursor::EResize => "e-resize",
            PageCursor::NResize => "n-resize",
            PageCursor::NeResize => "ne-resize",
            PageCursor::NwResize => "nw-resize",
            PageCursor::SResize => "s-resize",
            PageCursor::SeResize => "se-resize",
            PageCursor::SwResize => "sw-resize",
            PageCursor::WResize => "w-resize",
            PageCursor::EwResize => "ew-resize",
            PageCursor::NsResize => "ns-resize",
            PageCursor::NeswResize => "nesw-resize",
            PageCursor::NwseResize => "nwse-resize",
            PageCursor::ColResize => "col-resize",
            PageCursor::RowResize => "row-resize",
            PageCursor::AllScroll => "all-scroll",
            PageCursor::ZoomIn => "zoom-in",
            PageCursor::ZoomOut => "zoom-out",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_CURSOR_VARIANTS: usize = 35;

    /// The index of each variant in `PageCursor::ALL`. Exhaustive on purpose: a new variant does not compile until
    /// it has an index here.
    fn page_cursor_slot(c: PageCursor) -> usize {
        match c {
            PageCursor::None => 0,
            PageCursor::Default => 1,
            PageCursor::Pointer => 2,
            PageCursor::ContextMenu => 3,
            PageCursor::Help => 4,
            PageCursor::Progress => 5,
            PageCursor::Wait => 6,
            PageCursor::Cell => 7,
            PageCursor::Crosshair => 8,
            PageCursor::Text => 9,
            PageCursor::VerticalText => 10,
            PageCursor::Alias => 11,
            PageCursor::Copy => 12,
            PageCursor::Move => 13,
            PageCursor::NoDrop => 14,
            PageCursor::NotAllowed => 15,
            PageCursor::Grab => 16,
            PageCursor::Grabbing => 17,
            PageCursor::EResize => 18,
            PageCursor::NResize => 19,
            PageCursor::NeResize => 20,
            PageCursor::NwResize => 21,
            PageCursor::SResize => 22,
            PageCursor::SeResize => 23,
            PageCursor::SwResize => 24,
            PageCursor::WResize => 25,
            PageCursor::EwResize => 26,
            PageCursor::NsResize => 27,
            PageCursor::NeswResize => 28,
            PageCursor::NwseResize => 29,
            PageCursor::ColResize => 30,
            PageCursor::RowResize => 31,
            PageCursor::AllScroll => 32,
            PageCursor::ZoomIn => 33,
            PageCursor::ZoomOut => 34,
        }
    }

    #[test]
    fn all_lists_every_variant_in_declaration_order() {
        assert_eq!(PageCursor::ALL.len(), PAGE_CURSOR_VARIANTS);
        for (i, c) in PageCursor::ALL.iter().enumerate() {
            assert_eq!(*c as usize, i);
            assert_eq!(page_cursor_slot(*c), i);
        }
    }

    #[test]
    fn css_names_are_the_keywords() {
        assert_eq!(PageCursor::None.css_name(), "none");
        assert_eq!(PageCursor::ContextMenu.css_name(), "context-menu");
        assert_eq!(PageCursor::NwseResize.css_name(), "nwse-resize");
        assert_eq!(PageCursor::ZoomOut.css_name(), "zoom-out");
        let names: std::collections::HashSet<_> = PageCursor::ALL.iter().map(|c| c.css_name()).collect();
        assert_eq!(names.len(), 35);
    }
}
