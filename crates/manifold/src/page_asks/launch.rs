//! What may start another program from a page's link: `Ask::Launch`, raised by a host that has already cancelled the
//! navigation. `refused_scheme` is the list of schemes never opened, `verdict` the spec's four steps as one pure
//! function, `App::judge_launch` the facts it is given, and `build_launch_ask` the box a link that needs the user's
//! word gets. The page menu's own "Open in <program>" is the user's choice and stops only at the refused list
//! (`launch_link`).

use super::guard::{Guard, GuardLabels};
use super::menu::{one_line, LABEL_CHARS};
use super::passkey::host_label;
use super::permission::{asker_label, block_allow_labels};
use super::*;
use crate::frame_time;
use crate::jar::GrantKind;
use crate::outside::Target;
use crate::process_manager::{Choice, LaunchUi, PermissionUi};
use manifold_view_protocol::outside_scheme;

/// Chromium's `kDeniedSchemes`, the schemes it never hands to a program
/// (`chrome/browser/external_protocol/external_protocol_handler.cc`, the same file as its `ExternalProtocolHandler`),
/// then the ones Windows opens with a system tool a link must not reach.
const REFUSED: [&str; 22] = [
    "afp",
    "applescript",
    "data",
    "disk",
    "disks",
    "file",
    "hcp",
    "ie.http",
    "javascript",
    "mk",
    "ms-help",
    "nntp",
    "res",
    "shell",
    "vbscript",
    "view-source",
    "vnd.ms.radio",
    "ms-msdt",
    "search",
    "search-ms",
    "ms-cxh",
    "ms-cxh-full",
];

/// Whether a link of this scheme is never opened in a program: the set above, any single letter (a drive path such as
/// `c:\x.exe`), and any scheme starting `local+` (Chromium's prefix for its own app protocols).
pub(crate) fn refused_scheme(scheme: &str) -> bool {
    let scheme = scheme.to_ascii_lowercase();
    scheme.len() == 1 || scheme.starts_with("local+") || REFUSED.contains(&scheme.as_str())
}

/// What becomes of a page's request to open a link in another program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// No program is set up for the scheme: a toast, `Cancel`.
    NoProgram,
    /// The scheme is never opened: a toast, `Cancel`.
    Refused,
    /// A remembered Block, or no turn left: `Cancel`, quietly (the turn's own toast, once, says why).
    Drop,
    /// Open it now, `Ok`.
    Open,
    /// The box: the user decides.
    Ask,
}

/// What the verdict reads.
pub(crate) struct Facts<'a> {
    /// The link's scheme, lowercase (`outside_scheme`).
    pub(crate) scheme: &'a str,
    /// Whether a program opens the scheme.
    pub(crate) program: bool,
    /// Whether the asking frame has the page's own origin.
    pub(crate) own_origin: bool,
    /// What the jar remembers for the page's origin and this scheme.
    pub(crate) grant: Option<bool>,
    /// The page's turn, as `App::spend_turn` gives it: `None` none left, `Some(asked_for)` otherwise.
    pub(crate) turn: Option<bool>,
}

/// The spec's four steps, in order:
/// 1. a refused scheme, or one with no program: toast, `Cancel`;
/// 2. a remembered Block, or no turn left: `Cancel`;
/// 3. the asking frame has the page's own origin, and there is a remembered Allow, or it is `mailto` or `tel` and the
///    turn was asked for (a press or key within `GESTURE_WINDOW`, on this page): `Ok`;
/// 4. otherwise the box.
pub(crate) fn verdict(f: &Facts) -> Verdict {
    if refused_scheme(f.scheme) {
        return Verdict::Refused;
    }
    if !f.program {
        return Verdict::NoProgram;
    }
    if f.grant == Some(false) || f.turn.is_none() {
        return Verdict::Drop;
    }
    let plain = matches!(f.scheme, "mailto" | "tel") && f.turn == Some(true);
    if f.own_origin && (f.grant == Some(true) || plain) {
        return Verdict::Open;
    }
    Verdict::Ask
}

/// The toast for a link that cannot be opened at all, `None` when it can: a refused scheme, or one with no `program`.
/// The scheme is cut at 32 characters; nothing else of the link is said.
pub(crate) fn unopenable_toast(scheme: &str, program: bool) -> Option<String> {
    let shown: String = scheme.chars().take(32).collect();
    if refused_scheme(scheme) {
        Some(format!("Links that start with {shown}: can't be opened"))
    } else if !program {
        Some(format!("No program is set up for {shown}: links"))
    } else {
        None
    }
}

/// What a launch box says: "<host> wants to open <program>". The program's name comes from Windows: one line, bounded.
/// An asker with no real origin (none named, or an opaque one such as a sandboxed `srcdoc` frame's) may not be the
/// page, so it is "Something on <host>", never the page's own name.
fn launch_labels(origin: &str, page: &str, program: &str) -> GuardLabels {
    let asker = if UrlParts::parse(origin).origin().is_some() {
        asker_label(origin, page)
    } else {
        match asker_host(None, page).0 {
            host if host.is_empty() => "Something on this page".to_owned(),
            host => format!("Something on {}", host_label(&host)),
        }
    };
    block_allow_labels(format!("{asker} wants to open {}", one_line(program, LABEL_CHARS)))
}

