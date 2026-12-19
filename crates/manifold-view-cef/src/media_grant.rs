//! The engine's copy of a camera or microphone grant (spec 2026-12-04 page asks, l1 "engine copy"). The app's grant
//! reaches Chromium only through `MediaAccessCallback::cont`, which leaves Chromium's own permission model at ask.
//! When a capture starts, Chromium subscribes it to the camera or microphone permission, and the first fill of the
//! Windows system-permission cache, or any later change such as the Windows privacy switch, makes it re-read the
//! page's status and cancel the capture unless it reads granted (`MSM::PermissionChangedCallback`; devlog
//! "CEF's first getUserMedia cancel"). So an allowed request first writes allow for the tab's top origin, the key the
//! app's grant uses and the one Chromium's permission delegation reads for a frame. The copy has no authority: CEF
//! calls the host's handler for every request whatever the setting. It lasts while the process runs: a `Revoke`
//! drops it (`forget`), and each process start clears every camera and microphone setting (`clear_all`), so one
//! written before a crash or a quit never outlives the run.
//!
//! All three run on the browser process's UI thread, the host loop's.

use cef::*;
use manifold_view_protocol::PermissionKind;

use crate::ask_handlers::media_kinds;

/// The content setting of a kind that has one: only the camera and the microphone are copied.
fn setting_type(kind: PermissionKind) -> Option<ContentSettingTypes> {
    match kind {
        PermissionKind::Camera => Some(ContentSettingTypes::MEDIASTREAM_CAMERA),
        PermissionKind::Microphone => Some(ContentSettingTypes::MEDIASTREAM_MIC),
        _ => None,
    }
}

/// The profile preference holding every site's exceptions for a content setting type (Chromium's
/// `WebsiteSettingsInfo::pref_name`).
const EXCEPTION_PREFS: [&str; 2] =
    ["profile.content_settings.exceptions.media_stream_camera", "profile.content_settings.exceptions.media_stream_mic"];

/// Writes allow for `top_url`'s origin for each kind media `mask` names, before the request is continued.
pub fn allow(top_url: &str, mask: u32) {
    let Some(context) = request_context_get_global_context() else { return };
    let url: CefString = top_url.into();
    for kind in media_kinds(mask).0 {
        if let Some(t) = setting_type(kind) {
            context.set_content_setting(Some(&url), Some(&url), t, ContentSettingValues::ALLOW);
        }
    }
}

/// Drops the copy for `kinds` on `origin`. A setting that is not allow is left untouched, so a revoke of what was
/// never copied raises no permission change.
pub fn forget(origin: &str, kinds: &[PermissionKind]) {
    let Some(context) = request_context_get_global_context() else { return };
    let url: CefString = origin.into();
    for t in kinds.iter().filter_map(|&k| setting_type(k)) {
        if context.content_setting(Some(&url), Some(&url), t) == ContentSettingValues::ALLOW {
            context.set_content_setting(Some(&url), Some(&url), t, ContentSettingValues::DEFAULT);
        }
    }
}

/// Restores every site's camera and microphone settings to the default, once the process's context exists.
pub fn clear_all() {
    let Some(context) = request_context_get_global_context() else { return };
    for name in EXCEPTION_PREFS {
        let mut error = CefString::default();
        if context.set_preference(Some(&name.into()), None, Some(&mut error)) != 1 {
            eprintln!("media grant: could not clear {name}: {error}");
        }
    }
}
