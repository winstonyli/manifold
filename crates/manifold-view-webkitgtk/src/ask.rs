//! Page script dialogs, `beforeunload` and `<select>` lists as asks (spec
//! docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). `script-dialog` and `show-option-menu` keep a ref
//! to the engine's object and return true, so WebKit shows nothing of its own; an answer calls the object. A callback
//! only fills the shared `AskTable`; the loop sends its outbox (`drain_outbox`), so a callback never sends.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use manifold_view_protocol::{Answer, Ask, AskTable, DialogKind, Rect, SelectItem, ViewToHost};
use webkit2gtk::{OptionMenu, OptionMenuExt, ScriptDialog, ScriptDialogType, WebView, WebViewExt};

/// What answers the engine for an ask.
pub(crate) enum WebkitAsk {
    Dialog(ScriptDialog),
    /// A `<select>`'s option menu (not the page menu).
    Menu(OptionMenu),
    /// A right-click's page menu: nothing of the engine's is held (its own menu is suppressed and carries no
    /// commands here), so no answer calls it.
    PageMenu,
}

/// The host's pending asks, shared with the signal handlers.
pub(crate) type Asks = Rc<RefCell<AskTable<WebkitAsk>>>;

/// The dialog a script dialog of `ty` is; `None` for a type this crate does not know (WebKit's own default stays).
/// `prompt_default` is read only for a prompt.
pub(crate) fn dialog_kind(ty: ScriptDialogType, prompt_default: impl FnOnce() -> String) -> Option<DialogKind> {
    match ty {
        ScriptDialogType::Alert => Some(DialogKind::Alert),
        ScriptDialogType::Confirm => Some(DialogKind::Confirm),
        ScriptDialogType::Prompt => Some(DialogKind::Prompt { default: prompt_default() }),
        ScriptDialogType::BeforeUnloadConfirm => Some(DialogKind::Leave),
        _ => None,
    }
}

/// A menu's items from `(label, is_group_label, is_enabled)` tuples, in order. An item's index is its `activate_item`
/// index (WebKit's list is flat, a group label being an item).
pub(crate) fn select_items(items: impl IntoIterator<Item = (String, bool, bool)>) -> Vec<SelectItem> {
    items.into_iter().map(|(label, group, enabled)| SelectItem { label, group, enabled: enabled && !group }).collect()
}

/// The element's rect in the surface's pixels: WebKit's widget-coordinate rectangle times the widget's scale factor.
pub(crate) fn surface_rect(x: i32, y: i32, w: i32, h: i32, scale: i32) -> Rect {
    let s = f64::from(scale.max(1));
    Rect { x: f64::from(x) * s, y: f64::from(y) * s, w: f64::from(w) * s, h: f64::from(h) * s }
}

/// The page menu's ask: the click's surface point and the link under it, and no commands (the app's own rows only).
pub(crate) fn link_menu_ask(at: (f64, f64), link: String) -> Ask {
    Ask::Menu { at, link: Some(link), image: None, selection: String::new(), can: Vec::new() }
}

/// Raises the page menu of a link the query found, unless the page ended since `epoch` was read. A menu already held
/// is replaced (one at a time); neither calls the engine.
pub(crate) fn link_menu_posted(asks: &Asks, epoch: u64, at: (f64, f64), link: String) {
    let mut table = asks.borrow_mut();
    if table.epoch() != epoch {
        return;
    }
    drop(table.withdraw_where(|h| matches!(h, WebkitAsk::PageMenu)));
    table.ask_at(epoch, WebkitAsk::PageMenu, link_menu_ask(at, link));
}

/// Ends the engine's ask with `answer` (an answer the ask admits, from the table). No table borrow may be held.
fn complete(handle: WebkitAsk, answer: Answer) {
    match handle {
        WebkitAsk::Dialog(dialog) => {
            match (&answer, dialog.dialog_type()) {
                (Answer::Text(text), ScriptDialogType::Prompt) => dialog.prompt_set_text(text),
                (Answer::Ok, ScriptDialogType::Confirm | ScriptDialogType::BeforeUnloadConfirm) => {
                    dialog.confirm_set_confirmed(true)
                }
                _ => {}
            }
            dialog.close();
        }
        WebkitAsk::Menu(menu) => {
            if let Answer::Pick(i) = answer {
                if i < menu.n_items() {
                    menu.activate_item(i);
                }
            }
            menu.close();
        }
        WebkitAsk::PageMenu => {}
    }
}

