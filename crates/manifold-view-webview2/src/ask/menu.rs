//! The page's right-click menu (spec docs/superpowers/specs/2026-12-24-menu-print-design.md, section 1) as an
//! `Ask::Menu`. `ContextMenuRequested` fires with the engine's own items; the handler marks the event handled first
//! (the engine's own menu never shows), takes a deferral and holds it with the event's args in the table until the app
//! answers. The app draws the menu; `Answer::Do(command)` sets that item's command id as the selected one, and the
//! deferral is completed. A held deferral may be kept at least a minute with the page running (probe
//! `2026-12-25-v015-probe`, row 1).
//!
//! `can` is the enabled command items whose non-localized `Name` maps to a `PageCommand` (`command_of`). Not mapped:
//! `saveImageAs` and `saveLinkAs`, which open a real Save As window (probe row 2), so `SaveImage` and `SaveLink` are
//! never in `can` here. The image's url is `SourceUri` (`HasSourceUri` reads 0 for an image).
//!
//! `Location` is in the display scale's DIPs, where the ask's `at` is in surface pixels (probe row 4), so it is
//! multiplied by the controller's `RasterizationScale` (`surface_point`). The page zoom is not in it: measured at
//! `SetZoomFactor` 1.5 and 0.8, and at scale 1.25 with zoom 1.5, a right-click at the surface point (400, 300)
//! gave `at` (400, 300) each time (gate `asks` `menu-at`, which also reads the page's `devicePixelRatio` to show the
//! zoom took hold; runs `2026-12-25-t8f1-red` and after), so `Location` times the scale is the clicked point whatever
//! the zoom. A scale that cannot be read makes the event unreadable: no ask, finished with nothing chosen.
//!
//! `SetHandled(true)` failing would leave the engine's own menu to show beside the app's. A handler cannot end the host
//! as startup's `or_exit` does (a crash after startup is respawned, and the next right-click would crash it again),
//! so it does for the whole session what startup does for the setting: turns the default menus off again, logs it
//! (no page text) and holds nothing. That event's own menu may still show; no later one does, and the app's own menu
//! stops for the session too, since the engine raises no `ContextMenuRequested` with the default menus off.
//!
//! The held event is finished exactly once on every path: the app's answer, a withdrawal (a navigation, a crash, the
//! host closing: `withdraw_all_then`), a second menu replacing it (`on_request`), and a table dropped with it
//! (`Hold`'s `Drop`). Anything but an `Answer::Do` of a held item finishes with nothing chosen.

use manifold_view_protocol::{Answer, Ask, Hold, PageCommand};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2ContextMenuItemCollection, ICoreWebView2ContextMenuRequestedEventArgs,
    ICoreWebView2Controller3, ICoreWebView2Deferral, ICoreWebView2_11, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND,
    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND, COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND,
    COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_IMAGE,
};
use webview2_com::{take_pwstr, ContextMenuRequestedEventHandler};
use windows::core::{Interface, BOOL, PWSTR};
use windows::Win32::Foundation::POINT;

use super::{Asks, Handle};

/// The engine item names (`ICoreWebView2ContextMenuItem::Name`) that are a `PageCommand`.
fn command_of(name: &str) -> Option<PageCommand> {
    Some(match name {
        "undo" => PageCommand::Undo,
        "redo" => PageCommand::Redo,
        "cut" => PageCommand::Cut,
        "copy" => PageCommand::Copy,
        "paste" => PageCommand::Paste,
        "selectAll" => PageCommand::SelectAll,
        "copyImage" => PageCommand::CopyImage,
        _ => None?,
    })
}

/// `Location`, which is in display DIPs with no page zoom in it, as the surface point `Ask::Menu::at` is: times the
/// controller's `RasterizationScale`.
fn surface_point(location: POINT, scale: f64) -> (f64, f64) {
    (f64::from(location.x) * scale, f64::from(location.y) * scale)
}

/// A menu event under its deferral, with the command id of each item the app may pick.
pub struct Held {
    hold: Hold<Box<dyn FnMut(Option<i32>)>>,
    items: Vec<(PageCommand, i32)>,
}

