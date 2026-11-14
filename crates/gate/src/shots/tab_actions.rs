//! `tabview-actions-click`: the Tab actions popup's rows, asserted rather than shot.

use std::io;

use super::session::new_ids;
use super::{rect, Shots};
use crate::check::check;
use crate::state::{State, TAB_ACTIONS, TAB_ACTIONS_CLOSE_TAB, TAB_ACTIONS_DUPLICATE, TAB_ACTIONS_PIN};

impl Shots {
    /// The popup's Pin row pins the focused tab, its Duplicate row adds a card, its Close Tab row removes one.
    pub(super) fn tab_actions_click(&mut self) -> io::Result<()> {
        let pinned = |s: &mut Self| -> io::Result<usize> {
            Ok(s.state()?.cards().iter().filter(|c| c["pinned"].as_bool() == Some(true)).count())
        };
        let (pins0, cards0) = (pinned(self)?, self.card_count()?);
        self.click_named(TAB_ACTIONS)?;
        self.click_named(TAB_ACTIONS_PIN)?;
        check("Tab actions > Pin pins the tab", pinned(self)? == pins0 + 1);
        // Unpinned again: a pin left behind holds the tab in place under every later view.
        send!(self, "TOGGLEPIN", "WAITIDLE")?;
        check("Ctrl+P unpins it", pinned(self)? == pins0);
        let before = self.session()?;
        self.click_named(TAB_ACTIONS)?;
        self.inst.click_control(TAB_ACTIONS_DUPLICATE)?;
        self.settle()?;
        check("Tab actions > Duplicate adds a card", self.card_count()? == cards0 + 1);
        self.click_named(TAB_ACTIONS)?;
        self.inst.click_control(TAB_ACTIONS_CLOSE_TAB)?;
        self.settle()?;
        let now = self.card_count()?;
        check(&format!("Tab actions > Close Tab removes the tab ({now} vs {cards0})"), now == cards0);
        // Back as it was: the duplicate closed and the tab reopened (`restore`), then opened by its id (which wakes it;
        // the step has other tabs by now), so the tab is live and focused for the views after this one. The step would
        // put back the cards but not the tab's engine or focus.
        let closed = new_ids(&self.session()?, &before);
        let [id] = closed.as_slice() else { return Err(io::Error::other(format!("Close Tab closed {closed:?}"))) };
        self.restore(&before)?;
        let [x0, y0, x1, y1] = rect(self.state()?.require_card(id).map_err(io::Error::other)?)?;
        send!(self, format!("DOUBLECLICK {} {}", ((x0 + x1) / 2.0) as i64, ((y0 + y1) / 2.0) as i64))?;
        check("The reopened tab opens in Tab view", self.inst.export_until("tab-view", State::tab_view)?.tab_view());
        self.settle()
    }
}
