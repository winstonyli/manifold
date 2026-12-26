//! The page's right-click menu (spec docs/superpowers/specs/2026-12-24-menu-print-design.md, section 1) as an
//! `Ask::Menu`. `run_context_menu` returns 1 (CEF shows nothing) and keeps the `RunContextMenuCallback` in the shared
//! `AskTable` under a `Hold`, together with the `Frame` the click was in, the `BrowserHost` and the two URLs the
//! engine reported. CEF's own menu model holds no link, image or save rows, so `can` comes from the params: the edit
//! flags, the link and the image under the click.
//!
//! An answer first cancels the callback (the engine's menu is never shown, and nothing in it runs), then runs the
//! command itself: an edit command through the `Frame`'s own method, Save Link and Save Image through
//! `BrowserHost::start_download` (so the download handler's rules apply, `download_handler.rs`), Copy Image through
//! `download_image` and the clipboard. The URLs are the ones held, never the app's answer, and only an `http` or
//! `https` one is saved or copied, since a page names any URL as a link or an image. The clipboard is written only
//! from a user's pick of Copy Image.
//!
//! The held callback is finished exactly once on every path: the app's answer, a withdrawal (a navigation, a crash,
//! the browser closing: `ask.rs`' `end_taken`), a second menu replacing it (`raise`) and a table dropped with it
//! (`Hold`'s `Drop`). Each cancels the callback; only an `Answer::Do` of a held command does anything more.
//!
//! `at` is CEF's `xcoord` and `ycoord`, the click in view (CSS) pixels, times the display scale: surface pixels
//! (`scale::to_surface`). Page zoom is not in them (gate `asks` `menu-at`).

use std::os::raw::c_int;

use cef::{rc::Rc as CefRc, *};
use manifold_view_protocol::{Answer, Ask, Hold, PageCommand};

use crate::ask::{end_taken, Asks, CefAsk};
use crate::render_handler::SharedSize;
use crate::scale::to_surface;

/// `cef_context_menu_edit_state_flags_t`, the bits of `ContextMenuParams::edit_state_flags`.
const CAN_UNDO: c_int = 1;
const CAN_REDO: c_int = 2;
const CAN_CUT: c_int = 4;
const CAN_COPY: c_int = 8;
const CAN_PASTE: c_int = 16;
const CAN_SELECT_ALL: c_int = 64;

/// The most pixels of an image Copy Image puts on the clipboard (about 200 MB of RGBA).
const MAX_PIXELS: usize = 50_000_000;