impl Held {
    /// Holds `args` under `deferral`: finishing sets the chosen command id and completes the deferral, always.
    fn new(args: ICoreWebView2ContextMenuRequestedEventArgs, deferral: ICoreWebView2Deferral) -> Held {
        Held::with(Vec::new(), move |chosen| unsafe {
            if let Some(id) = chosen {
                let _ = args.SetSelectedCommandId(id);
            }
            let _ = deferral.Complete();
        })
    }

    fn with(items: Vec<(PageCommand, i32)>, finish: impl FnMut(Option<i32>) + 'static) -> Held {
        Held { hold: Hold::new(Box::new(finish)), items }
    }

    /// Finishes the event with the item `answer` picks: only an `Answer::Do` of a command among the held items picks
    /// one.
    pub(super) fn complete(self, answer: &Answer) {
        let chosen = match answer {
            Answer::Do(command) => self.items.iter().find(|(c, _)| c == command).map(|&(_, id)| id),
            _ => None,
        };
        self.hold.complete(chosen);
    }
}

fn string(read: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut text = PWSTR::null();
    if read(&mut text).is_ok() {
        take_pwstr(text)
    } else {
        String::new()
    }
}

/// The enabled command items that are a `PageCommand`, each command once, with the item's command id.
fn command_items(items: &ICoreWebView2ContextMenuItemCollection) -> Vec<(PageCommand, i32)> {
    let mut count = 0u32;
    if unsafe { items.Count(&mut count) }.is_err() {
        return Vec::new();
    }
    let mut found: Vec<(PageCommand, i32)> = Vec::new();
    for index in 0..count {
        let Ok(item) = (unsafe { items.GetValueAtIndex(index) }) else { continue };
        let name = string(|p| unsafe { item.Name(p) });
        let (mut kind, mut enabled, mut id) = (COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND::default(), BOOL(0), 0i32);
        let read = unsafe { item.Kind(&mut kind).and(item.IsEnabled(&mut enabled)).and(item.CommandId(&mut id)) };
        let Some(command) = command_of(&name).filter(|_| read.is_ok() && enabled.as_bool()) else { continue };
        if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND && !found.iter().any(|(c, _)| *c == command) {
            found.push((command, id));
        }
    }
    found
}

/// The ask for the event, and the items it can run. `None` if the event cannot be read.
fn read(
    args: &ICoreWebView2ContextMenuRequestedEventArgs,
    controller: &ICoreWebView2Controller3,
) -> Option<(Ask, Vec<(PageCommand, i32)>)> {
    let target = unsafe { args.ContextMenuTarget() }.ok()?;
    let items = command_items(&unsafe { args.MenuItems() }.ok()?);
    let (mut location, mut kind, mut scale) = (POINT::default(), COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND::default(), 0.0);
    unsafe { args.Location(&mut location) }.ok()?;
    unsafe { target.Kind(&mut kind) }.ok()?;
    unsafe { controller.RasterizationScale(&mut scale) }.ok().filter(|_| scale > 0.0)?;
    let some = |text: String| Some(text).filter(|t| !t.is_empty());
    let link = some(string(|p| unsafe { target.LinkUri(p) }));
    let image = some(string(|p| unsafe { target.SourceUri(p) }))
        .filter(|_| kind == COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_IMAGE);
    let selection = string(|p| unsafe { target.SelectionText(p) });
    let can = items.iter().map(|&(command, _)| command).collect();
    Some((Ask::Menu { at: surface_point(location, scale), link, image, selection, can }, items))
}