/// The app's answer to ask `id`; one the table no longer holds is ignored.
pub(crate) fn answer(asks: &Asks, id: u32, answer: Answer) {
    let taken = asks.borrow_mut().answer(id, answer);
    if let Some((handle, answer)) = taken {
        complete(handle, answer);
    }
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each (a top-level navigation, shutdown).
pub(crate) fn withdraw_all(asks: &Asks) {
    let ended = asks.borrow_mut().withdraw_all();
    for (handle, answer) in ended {
        complete(handle, answer);
    }
}

/// The messages the table queued, for the loop to send.
pub(crate) fn drain_outbox(asks: &Asks) -> Vec<ViewToHost> {
    asks.borrow_mut().outbox()
}

/// Installs the ask signals on `webview`. `load-changed` is the main frame's alone, so a child frame's own navigation
/// ends nothing (spec Lifecycle; gate `frame-nav`).
pub(crate) fn connect(webview: &WebView, asks: &Asks) {
    let table = asks.clone();
    webview.connect_script_dialog(move |_, dialog| {
        let default = || dialog.prompt_get_default_text().map(|t| t.to_string()).unwrap_or_default();
        let Some(kind) = dialog_kind(dialog.dialog_type(), default) else { return false };
        let message = dialog.message().map(|m| m.to_string()).unwrap_or_default();
        // No origin: the `script-dialog` signal gives the dialog no frame (`ScriptDialog` has type, message and prompt
        // text only), so a frame's dialog is titled with the tab's host.
        table.borrow_mut().ask(WebkitAsk::Dialog(dialog.clone()), Ask::Dialog { message, kind, origin: None });
        true
    });

    let table = asks.clone();
    webview.connect_show_option_menu(move |view, menu, _event, rect| {
        let n = menu.n_items();
        let mut selected = None;
        let tuples: Vec<(String, bool, bool)> = (0..n)
            .map(|i| {
                // An item WebKit cannot give stays a disabled blank, so the indices match `activate_item`'s.
                let Some(mut it) = menu.item(i) else { return (String::new(), false, false) };
                if selected.is_none() && it.is_selected() {
                    selected = Some(i);
                }
                (it.label().map(|l| l.to_string()).unwrap_or_default(), it.is_group_label(), it.is_enabled())
            })
            .collect();
        let rect = surface_rect(rect.x(), rect.y(), rect.width(), rect.height(), view.scale_factor());
        let ask = Ask::Select { rect, items: select_items(tuples), selected };
        table.borrow_mut().ask(WebkitAsk::Menu(menu.clone()), ask);
        // WebKit closing the menu itself (the element went away) takes the ask back. The table has already let go of
        // one we closed, so that path finds nothing.
        let (table, closed) = (table.clone(), menu.clone());
        menu.connect_close(move |_| {
            let _ = table.borrow_mut().withdraw_where(|h| matches!(h, WebkitAsk::Menu(m) if *m == closed));
        });
        true
    });

    let table = asks.clone();
    webview.connect_load_changed(move |_, event| {
        if event == webkit2gtk::LoadEvent::Started {
            withdraw_all(&table);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_menu_items_map_to_select_items() {
        let items = select_items([
            ("Fruit".to_string(), true, true),
            ("Apple".to_string(), false, true),
            ("Pear".to_string(), false, false),
        ]);
        let got: Vec<(&str, bool, bool)> = items.iter().map(|i| (i.label.as_str(), i.group, i.enabled)).collect();
        assert_eq!(got, [("Fruit", true, false), ("Apple", false, true), ("Pear", false, false)]);
    }

    #[test]
    fn dialog_types_map_to_kinds() {
        let kind = |t| dialog_kind(t, || "d".to_string());
        assert_eq!(kind(ScriptDialogType::Alert), Some(DialogKind::Alert));
        assert_eq!(kind(ScriptDialogType::Confirm), Some(DialogKind::Confirm));
        assert_eq!(kind(ScriptDialogType::Prompt), Some(DialogKind::Prompt { default: "d".into() }));
        assert_eq!(kind(ScriptDialogType::BeforeUnloadConfirm), Some(DialogKind::Leave));
        assert_eq!(kind(ScriptDialogType::__Unknown(99)), None, "left to WebKit's default");
    }

    #[test]
    fn a_link_menu_replaces_the_one_held_and_not_one_from_an_ended_page() {
        let asks: Asks = Rc::default();
        let epoch = asks.borrow().epoch();
        link_menu_posted(&asks, epoch, (1.0, 2.0), "https://a.test/1".into());
        link_menu_posted(&asks, epoch, (3.0, 4.0), "https://a.test/2".into());
        let out = drain_outbox(&asks);
        let kinds: Vec<_> = out
            .iter()
            .map(|m| match m {
                ViewToHost::Ask { ask: Ask::Menu { at, link, can, .. }, .. } => format!("menu {at:?} {link:?} {can:?}"),
                ViewToHost::AskWithdrawn { .. } => "withdrawn".to_owned(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(kinds.len(), 3, "{kinds:?}");
        assert_eq!(kinds[1], "withdrawn", "the first is withdrawn when the second comes");
        assert_eq!(kinds[2], "menu (3.0, 4.0) Some(\"https://a.test/2\") []");

        withdraw_all(&asks);
        drain_outbox(&asks);
        link_menu_posted(&asks, epoch, (5.0, 6.0), "https://a.test/3".into());
        assert!(drain_outbox(&asks).is_empty(), "a query that outlived its page raises nothing");
    }

    #[test]
    fn a_rect_is_widget_pixels_times_the_scale_factor() {
        let r = surface_rect(10, 20, 30, 40, 2);
        assert_eq!((r.x, r.y, r.w, r.h), (20.0, 40.0, 60.0, 80.0));
        assert_eq!(surface_rect(10, 20, 30, 40, 0).x, 10.0, "a bogus scale is 1");
    }
}
