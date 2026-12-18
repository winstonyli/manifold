//! Permission asks (`PermissionRequested`) and the refused screen share (`ScreenCaptureStarting`). Every permission
//! request is answered from the host: a kind the app has no ask for is denied unasked, any other is held under a
//! deferral until the app answers. The engine never saves an answer (`SavesInProfile(false)`): the jar's own record is
//! the only one.

use manifold_view_protocol::{Answer, Ask, PermissionKind, Refusal, ViewToHost};
use webview2_com::take_pwstr;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Deferral, ICoreWebView2PermissionRequestedEventArgs,
    ICoreWebView2PermissionRequestedEventArgs3, ICoreWebView2_27, COREWEBVIEW2_PERMISSION_KIND,
    COREWEBVIEW2_PERMISSION_KIND_CAMERA, COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PERMISSION_STATE_DENY,
};
use webview2_com::{PermissionRequestedEventHandler, ScreenCaptureStartingEventHandler};
use windows::core::{Interface, PWSTR};

use super::{Asks, Handle};

/// The permission hooks. A failed `PermissionRequested` subscription is an error (the engine would prompt itself); a
/// runtime without `ICoreWebView2_27` keeps the engine's own screen-share picker (logged once, parked).
pub(super) fn register(webview: &ICoreWebView2, asks: &Asks) -> Result<(), webview2_com::Error> {
    let table = asks.clone();
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            on_request(&table, args);
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe { webview.add_PermissionRequested(&handler, &mut token) }?;
    match webview.cast::<ICoreWebView2_27>() {
        Ok(webview27) => {
            let table = asks.clone();
            let handler = ScreenCaptureStartingEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = args {
                    let _ = unsafe { args.SetCancel(true) };
                }
                table.borrow_mut().queue(ViewToHost::Refused(Refusal::ScreenShare));
                Ok(())
            }));
            if unsafe { webview27.add_ScreenCaptureStarting(&handler, &mut token) }.is_err() {
                eprintln!("permission: the screen share refusal could not be registered; the engine's picker stays");
            }
        }
        Err(_) => eprintln!("permission: no ICoreWebView2_27; the engine's screen share picker stays"),
    }
    Ok(())
}

fn on_request(asks: &Asks, args: ICoreWebView2PermissionRequestedEventArgs) {
    if let Ok(args3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
        let _ = unsafe { args3.SetSavesInProfile(false) };
    }
    let (mut raw, mut uri) = (COREWEBVIEW2_PERMISSION_KIND::default(), PWSTR::null());
    let read = unsafe { args.PermissionKind(&mut raw).and(args.Uri(&mut uri)) };
    let origin = take_pwstr(uri);
    let kind = read.ok().and_then(|()| permission_kind(raw));
    // A kind with no ask, or a request that cannot be held, is denied here: left `Default` the engine would prompt.
    match (kind, unsafe { args.GetDeferral() }) {
        (Some(kind), Ok(deferral)) => {
            asks.borrow_mut().ask(Handle::Permission(args, deferral), Ask::Permission { origin, kinds: vec![kind] });
        }
        _ => {
            let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
        }
    }
}

/// The kind the app asks about, or `None` for one it never grants.
pub(crate) fn permission_kind(raw: COREWEBVIEW2_PERMISSION_KIND) -> Option<PermissionKind> {
    [
        (COREWEBVIEW2_PERMISSION_KIND_CAMERA, PermissionKind::Camera),
        (COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, PermissionKind::Microphone),
        (COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, PermissionKind::Geolocation),
        (COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, PermissionKind::Notifications),
        (COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, PermissionKind::ClipboardRead),
    ]
    .into_iter()
    .find_map(|(k, kind)| (k == raw).then_some(kind))
}

/// Ends the request: allowed on `Ok`, denied on anything else; the deferral is completed last, always.
pub(super) fn complete(
    args: ICoreWebView2PermissionRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    answer: Answer,
) {
    let state =
        if answer == Answer::Ok { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
    unsafe {
        let _ = args.SetState(state);
        let _ = deferral.Complete();
    }
}

#[cfg(test)]
mod tests {
    use super::permission_kind;
    use manifold_view_protocol::PermissionKind;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;

    #[test]
    fn permission_kind_maps_named_kinds() {
        for (raw, kind) in [
            (COREWEBVIEW2_PERMISSION_KIND_CAMERA, PermissionKind::Camera),
            (COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, PermissionKind::Microphone),
            (COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, PermissionKind::Geolocation),
            (COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, PermissionKind::Notifications),
            (COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, PermissionKind::ClipboardRead),
        ] {
            assert_eq!(permission_kind(raw), Some(kind), "{raw:?}");
        }
        for raw in [
            COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
            COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES,
        ] {
            assert_eq!(permission_kind(raw), None, "{raw:?}");
        }
    }
}