impl App {
    /// The program that opens the scheme of the link `ask` names (a launch's, or a page menu's link), `None` for any
    /// other ask, a link a page keeps, a refused scheme and a scheme nothing opens. A Windows call: made once per ask,
    /// when it arrives (`ask_arrived`), never per frame.
    pub(crate) fn ask_program(&self, ask: &Ask) -> Option<String> {
        let link = match ask {
            Ask::Launch { url, .. } => url,
            Ask::Menu { link: Some(link), .. } => link,
            _ => return None,
        };
        outside_scheme(link).filter(|scheme| !refused_scheme(scheme)).and_then(|scheme| self.outside_program(&scheme))
    }

    /// Judges tab `tab`'s launch ask for `url` from the frame at `origin` (`verdict`): the answer that ends it, `None`
    /// when it needs the box. The jar's grant is read first and the turn spent only by a request that could be acted
    /// on: not a refused scheme, one with no program, or a blocked one (those leave it for the page's next print or
    /// link). `now` is when the ask arrived.
    pub(crate) fn judge_launch(
        &mut self,
        tab: NodeId,
        url: &str,
        origin: &str,
        program: bool,
        now: std::time::Instant,
    ) -> Option<Answer> {
        let Some(scheme) = outside_scheme(url) else { return Some(Answer::Cancel) };
        let page = self.committed_url(tab);
        let usable = !refused_scheme(&scheme) && program;
        let grant = usable.then(|| self.grant_of(tab, &page, GrantKind::Launch(scheme.clone()))).flatten();
        // `verdict` stops before it reads the turn unless the request is usable and not blocked.
        let turn = if usable && grant != Some(false) { self.spend_turn(tab, now) } else { None };
        let own_origin = UrlParts::parse(origin).origin().is_some() && same_origin(origin, &page);
        match verdict(&Facts { scheme: &scheme, program, own_origin, grant, turn }) {
            Verdict::Refused | Verdict::NoProgram => {
                if let Some(toast) = unopenable_toast(&scheme, program) {
                    self.queue_toast_once(toast);
                }
                Some(Answer::Cancel)
            }
            Verdict::Drop => Some(Answer::Cancel),
            Verdict::Open => {
                self.open_outside(Target::Link(url.to_owned()));
                Some(Answer::Ok)
            }
            Verdict::Ask => None,
        }
    }

    /// Draws tab `tab`'s front launch ask in `pane` and carries out what the user chose: Allow opens the link, unless
    /// the tab has left the page that raised the ask, and both remember their answer for the scheme on the page's
    /// origin if the tick is on (a frame of another origin has none). `keys`: whether it owns the keyboard.
    pub(crate) fn build_launch_ask(&mut self, ui: &mut egui::Ui, tab: NodeId, pane: egui::Rect, keys: bool) {
        let now = frame_time::now(ui.ctx());
        let Some(front) = self.nodes.get(&tab).and_then(|n| n.as_tab()).and_then(|t| t.tab.asks.front()) else {
            return;
        };
        let (AskOrigin::Host(id), Ask::Launch { url, origin }, AskUi::Launch(held)) =
            (front.origin, &front.ask, &front.ui)
        else {
            return;
        };
        let Some(scheme) = outside_scheme(url) else { return };
        let (url, origin, page, program) = (url.clone(), origin.clone(), front.page.clone(), held.program.clone());
        // The lookup that raised the ask found a program; without one there is nothing to name.
        let Some(program) = program else {
            self.answer_page_ask(tab, Answer::Cancel);
            return;
        };
        let mut state = match &held.shown {
            Some(shown) => shown.clone(),
            None => {
                // The tick shows only where a grant can be kept and the asker is the page itself.
                let own = UrlParts::parse(&origin).origin().is_some() && same_origin(&origin, &page);
                let keeps = own && UrlParts::parse(&page).origin().is_some() && self.tab_jar(tab).is_some();
                PermissionUi {
                    guard: Guard::new(now),
                    labels: launch_labels(&origin, &page, &program),
                    remember: keeps.then_some(true),
                }
            }
        };
        let choice = self.block_allow_box(ui, tab, id, pane, keys, &mut state);
        let remembering = state.remember == Some(true);
        if let Some(front) = self.nodes.get_mut(&tab).and_then(|n| n.as_tab_mut()).and_then(|t| t.tab.asks.front_mut())
        {
            front.ui = AskUi::Launch(LaunchUi { program: Some(program), shown: Some(state) });
        }
        let Some(choice) = choice else { return };
        let allow = choice == Choice::Allow;
        if remembering && matches!(choice, Choice::Allow | Choice::Block) {
            self.remember_grant(tab, &page, &[GrantKind::Launch(scheme)], allow);
        }
        // The host cancelled the navigation and ignores the answer: the app opens the link itself, only while the tab
        // still shows the page that asked.
        if allow && same_origin(&page, &self.committed_url(tab)) {
            self.open_outside(Target::Link(url));
        }
        self.answer_page_ask(tab, if allow { Answer::Ok } else { Answer::Cancel });
    }
}

#[cfg(test)]
mod tests;
