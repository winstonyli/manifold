//! A tab's open asks (`ViewToHost::Ask`): what the engine wants answered, in arrival order, and the rules for
//! queuing one. The front one is the one shown (`App::tab_shows_ask`); `page_asks` decides which waiting `Select`s go.

use super::ViewTab;
use crate::page_asks::passkey::{guard_open, PasskeyLabels};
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
    /// A passkey ask's drawing state, created on its first frame (`build_passkey_ask`); `None` for other asks.
    pub(crate) passkey: Option<PasskeyUi>,
}

/// What a passkey ask's buttons mean: never a position, so a signal or a reordering cannot make a press mean another
/// button.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Choice {
    /// Make the passkey. `replaces` is the id of the record the Replace label named.
    Save {
        replaces: Option<String>,
    },
    /// Sign in with the passkey of this id.
    Pick(String),
    Cancel,
}

/// A press that waits on Windows Hello: which `PasskeyVerified` it is for, and what the user chose.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Verifying {
    pub(crate) nonce: u64,
    pub(crate) choice: Choice,
}

/// A passkey ask's state between frames: when it was shown (`shown`, restarted by a refused press), when it was last
/// drawn, what it said (frozen on the first frame so a signal cannot move a button under the pointer) and what the
/// input guard has seen (Decisions, "The input guard").
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PasskeyUi {
    pub(crate) shown: f64,
    pub(crate) last_frame: f64,
    /// The pointer has been seen off every approving button since `shown`.
    pub(crate) off_seen: bool,
    /// The button that took keyboard focus in a frame with an arrow key, while it keeps it.
    pub(crate) arrowed: Option<Choice>,
    pub(crate) labels: PasskeyLabels,
    /// The choice under the pointer (once `off_seen`), and since when: what a click is weighed by.
    pub(crate) pointed: Option<(Choice, f64)>,
    /// The choice holding `arrowed` focus, and since when: what Enter or Space is weighed by.
    pub(crate) focused: Option<(Choice, f64)>,
    pub(crate) verifying: Option<Verifying>,
}

impl PasskeyUi {
    /// The state of an ask drawn for the first time at frame time `now`, saying `labels` from now on.
    pub(crate) fn new(labels: PasskeyLabels, now: f64) -> Self {
        Self {
            shown: now,
            last_frame: now,
            off_seen: false,
            arrowed: None,
            labels,
            pointed: None,
            focused: None,
            verifying: None,
        }
    }
}

/// Whether a press of `choice` at `now` may count: a click (`key` false) by the pointer's rest on it, Enter or Space
/// (`key` true) by the keyboard focus's. When it may not, the guard restarts: `shown` moves to `now` and both rests
/// are forgotten, so a user clicking again and again at one spot never arms it.
pub(crate) fn guard_press(ui: &mut PasskeyUi, choice: &Choice, key: bool, now: f64) -> bool {
    let slot = if key { &ui.focused } else { &ui.pointed };
    let entered = slot.as_ref().filter(|(c, _)| c == choice).map(|(_, since)| *since);
    settle_guard(ui, guard_open(ui.shown, entered, now), now)
}

/// `guard_press` for Escape, which has no button to rest on: it counts once the ask has shown for 500 ms.
pub(crate) fn guard_escape(ui: &mut PasskeyUi, now: f64) -> bool {
    settle_guard(ui, guard_open(ui.shown, Some(ui.shown), now), now)
}

fn settle_guard(ui: &mut PasskeyUi, open: bool, now: f64) -> bool {
    if !open {
        ui.shown = now;
        (ui.pointed, ui.focused) = (None, None);
    }
    open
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
        let page = page.to_owned();
        self.asks.push_back(PendingAsk { origin: AskOrigin::Host(id), ask, page, text, row, passkey: None });
        if refuse {
            self.answer_at(self.asks.len() - 1, default);
        }
    }

    /// The host took ask `id` back: drops it with no answer. An id it does not hold (a withdraw that crossed the
    /// user's answer) changes nothing.
    pub(crate) fn withdraw_ask(&mut self, id: u32) {
        self.asks.retain(|a| a.origin != AskOrigin::Host(id));
    }

    /// Removes the ask at `index` and returns it, `None` when `index` holds no ask. Nothing is sent.
    pub(crate) fn take_ask_at(&mut self, index: usize) -> Option<PendingAsk> {
        self.asks.remove(index)
    }

    /// Sends the host `answer` to its ask `id`. Returns whether it was queued for the host.
    pub(crate) fn answer_host(&mut self, id: u32, answer: Answer) -> bool {
        self.send(&HostToView::Answer { id, answer })
    }

    /// Removes the ask at `index` and sends its host `answer`. Returns the origin it had, `None` when `index` holds
    /// no ask.
    pub(crate) fn answer_at(&mut self, index: usize, answer: Answer) -> Option<AskOrigin> {
        let origin = self.take_ask_at(index)?.origin;
        if let AskOrigin::Host(id) = origin {
            self.answer_host(id, answer);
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
            passkey: None,
        });
    }

    /// Drops every close `Leave` queued here, with no answer (its close is over).
    pub(crate) fn drop_close_questions(&mut self) {
        self.asks.retain(|a| a.origin != AskOrigin::Close);
    }
}

#[cfg(test)]
mod tests;
