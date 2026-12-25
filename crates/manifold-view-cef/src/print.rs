//! `HostToView::Print`: the page written as a PDF by CEF's `print_to_pdf`, at A4 or Letter with the engine's default
//! margins and scale and no header or footer. Exactly one `ViewToHost::Printed` follows, including when the call
//! itself fails. A navigation right after the call cancels the print: CEF then answers `ok = 0` with no file (probed
//! 2026-12-25), which is an ordinary failed print. The callback runs on the main thread, so it only queues the reply
//! for the loop turn.

use std::cell::RefCell;
use std::rc::Rc;

use cef::*;
use manifold_view_protocol::{Paper, ViewToHost};

/// The replies the loop turn has yet to send.
pub(crate) type Pending = Rc<RefCell<Vec<ViewToHost>>>;

/// Page size in inches (`HostToView::Print`'s `paper`).
fn size_in_inches(paper: Paper) -> (f64, f64) {
    match paper {
        Paper::A4 => (8.27, 11.69),
        Paper::Letter => (8.5, 11.0),
    }
}

wrap_pdf_print_callback! {
    struct Done {
        path: String,
        pending: Pending,
    }

    impl PdfPrintCallback {
        fn on_pdf_print_finished(&self, _path: Option<&CefString>, ok: ::std::os::raw::c_int) {
            let error = (ok == 0).then(|| "print_to_pdf did not write the page".to_owned());
            self.pending.borrow_mut().push(ViewToHost::Printed { path: self.path.clone(), error });
        }
    }
}

/// Starts printing `browser` to `path`; the answer lands in `pending`. With no browser (never made, or creation
/// failed) or no host the answer is an error, so every `Print` gets its one `Printed`.
pub(crate) fn start(browser: Option<&cef::Browser>, path: String, paper: Paper, pending: &Pending) {
    let (width, height) = size_in_inches(paper);
    let settings = PdfPrintSettings {
        paper_width: width,
        paper_height: height,
        display_header_footer: 0,
        ..PdfPrintSettings::default()
    };
    let Some(host) = browser.and_then(|b| b.host()) else {
        let error = Some("there is no browser to print".to_owned());
        pending.borrow_mut().push(ViewToHost::Printed { path, error });
        return;
    };
    let mut callback = Done::new(path.clone(), pending.clone());
    host.print_to_pdf(Some(&path.as_str().into()), Some(&settings), Some(&mut callback));
}
