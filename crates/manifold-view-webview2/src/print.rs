//! `HostToView::Print`: the page written as a PDF by WebView2's own `PrintToPdf`, at A4 or Letter with the engine's
//! default margins and scale and no header or footer. Exactly one `ViewToHost::Printed` follows, including when the
//! call itself fails; the completion handler runs on this thread, so it only queues the reply for the tick loop.

use std::cell::RefCell;
use std::rc::Rc;

use manifold_view_protocol::{Paper, ViewToHost};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Environment, ICoreWebView2Environment6, ICoreWebView2_7,
};
use webview2_com::PrintToPdfCompletedHandler;
use windows::core::{Interface, HSTRING};

/// The replies the tick loop has yet to send.
pub type Pending = Rc<RefCell<Vec<ViewToHost>>>;

/// Starts printing `webview` to `path`; the answer lands in `pending`.
pub fn start(
    environment: &ICoreWebView2Environment,
    webview: &ICoreWebView2,
    path: String,
    paper: Paper,
    pending: &Pending,
) {
    let answer = |pending: &Pending, path: &str, error: Option<String>| {
        pending.borrow_mut().push(ViewToHost::Printed { path: path.to_owned(), error });
    };
    let begun = (|| -> windows::core::Result<()> {
        let settings = unsafe { environment.cast::<ICoreWebView2Environment6>()?.CreatePrintSettings()? };
        let (width, height) = paper.size_in_inches();
        unsafe {
            settings.SetPageWidth(width)?;
            settings.SetPageHeight(height)?;
            settings.SetShouldPrintHeaderAndFooter(false)?;
        }
        let (done, file) = (pending.clone(), path.clone());
        let handler = PrintToPdfCompletedHandler::create(Box::new(move |error, printed| {
            let error = match error {
                Err(e) => Some(format!("PrintToPdf: {e}")),
                Ok(()) if !printed => Some("PrintToPdf wrote nothing".to_owned()),
                Ok(()) => None,
            };
            done.borrow_mut().push(ViewToHost::Printed { path: file.clone(), error });
            Ok(())
        }));
        unsafe { webview.cast::<ICoreWebView2_7>()?.PrintToPdf(&HSTRING::from(&path), &settings, &handler) }
    })();
    if let Err(e) = begun {
        answer(pending, &path, Some(format!("PrintToPdf: {e}")));
    }
}