/// A URL a menu may save or copy: a page names any URL as a link or an image, and `file:`, `data:` or `javascript:`
/// ones are not downloads.
fn fetchable(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// The commands the engine can run for a click: the edit flags' commands, then the image's and the link's.
fn commands(edit: c_int, link: Option<&str>, image: Option<&str>, has_image: bool) -> Vec<PageCommand> {
    let edits = [
        (CAN_UNDO, PageCommand::Undo),
        (CAN_REDO, PageCommand::Redo),
        (CAN_CUT, PageCommand::Cut),
        (CAN_COPY, PageCommand::Copy),
        (CAN_PASTE, PageCommand::Paste),
        (CAN_SELECT_ALL, PageCommand::SelectAll),
    ];
    let mut can: Vec<PageCommand> = edits.into_iter().filter(|(bit, _)| edit & bit != 0).map(|(_, c)| c).collect();
    if image.is_some_and(fetchable) {
        if has_image {
            can.push(PageCommand::CopyImage);
        }
        can.push(PageCommand::SaveImage);
    }
    if link.is_some_and(fetchable) {
        can.push(PageCommand::SaveLink);
    }
    can
}

/// What an answer makes the host do.
#[derive(Debug, PartialEq)]
enum Action {
    /// An edit command, run by the frame.
    Edit(PageCommand),
    /// Save this URL as a download.
    Save(String),
    /// Put this image on the clipboard.
    CopyImage(String),
}

/// The action for `command`: only one the engine said it can run, and a save or copy only on the URL it reported.
fn action(command: PageCommand, can: &[PageCommand], link: Option<&str>, image: Option<&str>) -> Option<Action> {
    if !can.contains(&command) {
        return None;
    }
    match command {
        PageCommand::SaveLink => link.map(|u| Action::Save(u.to_owned())),
        PageCommand::SaveImage => image.map(|u| Action::Save(u.to_owned())),
        PageCommand::CopyImage => image.map(|u| Action::CopyImage(u.to_owned())),
        edit => Some(Action::Edit(edit)),
    }
}

/// A menu callback under its hold, with what an answer runs against.
pub struct Held {
    hold: Hold<Box<dyn FnMut(Option<i32>)>>,
    frame: Option<Frame>,
    host: Option<BrowserHost>,
    link: Option<String>,
    image: Option<String>,
    can: Vec<PageCommand>,
}

impl Held {
    /// Finishes the callback (cancelled: the engine shows and runs nothing), then runs what `answer` picks, if it is a
    /// `Do` of a command the engine can run.
    pub fn complete(self, answer: &Answer) {
        let Held { hold, frame, host, link, image, can } = self;
        hold.complete(None);
        let Answer::Do(command) = answer else { return };
        match action(*command, &can, link.as_deref(), image.as_deref()) {
            Some(Action::Edit(command)) => {
                if let Some(frame) = frame.filter(|f| f.is_valid() != 0) {
                    edit(&frame, command);
                }
            }
            Some(Action::Save(url)) => {
                if let Some(host) = host {
                    host.start_download(Some(&url.as_str().into()));
                }
            }
            Some(Action::CopyImage(url)) => {
                if let Some(host) = host {
                    host.download_image(Some(&url.as_str().into()), 0, 0, 0, Some(&mut CopyToClipboard::build()));
                }
            }
            None => {}
        }
    }
}

/// Runs an edit command on the frame the click was in.
fn edit(frame: &Frame, command: PageCommand) {
    match command {
        PageCommand::Undo => frame.undo(),
        PageCommand::Redo => frame.redo(),
        PageCommand::Cut => frame.cut(),
        PageCommand::Copy => frame.copy(),
        PageCommand::Paste => frame.paste(),
        PageCommand::SelectAll => frame.select_all(),
        PageCommand::CopyImage | PageCommand::SaveImage | PageCommand::SaveLink => {}
    }
}

wrap_download_image_callback! {
    struct CopyToClipboard;

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _image_url: Option<&CefString>,
            http_status_code: c_int,
            image: Option<&mut Image>,
        ) {
            let copied = (200..300).contains(&http_status_code) && image.is_some_and(|i| copy_image(i));
            if !copied {
                eprintln!("page menu: the image could not be copied (status {http_status_code})");
            }
        }
    }
}

impl CopyToClipboard {
    fn build() -> DownloadImageCallback {
        Self::new()
    }
}

/// The bytes of a `w` x `h` RGBA image, `None` when it has no pixels or more than `MAX_PIXELS`.
fn pixel_bytes(w: usize, h: usize) -> Option<usize> {
    w.checked_mul(h).filter(|n| *n > 0 && *n <= MAX_PIXELS).map(|n| n * 4)
}

/// Puts the downloaded image on the clipboard as straight RGBA; false when it cannot be read or is too large.
fn copy_image(image: &Image) -> bool {
    // The size first: `as_bitmap` allocates the whole bitmap before it can be told it is too big.
    if pixel_bytes(image.width(), image.height()).is_none() {
        return false;
    }
    let (mut width, mut height) = (0, 0);
    let bitmap =
        image.as_bitmap(1.0, ColorType::RGBA_8888, AlphaType::POSTMULTIPLIED, Some(&mut width), Some(&mut height));
    let (Some(bitmap), Ok(w), Ok(h)) = (bitmap, usize::try_from(width), usize::try_from(height)) else { return false };
    let Some(len) = pixel_bytes(w, h) else { return false };
    let mut bytes = vec![0u8; bitmap.size()];
    if bitmap.data(Some(&mut bytes), 0) < len {
        return false;
    }
    bytes.truncate(len);
    let data = arboard::ImageData { width: w, height: h, bytes: bytes.into() };
    arboard::Clipboard::new().and_then(|mut c| c.set_image(data)).is_ok()
}