/// The engine's menu request: held for the app. A menu already held is replaced (one menu at a time), and a request
/// that cannot be read finishes at once with nothing chosen.
fn on_request(
    asks: &Asks,
    controller: &ICoreWebView2Controller3,
    webview: Option<ICoreWebView2>,
    args: ICoreWebView2ContextMenuRequestedEventArgs,
) {
    // First, before anything that can fail: the engine's own menu never shows. If it cannot be marked handled, hold
    // nothing and keep the engine's menus off from now on (the module doc says why not `or_exit`).
    if let Err(e) = unsafe { args.SetHandled(true) } {
        eprintln!("page menu: SetHandled failed ({e}); the engine's own menus are turned off");
        let off = webview.map(|w| unsafe { w.Settings().and_then(|s| s.SetAreDefaultContextMenusEnabled(false)) });
        if !matches!(off, Some(Ok(()))) {
            eprintln!("page menu: and they could not be turned off");
        }
        return;
    }
    let Ok(deferral) = (unsafe { args.GetDeferral() }) else { return };
    // Held before it is read: every path out of here finishes it.
    let mut held = Held::new(args.clone(), deferral);
    let Some((ask, items)) = read(&args, controller) else { return };
    held.items = items;
    let replaced = {
        let mut table = asks.borrow_mut();
        let replaced = table.withdraw_where(|h| matches!(h, Handle::Menu(_)));
        table.ask(Handle::Menu(held), ask);
        replaced
    };
    // After the borrow: finishing an event can call back into the host.
    drop(replaced);
}

/// Registers the handler, then turns the engine's default menus on: each is handled in `on_request`, so none shows.
/// A runtime without `ICoreWebView2_11` is an error (its own menu could not be kept off).
pub(super) fn register(
    webview: &ICoreWebView2,
    controller: &ICoreWebView2Controller3,
    asks: &Asks,
) -> Result<(), webview2_com::Error> {
    let webview11 = webview.cast::<ICoreWebView2_11>()?;
    let (table, controller) = (asks.clone(), controller.clone());
    let handler = ContextMenuRequestedEventHandler::create(Box::new(move |sender, args| {
        if let Some(args) = args {
            on_request(&table, &controller, sender, args);
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe { webview11.add_ContextMenuRequested(&handler, &mut token) }?;
    unsafe { webview.Settings().and_then(|settings| settings.SetAreDefaultContextMenusEnabled(true)) }
        .map_err(webview2_com::Error::WindowsError)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn item_names_map_to_commands() {
        for (name, command) in [
            ("undo", PageCommand::Undo),
            ("redo", PageCommand::Redo),
            ("cut", PageCommand::Cut),
            ("copy", PageCommand::Copy),
            ("paste", PageCommand::Paste),
            ("selectAll", PageCommand::SelectAll),
            ("copyImage", PageCommand::CopyImage),
        ] {
            assert_eq!(command_of(name), Some(command), "{name}");
        }
        // Save As opens a window of the engine's (probe row 2); the rest are the app's own rows or none.
        for name in
            ["saveImageAs", "saveLinkAs", "copyImageLocation", "copyLinkLocation", "pasteAndMatchStyle", "", "Copy"]
        {
            assert_eq!(command_of(name), None, "{name}");
        }
    }

    #[test]
    fn a_location_is_scaled_to_surface_pixels() {
        // Probe row 4: a right click at the surface point (100, 120) at 1.25 reported Location (80, 96).
        assert_eq!(surface_point(POINT { x: 80, y: 96 }, 1.25), (100.0, 120.0));
        assert_eq!(surface_point(POINT { x: 80, y: 96 }, 1.0), (80.0, 96.0));
    }

    fn held(items: &[(PageCommand, i32)]) -> (Held, Rc<RefCell<Vec<Option<i32>>>>) {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        (Held::with(items.to_vec(), move |chosen| log.borrow_mut().push(chosen)), calls)
    }

    #[test]
    fn a_held_menu_is_finished_once_with_the_item_picked() {
        let items = [(PageCommand::Paste, 11), (PageCommand::SelectAll, 12)];
        let (menu, calls) = held(&items);
        menu.complete(&Answer::Do(PageCommand::SelectAll));
        assert_eq!(*calls.borrow(), [Some(12)]);

        for answer in [Answer::Cancel, Answer::Ok, Answer::Do(PageCommand::Copy), Answer::Pick(1)] {
            let (menu, calls) = held(&items);
            menu.complete(&answer);
            assert_eq!(*calls.borrow(), [None], "{answer:?}: nothing chosen");
        }

        let (menu, calls) = held(&items);
        drop(menu);
        assert_eq!(*calls.borrow(), [None], "dropped unanswered");
    }
}
