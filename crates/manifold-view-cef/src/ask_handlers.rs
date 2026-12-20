//! File chooser and permission asks (spec docs/superpowers/specs/2026-11-15-page-asks-design.md, "Hosts"). Each
//! callback returns 1: the host owns the answer, so CEF opens no dialog and prompts nothing itself. The callbacks are
//! held in the shared `AskTable` (`ask.rs`) until the app answers or the page goes. Sign-in asks are the request
//! handler's (`nav_handler.rs`): they arrive on CEF's IO thread.

use cef::{rc::Rc as CefRc, *};
use manifold_view_protocol::{Ask, PermissionKind, Refusal, ViewToHost};

use crate::ask::{Asks, CefAsk};

/// `MediaAccessPermissionTypes`: microphone and camera capture, and the two desktop (screen share) bits.
const AUDIO_CAPTURE: u32 = 0x1;
const VIDEO_CAPTURE: u32 = 0x2;
const DESKTOP_AUDIO: u32 = 0x4;
const DESKTOP_VIDEO: u32 = 0x8;

/// The kinds a media request names, camera first, and whether it asks for a screen (desktop) share.
pub(crate) fn media_kinds(mask: u32) -> (Vec<PermissionKind>, bool) {
    let kinds = [(VIDEO_CAPTURE, PermissionKind::Camera), (AUDIO_CAPTURE, PermissionKind::Microphone)];
    let named = kinds.into_iter().filter(|(bit, _)| mask & bit != 0).map(|(_, kind)| kind).collect();
    (named, mask & (DESKTOP_AUDIO | DESKTOP_VIDEO) != 0)
}

/// The kinds a permission prompt names, in the order of `table`; `None` when it names nothing or sets a bit outside
/// the named set (the prompt is then denied unasked).
pub(crate) fn prompt_kinds(mask: u32) -> Option<Vec<PermissionKind>> {
    let table = [
        (PermissionRequestTypes::GEOLOCATION, PermissionKind::Geolocation),
        (PermissionRequestTypes::NOTIFICATIONS, PermissionKind::Notifications),
        (PermissionRequestTypes::CLIPBOARD, PermissionKind::ClipboardRead),
    ];
    let bit = |t: PermissionRequestTypes| t.get_raw() as u32;
    let known = table.iter().fold(0, |all, (t, _)| all | bit(*t));
    if mask == 0 || mask & !known != 0 {
        return None;
    }
    Some(table.into_iter().filter(|(t, _)| mask & bit(*t) != 0).map(|(_, kind)| kind).collect())
}

/// The strings of a CEF list, read in place (the list is CEF's own and stays valid for the callback).
fn list_items(list: Option<&mut CefStringList>) -> Vec<String> {
    let Some(list) = list else { return Vec::new() };
    let p: *mut cef::sys::_cef_string_list_t = list.into();
    let mut out = Vec::new();
    // SAFETY: `p` is the live list CEF handed this callback; each value is copied out and its copy cleared.
    unsafe {
        for i in 0..cef::sys::cef_string_list_size(p) {
            let mut s: cef::sys::cef_string_t = std::mem::zeroed();
            if cef::sys::cef_string_list_value(p, i, &mut s) != 0 {
                if !s.str_.is_null() {
                    out.push(String::from_utf16_lossy(std::slice::from_raw_parts(s.str_, s.length)));
                }
                cef::sys::cef_string_utf16_clear(&mut s);
            }
        }
    }
    out
}

fn text(s: Option<&CefString>) -> String {
    s.map(|s| s.to_string()).unwrap_or_default()
}

/// Takes the page's file chooser. An open (one or many) is held as a `File` ask; a folder chooser or a save dialog has
/// no ask, so it is cancelled and the app told (`Refused(Picker)`).
fn file_dialog(
    asks: &Asks,
    mode: FileDialogMode,
    accept_filters: Option<&mut CefStringList>,
    callback: FileDialogCallback,
) {
    if mode == FileDialogMode::OPEN || mode == FileDialogMode::OPEN_MULTIPLE {
        let accept = list_items(accept_filters).into_iter().map(|t| t.to_lowercase()).collect();
        let ask = Ask::File { accept, multiple: mode == FileDialogMode::OPEN_MULTIPLE, folder: false };
        asks.borrow_mut().ask(CefAsk::File(callback), ask);
    } else {
        callback.cancel();
        asks.borrow_mut().queue(ViewToHost::Refused(Refusal::Picker));
    }
}

/// Takes a media request. A screen share is cancelled and refused; a request naming neither camera nor microphone is
/// cancelled unasked; any other is held with its mask, which a yes grants whole.
fn media_request(
    asks: &Asks,
    origin: String,
    top: String,
    host: Option<BrowserHost>,
    mask: u32,
    callback: MediaAccessCallback,
) {
    let (kinds, screen) = media_kinds(mask);
    if screen {
        callback.cancel();
        asks.borrow_mut().queue(ViewToHost::Refused(Refusal::ScreenShare));
    } else if kinds.is_empty() {
        callback.cancel();
    } else {
        asks.borrow_mut().ask(CefAsk::Media { callback, mask, top, host }, Ask::Permission { origin, kinds });
    }
}

