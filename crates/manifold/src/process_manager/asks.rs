//! A tab's open asks (`ViewToHost::Ask`): what the engine wants answered, in arrival order, and the rules for
//! queuing one. The front one is the one shown (`App::tab_shows_ask`); `page_asks` decides which waiting `Select`s go.

use super::ViewTab;
use crate::page_asks::guard::{Guard, GuardLabels};
use manifold_view_protocol::{Answer, Ask, DialogKind, HostToView, Secret};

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
    /// The tab's committed page when the ask arrived (`App::committed_url`): the page its dialog names, fixed while it
    /// shows (the tab's url can move first: an address-bar load, a synced edit, a host reporting a commit after
    /// the new page's dialog). Empty for a close's `Leave`, which names no page.
    pub(crate) page: String,
    /// What the dialog keeps between frames (`AskUi`).
    pub(crate) ui: AskUi,
}

/// What an ask keeps between frames, by how it is drawn: one variant per drawing.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant, reason = "at most 16 asks wait per tab, so the guard's size costs nothing")]
pub(crate) enum AskUi {
    /// A confirm dialog with nothing to keep.
    Plain,
    /// A prompt's field, which starts as its `default` and which the user edits while the dialog is up.
    Prompt(String),
    /// A list's highlighted row: its `selected` item on arrival, then wherever the keys and pointer move it.
    List(Option<u32>),
    /// A passkey ask's drawing state, created on its first frame (`build_passkey_ask`).
    Passkey(Option<PasskeyUi>),
    /// A permission ask's drawing state, created on its first frame (`build_permission_ask`).
    Permission(Option<PermissionUi>),
    /// A sign-in ask's drawing state and typed text, created on its first frame (`build_signin_ask`).
    SignIn(Option<SignInUi>),
    /// A file ask's rows and picks, created on its first frame (`build_file_ask`).
    File(Option<crate::page_asks::file::FileUi>),
    /// A menu's highlighted row and which rows show (`build_page_menu`).
    Menu(crate::page_asks::menu::MenuUi),
    /// An outside link's program and box (`build_launch_ask`).
    Launch(LaunchUi),
}

impl AskUi {
    /// The state `ask` starts with.
    pub(crate) fn for_ask(ask: &Ask) -> AskUi {
        match ask {
            Ask::Dialog { kind: DialogKind::Prompt { default }, .. } => AskUi::Prompt(default.clone()),
            Ask::Select { selected, .. } => AskUi::List(*selected),
            Ask::Passkey(_) => AskUi::Passkey(None),
            Ask::Permission { .. } => AskUi::Permission(None),
            Ask::SignIn { .. } => AskUi::SignIn(None),
            Ask::File { .. } => AskUi::File(None),
            Ask::Menu { .. } => AskUi::Menu(Default::default()),
            Ask::Launch { .. } => AskUi::Launch(Default::default()),
            Ask::Dialog { .. } => AskUi::Plain,
        }
    }

    /// Whether its drawing state is there: a guarded ask's is created on its first frame, any other's on arrival.
    pub(crate) fn drawn(&self) -> bool {
        match self {
            AskUi::Passkey(ui) => ui.is_some(),
            AskUi::Permission(ui) => ui.is_some(),
            AskUi::SignIn(ui) => ui.is_some(),
            AskUi::File(ui) => ui.is_some(),
            AskUi::Launch(ui) => ui.shown.is_some(),
            AskUi::Plain | AskUi::Prompt(_) | AskUi::List(_) | AskUi::Menu(_) => true,
        }
    }

    /// Keeps the one program lookup an ask made when it arrived (`App::ask_program`): a system lookup per frame would
    /// be slow, and a label must not change under the pointer. Only a menu and a launch box name a program.
    pub(crate) fn keep_program(&mut self, program: Option<String>) {
        match self {
            AskUi::Menu(menu) => menu.program = program,
            AskUi::Launch(launch) => launch.program = program,
            _ => {}
        }
    }
}

