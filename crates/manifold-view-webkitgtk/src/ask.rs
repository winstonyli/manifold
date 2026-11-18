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
    Menu(OptionMenu),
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
    }
}

/// The app's answer to ask `id`; one the table no longer holds is ignored. True when the answer kept the page where
/// it was (a `Leave` not confirmed): WebKit then reports no change, so the caller reports a load that began and ended
/// for the app to drop the address it had typed (gate `nav-stay-url`).
pub(crate) fn answer(asks: &Asks, id: u32, answer: Answer) -> bool {
    let taken = asks.borrow_mut().answer(id, answer);
    let Some((handle, answer)) = taken else { return false };
    let stayed = answer != Answer::Ok
        && matches!(&handle, WebkitAsk::Dialog(d) if d.dialog_type() == ScriptDialogType::BeforeUnloadConfirm);
    complete(handle, answer);
    stayed
}

/// Ends every open ask with its default and queues `AskWithdrawn` for each (a top-level navigation, shutdown).
pub(crate) fn withdraw_all(asks: &Asks) {
    let ended = asks.borrow_mut().withdraw_where(|_| true);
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
        table.borrow_mut().ask(WebkitAsk::Dialog(dialog.clone()), Ask::Dialog { message, kind });
        true
    });

    let table = asks.clone();
    webview.connect_show_option_menu(move |view, menu, _event, rect| {
        let n = menu.n_items();
        let mut selected = None;
        let tuples: Vec<(String, bool, bool)> = (0..n)
            .filter_map(|i| menu.item(i))
            .enumerate()
            .map(|(i, mut it)| {
                if selected.is_none() && it.is_selected() {
                    selected = Some(i as u32);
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
    fn a_rect_is_widget_pixels_times_the_scale_factor() {
        let r = surface_rect(10, 20, 30, 40, 2);
        assert_eq!((r.x, r.y, r.w, r.h), (20.0, 40.0, 60.0, 80.0));
        assert_eq!(surface_rect(10, 20, 30, 40, 0).x, 10.0, "a bogus scale is 1");
    }
}
