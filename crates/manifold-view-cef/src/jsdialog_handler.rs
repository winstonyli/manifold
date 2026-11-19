use cef::{rc::Rc as CefRc, *};

use crate::ask::{dialog_posted, leave_posted, withdraw_dialogs, Asks};

/// Takes the page's script dialogs from CEF (which would otherwise show nothing in windowless mode and answer them
/// itself) and keeps each as an ask (`ask.rs`).
#[derive(Clone)]
pub struct ViewJsdialogHandler {
    asks: Asks,
}

impl ViewJsdialogHandler {
    pub fn new(asks: Asks) -> Self {
        Self { asks }
    }
}

wrap_jsdialog_handler! {
    pub struct JsdialogHandlerBuilder {
        handler: ViewJsdialogHandler,
    }

    impl JsdialogHandler {
        /// 1 once the dialog is held (the callback is answered later); 0 for a type this host does not know, where
        /// CEF keeps its own default.
        fn on_jsdialog(
            &self,
            _browser: Option<&mut Browser>,
            origin_url: Option<&CefString>,
            dialog_type: JsdialogType,
            message_text: Option<&CefString>,
            default_prompt_text: Option<&CefString>,
            callback: Option<&mut JsdialogCallback>,
            _suppress_message: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            let text = |s: Option<&CefString>| s.map(|s| s.to_string()).unwrap_or_default();
            let held = dialog_posted(
                &self.handler.asks,
                callback.clone(),
                dialog_type,
                text(message_text),
                text(default_prompt_text),
                text(origin_url),
            );
            held as _
        }

        /// A page's `beforeunload` guard: a `Leave` ask. CEF's text is its own fixed one, so the ask carries none.
        fn on_before_unload_dialog(
            &self,
            _browser: Option<&mut Browser>,
            _message_text: Option<&CefString>,
            _is_reload: ::std::os::raw::c_int,
            callback: Option<&mut JsdialogCallback>,
        ) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            leave_posted(&self.handler.asks, callback.clone());
            1
        }

        /// CEF cancels its pending dialogs (a navigation, a crash): the dialog asks end.
        fn on_reset_dialog_state(&self, _browser: Option<&mut Browser>) {
            withdraw_dialogs(&self.handler.asks);
        }
    }
}

impl JsdialogHandlerBuilder {
    pub fn build(handler: ViewJsdialogHandler) -> JsdialogHandler {
        Self::new(handler)
    }
}