/// What a guarded ask's buttons mean: never a position, so a signal or a reordering cannot make a press mean another
/// button.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Choice {
    /// Make the passkey. `replaces` is the id of the record the Replace label named.
    Save {
        replaces: Option<String>,
    },
    /// Sign in with the passkey of this id.
    Pick(String),
    /// Let the page use what it asked for.
    Allow,
    /// Refuse a permission ask.
    Block,
    /// Send the typed credentials.
    SignIn,
    /// Give the page the files picked in the dialog's rows.
    Upload,
    /// Open the app's own file picker: the page gets what the user picks there, nothing from this press.
    Disk,
    Cancel,
}

impl Choice {
    /// Whether the choice approves what the page asked for: the buttons the guard sets apart (`Save`, `Pick`, `Allow`,
    /// `SignIn` and `Upload`). `Block`, `Cancel` and `Disk` (which hands over nothing until the user picks in the
    /// system's picker) are the safe ones.
    pub(crate) fn approves(&self) -> bool {
        !matches!(self, Choice::Cancel | Choice::Block | Choice::Disk)
    }
}

/// A press that waits on Windows Hello: which `PasskeyVerified` it is for, and what the user chose.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Verifying {
    pub(crate) nonce: u64,
    pub(crate) choice: Choice,
}

/// A passkey ask's state between frames: the input guard, what it said (frozen on the first frame so a signal cannot
/// move a button under the pointer) and the Windows Hello press it waits on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PasskeyUi {
    pub(crate) guard: Guard,
    pub(crate) labels: GuardLabels,
    pub(crate) verifying: Option<Verifying>,
}

impl PasskeyUi {
    /// The state of an ask drawn for the first time at frame time `now`, saying `labels` from now on.
    pub(crate) fn new(labels: GuardLabels, now: f64) -> Self {
        Self { guard: Guard::new(now), labels, verifying: None }
    }
}

/// A permission ask's state between frames: the input guard, what it said (frozen on the first frame) and the remember
/// box: `None` when there is no jar to keep a grant in, else whether it is checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PermissionUi {
    pub(crate) guard: Guard,
    pub(crate) labels: GuardLabels,
    pub(crate) remember: Option<bool>,
}

/// A launch ask's state between frames: the program that opens its scheme (looked up once, `AskUi::keep_program`) and
/// the box, created on its first frame with the same guard, words and remember tick as a permission's.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LaunchUi {
    pub(crate) program: Option<String>,
    pub(crate) shown: Option<PermissionUi>,
}

/// A sign-in ask's state between frames: the input guard, what it said and the two fields. It lives only as long as
/// the ask: the app keeps no credential.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SignInUi {
    pub(crate) guard: Guard,
    pub(crate) labels: GuardLabels,
    pub(crate) user: String,
    pub(crate) password: Secret,
}

/// Whether a list has nothing the user could pick.
fn nothing_pickable(ask: &Ask) -> bool {
    matches!(ask, Ask::Select { items, .. } if !items.iter().any(|item| item.enabled && !item.group))
}

impl ViewTab {
    /// Queues the host's ask `id`, raised by the page at `page` (the tab's committed page now). Past
    /// `MAX_WAITING_ASKS`, or a list with nothing to pick, it is answered with its default at once and never
    /// queued.
    pub(crate) fn receive_ask(&mut self, id: u32, ask: Ask, page: &str) {
        let default = ask.default_answer();
        let refuse = self.asks.len() >= MAX_WAITING_ASKS || nothing_pickable(&ask);
        let ui = AskUi::for_ask(&ask);
        let page = page.to_owned();
        self.asks.push_back(PendingAsk { origin: AskOrigin::Host(id), ask, page, ui });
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
        self.asks.push_front(PendingAsk { origin: AskOrigin::Close, ask, page: String::new(), ui: AskUi::Plain });
    }

    /// Drops every close `Leave` queued here, with no answer (its close is over).
    pub(crate) fn drop_close_questions(&mut self) {
        self.asks.retain(|a| a.origin != AskOrigin::Close);
    }
}

#[cfg(test)]
mod tests;
