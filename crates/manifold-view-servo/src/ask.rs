//! Page script dialogs, `beforeunload` and `<select>` lists as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). Servo hands each over as an owned value
//! (`SimpleDialog`, `AllowOrDenyRequest`, `SelectElement`) that answers the engine when it is consumed. A view's
//! delegate callbacks only push `Event`s on its queue (`Delegate::asks`); the loop drains the shown view's into the
//! shared `AskTable` each tick (`drain`), so a callback never sends. A view not shown (a pending one, before
//! `promote`) gets each ask's default at once and shows none (spec Risks P6).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use manifold_view_protocol::{Answer, Ask, AskTable, DialogKind, Rect, SelectItem};
use servo::{
    AllowOrDenyRequest, ContextMenu, EmbedderControlId, SelectElement, SelectElementOption,
    SelectElementOptionOrOptgroup, SimpleDialog,
};

/// What answers the engine for an ask. A control's id is kept for `hide_embedder_control`.
pub(crate) enum ServoAsk {
    Dialog(EmbedderControlId, SimpleDialog),
    Unload(AllowOrDenyRequest),
    /// The element, and the option id of each of the ask's items (`None` for a group label).
    Select(EmbedderControlId, SelectElement, Vec<Option<usize>>),
    /// A right-click's menu: any answer dismisses it, since Servo's own items are never run (the ask's `can` is
    /// empty).
    Menu(EmbedderControlId, ContextMenu),
}

/// The host's pending asks.
pub(crate) type Asks = AskTable<ServoAsk>;

/// What a delegate callback leaves for the loop, in arrival order.
pub(crate) enum Event {
    /// An ask, and when it came.
    New(Box<ServoAsk>, Ask, Instant),
    /// Servo took the control back (`hide_embedder_control`).
    Hide(EmbedderControlId),
    /// The top level started a new document (`LoadStatus::Started`): its open asks end.
    Navigating,
}

pub(crate) type Queue = VecDeque<Event>;

/// The ask a dialog is. No origin: `SimpleDialog` carries the message alone, so a frame's dialog is titled with the
/// tab's host.
pub(crate) fn dialog_ask(dialog: &SimpleDialog) -> Ask {
    let message = dialog.message().to_owned();
    let kind = match dialog {
        SimpleDialog::Alert(_) => DialogKind::Alert,
        SimpleDialog::Confirm(_) => DialogKind::Confirm,
        SimpleDialog::Prompt(prompt) => DialogKind::Prompt { default: prompt.current_value().to_owned() },
    };
    Ask::Dialog { message, kind, origin: None }
}

/// `beforeunload` is a `Leave` with an empty message.
pub(crate) fn unload_ask() -> Ask {
    Ask::Dialog { message: String::new(), kind: DialogKind::Leave, origin: None }
}

/// A select's option tree as one flat list in page order (a group label is an item with `group: true`), and the
/// option id of each item, parallel to it (`None` for a group). Servo's `select` takes the option's id, which is the
/// count of options before it (spec Risks P4), so a pick is an item index mapped through the second list.
pub(crate) fn flatten(options: &[SelectElementOptionOrOptgroup]) -> (Vec<SelectItem>, Vec<Option<usize>>) {
    let option = |o: &SelectElementOption| {
        (SelectItem { label: o.label.clone(), group: false, enabled: !o.is_disabled }, Some(o.id))
    };
    let mut out = Vec::new();
    for entry in options {
        match entry {
            SelectElementOptionOrOptgroup::Option(o) => out.push(option(o)),
            SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                out.push((SelectItem { label: label.clone(), group: true, enabled: false }, None));
                out.extend(options.iter().map(option));
            }
        }
    }
    out.into_iter().unzip()
}

/// The ask and handle for a select (a multiple select reports only its first selected option). The rect is the
/// element's `position()` as is: device pixels are the surface's.
pub(crate) fn select_ask(select: SelectElement) -> (ServoAsk, Ask) {
    let (items, ids) = flatten(select.options());
    let selected = select.selected_options().first().and_then(|id| ids.iter().position(|i| *i == Some(*id)));
    let p = select.position();
    let rect = Rect { x: f64::from(p.min.x), y: f64::from(p.min.y), w: f64::from(p.width()), h: f64::from(p.height()) };
    let ask = Ask::Select { rect, items, selected: selected.map(|i| i as u32) };
    (ServoAsk::Select(select.id(), select, ids), ask)
}

/// The page menu's ask, only for a click on a link: at the element's corner (`ContextMenu::position`, the surface's
/// device pixels), the link, and no commands: every row but the app's own needs an engine command Servo's menu does
/// not give (no selection text either: Servo reports only a flag). Anywhere else, `None`: no menu.
pub(crate) fn menu_ask(at: (f64, f64), link: Option<String>) -> Option<Ask> {
    link.map(|link| Ask::Menu { at, link: Some(link), image: None, selection: String::new(), can: Vec::new() })
}

/// The ask and handle for a right-click's menu; a menu with no link is dismissed (dropped) and raises nothing.
pub(crate) fn menu_handle(menu: ContextMenu) -> Option<(ServoAsk, Ask)> {
    let p = menu.position();
    let link = menu.element_info().link_url.as_ref().map(ToString::to_string);
    let ask = menu_ask((f64::from(p.min.x), f64::from(p.min.y)), link)?;
    Some((ServoAsk::Menu(menu.id(), menu), ask))
}

