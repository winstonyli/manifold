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
}

/// One open ask of a tab.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingAsk {
    pub(crate) origin: AskOrigin,
    pub(crate) ask: Ask,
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
    /// Queues the host's ask `id`. Past `MAX_WAITING_ASKS`, or a list with nothing to pick, it is answered with its
    /// default at once and never queued.
    pub(crate) fn receive_ask(&mut self, id: u32, ask: Ask) {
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
        self.asks.push_back(PendingAsk { origin: AskOrigin::Host(id), ask, text, row });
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
        }
        Some(origin)
    }
}

#[cfg(test)]
mod tests;