/// Takes a permission prompt: a kind outside the named set is denied unasked, any other is held.
fn permission_prompt(asks: &Asks, origin: String, mask: u32, callback: PermissionPromptCallback) {
    if let Some(kinds) = prompt_kinds(mask) {
        asks.borrow_mut().ask(CefAsk::Prompt(callback), Ask::Permission { origin, kinds });
    } else {
        callback.cont(PermissionRequestResult::DENY);
    }
}

/// Takes the page's file choosers from CEF (which would otherwise open its own dialog) and keeps each as an ask.
#[derive(Clone)]
pub struct ViewDialogHandler {
    asks: Asks,
}

impl ViewDialogHandler {
    pub fn new(asks: Asks) -> Self {
        Self { asks }
    }
}

wrap_dialog_handler! {
    pub struct DialogHandlerBuilder {
        handler: ViewDialogHandler,
    }

    impl DialogHandler {
        /// Always 1: the chooser is the host's, never CEF's.
        fn on_file_dialog(
            &self,
            _browser: Option<&mut Browser>,
            mode: FileDialogMode,
            _title: Option<&CefString>,
            _default_file_path: Option<&CefString>,
            accept_filters: Option<&mut CefStringList>,
            _accept_extensions: Option<&mut CefStringList>,
            _accept_descriptions: Option<&mut CefStringList>,
            callback: Option<&mut FileDialogCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(callback) = callback {
                file_dialog(&self.handler.asks, mode, accept_filters, callback.clone());
            }
            1
        }
    }
}

impl DialogHandlerBuilder {
    pub fn build(handler: ViewDialogHandler) -> DialogHandler {
        Self::new(handler)
    }
}

/// Takes the page's media and permission requests from CEF and keeps each as an ask.
#[derive(Clone)]
pub struct ViewPermissionHandler {
    asks: Asks,
}

impl ViewPermissionHandler {
    pub fn new(asks: Asks) -> Self {
        Self { asks }
    }
}

wrap_permission_handler! {
    pub struct PermissionHandlerBuilder {
        handler: ViewPermissionHandler,
    }

    impl PermissionHandler {
        /// Always 1: camera, microphone and screen requests are answered by the host.
        fn on_request_media_access_permission(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(callback) = callback {
                let origin = text(requesting_origin);
                // The tab's top page, whose origin keys the app's grant and the engine copy (`media_grant`).
                let top = browser
                    .as_ref()
                    .and_then(|b| b.main_frame())
                    .map(|f| CefString::from(&f.url()).to_string())
                    .unwrap_or_else(|| origin.clone());
                let host = browser.and_then(|b| b.host());
                media_request(&self.handler.asks, origin, top, host, requested_permissions, callback.clone());
            }
            1
        }

        /// Always 1: geolocation, notification and clipboard prompts are answered by the host.
        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(callback) = callback {
                permission_prompt(&self.handler.asks, text(requesting_origin), requested_permissions, callback.clone());
            }
            1
        }
    }
}

impl PermissionHandlerBuilder {
    pub fn build(handler: ViewPermissionHandler) -> PermissionHandler {
        Self::new(handler)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cef::PermissionRequestTypes as T;

    fn raw(t: T) -> u32 {
        t.get_raw() as u32
    }

    #[test]
    fn media_kinds_split_screen() {
        assert_eq!(media_kinds(0x3), (vec![PermissionKind::Camera, PermissionKind::Microphone], false));
        assert_eq!(media_kinds(0x1), (vec![PermissionKind::Microphone], false));
        assert_eq!(media_kinds(0x2), (vec![PermissionKind::Camera], false));
        assert_eq!(media_kinds(0x8), (vec![], true));
        assert_eq!(media_kinds(0x4), (vec![], true));
        assert_eq!(media_kinds(0xb), (vec![PermissionKind::Camera, PermissionKind::Microphone], true));
        assert_eq!(media_kinds(0), (vec![], false));
    }

    #[test]
    fn prompt_kinds_named_only() {
        assert_eq!(prompt_kinds(raw(T::GEOLOCATION)), Some(vec![PermissionKind::Geolocation]));
        assert_eq!(prompt_kinds(raw(T::NOTIFICATIONS)), Some(vec![PermissionKind::Notifications]));
        assert_eq!(prompt_kinds(raw(T::CLIPBOARD)), Some(vec![PermissionKind::ClipboardRead]));
        assert_eq!(
            prompt_kinds(raw(T::GEOLOCATION) | raw(T::NOTIFICATIONS)),
            Some(vec![PermissionKind::Geolocation, PermissionKind::Notifications])
        );
        assert_eq!(prompt_kinds(raw(T::MIDI_SYSEX)), None);
        assert_eq!(prompt_kinds(raw(T::GEOLOCATION) | raw(T::MIDI_SYSEX)), None);
        assert_eq!(prompt_kinds(0), None);
    }
}
