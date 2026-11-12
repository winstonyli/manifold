//! The page's press: which tab the buttons went down on, and which of them are still down. A release of a held
//! button goes to that tab wherever it lands (a release over the toolbar would otherwise never reach the page, and
//! the engine would keep the button held), and each move to that tab carries the held set as
//! `InputEvent::MouseMove::buttons`, so hosts keep no button state of their own.

use crate::store::model::NodeId;
use crate::App;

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

impl App {
    /// Whether the pointer at `(x, y)` (physical window pixels) is over the primary pane's content: inside the window
    /// (the size `viewport.rs` reads), below the chrome and, while a split is open, left of its divider.
    pub(super) fn pointer_in_content(&self, x: f64, y: f64) -> bool {
        let size = self.window.as_ref().map_or(winit::dpi::PhysicalSize::new(1024, 768), |w| w.inner_size());
        let in_primary_pane = self.split_divider_x_px().is_none_or(|divider| x < divider);
        let in_window = x >= 0.0 && x < size.width as f64 && y < size.height as f64;
        in_window && y >= self.chrome_height_px() as f64 && in_primary_pane
    }
}

#[cfg(test)]
mod tests;