/// The page menu's callback holder: raises the asks and reads the display scale.
#[derive(Clone)]
pub struct ViewContextMenuHandler {
    asks: Asks,
    size: SharedSize,
}

impl ViewContextMenuHandler {
    pub fn new(asks: Asks, size: SharedSize) -> Self {
        Self { asks, size }
    }

    /// Holds the click's menu: a menu already held is replaced (one at a time), ended after the table's borrow.
    fn raise(&self, held: Held, ask: Ask) {
        let replaced = self.asks.borrow_mut().withdraw_where(|h| matches!(h, CefAsk::Menu(_)));
        end_taken(replaced);
        self.asks.borrow_mut().ask(CefAsk::Menu(held), ask);
    }
}

/// The text of a CEF string the engine returned (`""` for none).
fn text(s: &CefStringUserfree) -> String {
    CefString::from(s).to_string()
}

wrap_context_menu_handler! {
    pub struct ContextMenuHandlerBuilder {
        handler: ViewContextMenuHandler,
    }

    impl ContextMenuHandler {
        // The menu is the app's: 1 means CEF shows none, and the callback is held until the app answers. A call that
        // cannot be read finishes at once (the `Held` drops, cancelling the callback).
        fn run_context_menu(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            _model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> ::std::os::raw::c_int {
            let Some(callback) = callback.map(|c| c.clone()) else { return 1 };
            let finish: Box<dyn FnMut(Option<i32>)> = Box::new(move |_| callback.cancel());
            let mut held = Held {
                hold: Hold::new(finish),
                frame: frame.map(|f| f.clone()),
                host: browser.and_then(|b| b.host()),
                link: None,
                image: None,
                can: Vec::new(),
            };
            let Some(params) = params else { return 1 };
            let nonempty = |s: String| Some(s).filter(|s| !s.is_empty());
            let link = nonempty(text(&params.link_url()));
            let media: sys::cef_context_menu_media_type_t = params.media_type().into();
            let image = nonempty(text(&params.source_url()))
                .filter(|_| media == sys::cef_context_menu_media_type_t::CM_MEDIATYPE_IMAGE);
            let edit: sys::cef_context_menu_edit_state_flags_t = params.edit_state_flags().into();
            let can = commands(edit.0, link.as_deref(), image.as_deref(), params.has_image_contents() != 0);
            let scale = self.handler.size.get().1;
            let at = (to_surface(f64::from(params.xcoord()), scale), to_surface(f64::from(params.ycoord()), scale));
            let selection = text(&params.selection_text());
            let ask = Ask::Menu { at, link: link.clone(), image: image.clone(), selection, can: can.clone() };
            (held.link, held.image, held.can) = (link, image, can);
            self.handler.raise(held, ask);
            1
        }
    }
}

impl ContextMenuHandlerBuilder {
    pub fn build(handler: ViewContextMenuHandler) -> ContextMenuHandler {
        Self::new(handler)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_read_only_within_the_pixel_cap() {
        assert_eq!(pixel_bytes(4, 4), Some(64));
        assert_eq!(pixel_bytes(MAX_PIXELS, 1), Some(MAX_PIXELS * 4));
        for (w, h) in [(0, 5), (5, 0), (MAX_PIXELS + 1, 1), (10_000, 10_000), (usize::MAX, 2)] {
            assert_eq!(pixel_bytes(w, h), None, "{w}x{h}");
        }
    }

    #[test]
    fn edit_flags_map_to_commands() {
        assert_eq!(commands(CAN_COPY | CAN_PASTE, None, None, false), [PageCommand::Copy, PageCommand::Paste]);
        assert_eq!(commands(0, None, None, false), []);
        assert_eq!(
            commands(CAN_UNDO | CAN_REDO | CAN_CUT | CAN_COPY | CAN_PASTE | CAN_SELECT_ALL | 32, None, None, false),
            [
                PageCommand::Undo,
                PageCommand::Redo,
                PageCommand::Cut,
                PageCommand::Copy,
                PageCommand::Paste,
                PageCommand::SelectAll
            ],
            "delete (32) is not a command"
        );
    }

    #[test]
    fn a_link_can_be_saved_and_an_image_saved_or_copied() {
        assert_eq!(commands(0, Some("https://a.test/l"), None, false), [PageCommand::SaveLink]);
        assert_eq!(
            commands(0, None, Some("http://a.test/i.png"), true),
            [PageCommand::CopyImage, PageCommand::SaveImage]
        );
        assert_eq!(
            commands(0, None, Some("http://a.test/i.png"), false),
            [PageCommand::SaveImage],
            "no pixels to copy"
        );
        assert_eq!(
            commands(0, Some("https://a.test/l"), Some("https://a.test/i"), true),
            [PageCommand::CopyImage, PageCommand::SaveImage, PageCommand::SaveLink]
        );
        // A page names any URL: only a fetchable one is saved or copied.
        for url in ["file:///C:/secret", "data:text/plain,x", "javascript:alert(1)", "mailto:a@b.test", "nonsense"] {
            assert_eq!(commands(0, Some(url), Some(url), true), [], "{url}");
        }
    }

    /// A `Held` over no frame and no host whose finish counts its calls.
    fn held(can: &[PageCommand]) -> (Held, std::rc::Rc<std::cell::Cell<u32>>) {
        let finished = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = finished.clone();
        let finish: Box<dyn FnMut(Option<i32>)> = Box::new(move |_| count.set(count.get() + 1));
        let held =
            Held { hold: Hold::new(finish), frame: None, host: None, link: None, image: None, can: can.to_vec() };
        (held, finished)
    }

    #[test]
    fn a_held_menu_is_finished_once_on_every_path() {
        let can = [PageCommand::Paste];
        for answer in [Answer::Cancel, Answer::Do(PageCommand::Paste), Answer::Do(PageCommand::Cut), Answer::Ok] {
            let (menu, finished) = held(&can);
            menu.complete(&answer);
            assert_eq!(finished.get(), 1, "{answer:?}");
        }
        let (menu, finished) = held(&can);
        drop(menu);
        assert_eq!(finished.get(), 1, "a drop");
    }

    #[test]
    fn the_point_is_scaled_to_surface_pixels() {
        assert_eq!((to_surface(100.0, 1.25), to_surface(40.0, 1.25)), (125.0, 50.0));
    }

    #[test]
    fn an_answer_runs_only_a_held_command_on_a_held_url() {
        let can = [PageCommand::Paste, PageCommand::SaveLink, PageCommand::CopyImage];
        let (link, image) = (Some("https://a.test/l"), Some("https://a.test/i"));
        assert_eq!(action(PageCommand::Paste, &can, link, image), Some(Action::Edit(PageCommand::Paste)));
        assert_eq!(action(PageCommand::SaveLink, &can, link, image), Some(Action::Save("https://a.test/l".into())));
        assert_eq!(
            action(PageCommand::CopyImage, &can, link, image),
            Some(Action::CopyImage("https://a.test/i".into()))
        );
        // Not in `can`, or no URL held for it: nothing runs.
        assert_eq!(action(PageCommand::Cut, &can, link, image), None);
        assert_eq!(action(PageCommand::SaveImage, &can, link, image), None);
        assert_eq!(action(PageCommand::SaveLink, &can, None, image), None);
    }
}
