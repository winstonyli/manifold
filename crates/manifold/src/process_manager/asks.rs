//! A tab's open asks (`ViewToHost::Ask`): what the engine wants answered, in arrival order, and the rules for
//! queuing one. The front one is the one shown (`App::tab_shows_ask`); `page_asks` decides which waiting `Select`s go.

use super::ViewTab;
use manifold_view_protocol::{Answer, Ask, DialogKind, HostToView};

/// How many asks wait in one tab's queue; the next one is answered with its default at once.
pub(crate) const MAX_WAITING_ASKS: usize = 16;

/// Who raised an ask, and so who an answer goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskOrigin {
    /// The engine's host, which numbered it `id`.
    Host(u32),
    /// The app itself: a pending close's `Leave` question (`closed::pending`). Nothing goes to the host when it ends.
    Close,
}

/// One open ask of a tab.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingAsk {
    pub(crate) origin: AskOrigin,
    pub(crate) ask: Ask,
    /// The tab's url when the ask arrived: the page its dialog names, fixed while it shows (the tab's url can move
    /// first: an address-bar load, a synced edit, a host reporting a commit after the new page's dialog). Empty for a
    /// close's `Leave`, which names no page.
    pub(crate) page: String,
    /// A prompt's field, which starts as its `default` and which the user edits while the dialog is up.
    pub(crate) text: String,
    /// A list's highlighted row: its `selected` item on arrival, then wherever the keys and pointer move it.
    pub(crate) row: Option<u32>,
}

/// Whether a list has nothing the user could pick.
fn nothing_pickable(ask: &Ask) -> bool {
    matches!(ask, Ask::Select { items, .. } if !items.iter().any(|item| item.enabled && !item.group))
}

impl ViewTab {
    /// Queues the host's ask `id`, raised by the page at `page` (the tab's url now). Past `MAX_WAITING_ASKS`, or a list
    /// with nothing to pick, it is answered with its default at once and never queued.
    pub(crate) fn receive_ask(&mut self, id: u32, ask: Ask, page: &str) {
        let default = ask.default_answer();
        let refuse = self.asks.len() >= MAX_WAITING_ASKS || nothing_pickable(&ask);
        let text = match &ask {
            Ask::Dialog { kind: DialogKind::Prompt { default }, .. } => default.clone(),
            _ => String::new(),
        };
        let row = match &ask {
            Ask::Select { selected, .. } => *selected,
            _ => None,
        };
        self.asks.push_back(PendingAsk { origin: AskOrigin::Host(id), ask, page: page.to_owned(), text, row });
        if refuse {
            self.answer_at(self.asks.len() - 1, default);
        }
    }

    /// The host took ask `id` back: drops it with no answer. An id it does not hold (a withdraw that crossed the
    /// user's answer) changes nothing.
    pub(crate) fn withdraw_ask(&mut self, id: u32) {
        self.asks.retain(|a| a.origin != AskOrigin::Host(id));
    }

    /// Removes the ask at `index` and sends its host `answer`. Returns the origin it had, `None` when `index` holds
    /// no ask.
    pub(crate) fn answer_at(&mut self, index: usize, answer: Answer) -> Option<AskOrigin> {
        let PendingAsk { origin, .. } = self.asks.remove(index)?;
        match origin {
            AskOrigin::Host(id) => {
                self.send(&HostToView::Answer { id, answer });
            }
            AskOrigin::Close => {}
        }
        Some(origin)
    }

    /// Whether the engine itself has a dialog up here (an `Ask::Dialog` of a host's; a `Select` or a close's `Leave`
    /// does not count): the page is blocked on the user already.
    pub(crate) fn has_engine_dialog(&self) -> bool {
        self.asks.iter().any(|a| matches!((a.origin, &a.ask), (AskOrigin::Host(_), Ask::Dialog { .. })))
    }

    /// Whether a close's `Leave` is queued here.
    pub(crate) fn has_close_question(&self) -> bool {
        self.asks.iter().any(|a| a.origin == AskOrigin::Close)
    }

    /// Puts a pending close's `Leave` question at the front of the queue, so it shows first.
    pub(crate) fn ask_close_question(&mut self) {
        let ask = Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: None };
        self.asks.push_front(PendingAsk {
            origin: AskOrigin::Close,
            ask,
            page: String::new(),
            text: String::new(),
            row: None,
        });
    }

    /// Drops every close `Leave` queued here, with no answer (its close is over).
    pub(crate) fn drop_close_questions(&mut self) {
        self.asks.retain(|a| a.origin != AskOrigin::Close);
    }
}

#[cfg(test)]
mod tests;