/// Ends the engine's ask with `answer` (an answer the ask admits, from the table).
fn complete(handle: ServoAsk, answer: Answer) {
    match (handle, answer) {
        (ServoAsk::Dialog(_, dialog), Answer::Ok) => dialog.confirm(),
        (ServoAsk::Dialog(_, SimpleDialog::Prompt(mut prompt)), Answer::Text(text)) => {
            prompt.set_current_value(&text);
            prompt.confirm();
        }
        (ServoAsk::Dialog(_, dialog), _) => dialog.dismiss(),
        (ServoAsk::Unload(request), Answer::Ok) => request.allow(),
        (ServoAsk::Unload(request), _) => request.deny(),
        (ServoAsk::Select(_, mut select, ids), Answer::Pick(i)) => {
            if let Some(id) = ids.get(i as usize).copied().flatten() {
                select.select(vec![id]);
            }
            select.submit();
        }
        // Unchanged: dropping submits the element's current selection.
        (ServoAsk::Select(_, select, _), _) => select.submit(),
        (ServoAsk::Menu(_, menu), _) => menu.dismiss(),
    }
}

/// The app's answer to ask `id`; one the table no longer holds is ignored.
pub(crate) fn answer(asks: &mut Asks, id: u32, answer: Answer) {
    if let Some((handle, answer)) = asks.answer(id, answer) {
        complete(handle, answer);
    }
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each.
pub(crate) fn withdraw_all(asks: &mut Asks) {
    for (handle, answer) in asks.withdraw_all() {
        complete(handle, answer);
    }
}

/// How long a dialog waits for a pending url (`drain`). Servo reports a new page's url on the constellation's channel
/// and its dialog on the page's script thread's, in no set order (the script thread sends `ActivateDocument` before
/// parsing, so an inline `alert` can come first), and a load that never commits (a download, a 204) reports none.
pub(crate) const URL_WAIT: Duration = Duration::from_secs(1);

/// Until when a dialog that came `at` waits, at `now`: while `url_pending`, up to `URL_WAIT` after it came.
pub(crate) fn held_until(url_pending: bool, at: Instant, now: Instant) -> Option<Instant> {
    let until = at + URL_WAIT;
    (url_pending && now < until).then_some(until)
}

/// Moves a shown view's queued events into the table, in order. While `url_pending` (`LoadState::url_pending`) a
/// dialog, and everything after it, waits (`held_until`): the app titles a dialog with the tab's url when it arrives
/// and the loop sends the url first, so a new page's inline dialog does not name the page it left. Returns when the
/// held dialog stops waiting, `None` when nothing is held. A dialog let go by the cap, the url still pending, is
/// logged.
pub(crate) fn drain(queue: &mut Queue, asks: &mut Asks, url_pending: bool) -> Option<Instant> {
    while let Some(event) = queue.pop_front() {
        match event {
            Event::New(handle, ask, at) => {
                if matches!(*handle, ServoAsk::Dialog(..)) {
                    if let Some(until) = held_until(url_pending, at, Instant::now()) {
                        queue.push_front(Event::New(handle, ask, at));
                        return Some(until);
                    }
                    if url_pending {
                        eprintln!("[asks] a dialog waited {URL_WAIT:?} for its page's url and goes without it");
                    }
                }
                // One menu at a time: a new right-click replaces the one held.
                if matches!(*handle, ServoAsk::Menu(..)) {
                    for (held, answer) in asks.withdraw_where(|h| matches!(h, ServoAsk::Menu(..))) {
                        complete(held, answer);
                    }
                }
                asks.ask(*handle, ask);
            }
            Event::Navigating => withdraw_all(asks),
            Event::Hide(id) => {
                for (handle, answer) in
                    asks.withdraw_where(|h| matches!(h, ServoAsk::Dialog(c, _) | ServoAsk::Select(c, ..) | ServoAsk::Menu(c, _) if *c == id))
                {
                    complete(handle, answer);
                }
            }
        }
    }
    None
}

/// Takes the shown view's queued events into the table, holding none, then ends every open ask with its default.
pub(crate) fn end_all(queue: &mut Queue, asks: &mut Asks) {
    drain(queue, asks, false);
    withdraw_all(asks);
}

/// A view that is not shown: each queued ask gets its default and is never shown (spec Risks P6).
pub(crate) fn default_all(queue: &mut Queue) {
    while let Some(event) = queue.pop_front() {
        if let Event::New(handle, ask, _) = event {
            complete(*handle, ask.default_answer());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_is_the_point_and_the_link_with_no_commands() {
        assert_eq!(
            menu_ask((12.0, 34.0), Some("https://a.test/l".into())),
            Some(Ask::Menu {
                at: (12.0, 34.0),
                link: Some("https://a.test/l".into()),
                image: None,
                selection: String::new(),
                can: Vec::new()
            })
        );
    }

    #[test]
    fn a_click_off_a_link_raises_no_menu() {
        assert_eq!(menu_ask((12.0, 34.0), None), None);
    }
}
