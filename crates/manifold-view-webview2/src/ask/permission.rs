//! Permission asks (`PermissionRequested`).

use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2PermissionRequestedEventArgs3};
use webview2_com::PermissionRequestedEventHandler;
use windows::core::Interface;

/// Keeps the engine from saving a permission answer in its profile (`SavesInProfile(false)`): in a `Persistent`
/// profile a saved answer would outlive manifold's own record of it. The decision stays `Default`, the engine's own
/// prompt-free answer, until phase 3 answers from the jar. Registered in both modes.
pub fn deny_engine_permission_saving(webview: &ICoreWebView2) {
    let handler = PermissionRequestedEventHandler::create(Box::new(|_, args| {
        if let Some(args) = args.and_then(|a| a.cast::<ICoreWebView2PermissionRequestedEventArgs3>().ok()) {
            let _ = unsafe { args.SetSavesInProfile(false) };
        }
        Ok(())
    }));
    let mut token = Default::default();
    let _ = unsafe { webview.add_PermissionRequested(&handler, &mut token) };
}
