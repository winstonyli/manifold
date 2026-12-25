#![allow(
    clippy::too_many_arguments,
    reason = "`wrap_client!`'s generated `new` and `ClientBuilder::build` take one argument per handler or shared handle; bundling them into a struct would only rename the list"
)]

// cef-rs fills in every callback of a wrapped handler, so one left out returns `Default::default()` (0) where
// CEF would have used its own default. Audited for cef 152 (2026-10-04): every int-returning callback left out
// of this crate's handlers is one whose 0 is CEF's default too ("false for the default behavior"); the one that
// wasn't, `can_download`, is overridden (`download_handler.rs`). Recheck when wrapping a handler or overriding less.
// The file-dialog, permission and sign-in callbacks (`ask_handlers.rs`, `nav_handler.rs`) return 1 on purpose: the
// host holds each callback as an ask, so CEF opens no dialog and prompts nothing (spec page-asks, Engine UI).

use std::cell::RefCell;
use std::rc::Rc;

use cef::{rc::Rc as CefRc, *};
use manifold_view_protocol::nav_state::{SharedJsonBody, SharedNavState, SharedRedirectContentType};
use manifold_view_protocol::queue_print_request;

use crate::ask::{passkey_posted, select_posted, Asks, SignInSender, SignIns};
use crate::ask_handlers::{DialogHandlerBuilder, PermissionHandlerBuilder, ViewDialogHandler, ViewPermissionHandler};
use crate::context_menu_handler::{ContextMenuHandlerBuilder, SharedContextMenuLink, ViewContextMenuHandler};
use crate::download_handler::{DownloadHandlerBuilder, SharedDownloadPath, ViewDownloadHandler};
use crate::find_handler::{FindHandlerBuilder, SharedFindResult, ViewFindHandler};
use crate::jsdialog_handler::{JsdialogHandlerBuilder, ViewJsdialogHandler};
use crate::life_span_handler::{LifeSpanHandlerBuilder, SharedClosed, SharedPendingOpenTab, ViewLifeSpanHandler};
use crate::nav_handler::{
    DisplayHandlerBuilder, FrameHandlerBuilder, LoadHandlerBuilder, RequestHandlerBuilder, SharedCapture, SharedCursor,
    SharedMuted, ViewDisplayHandler, ViewFrameHandler, ViewLoadHandler, ViewRequestHandler,
};
use crate::render_handler::{RenderHandlerBuilder, ViewRenderHandler};
use crate::render_process_handler::{
    AUDIO_PLAYING_RESULT, JSON_BODY_RESULT, PAGE_STATE_RESULT, PAGE_TEXT_RESULT, REDIRECT_RESULT, SELECT_RESULT,
};

/// The renderer's latest `check-audio-playing` reply -- unlike
/// `manifold_view_protocol::nav_state::SharedJsonBody`, this is always overwritten with
/// every reply (never cleared to `None` in between), since `nav_handler.rs`'s
/// polling timer sends a request continuously rather than once per
/// navigation; `main.rs`'s own drain loop is what dedupes against the
/// last-known value before ever emitting `ViewToHost::AudioPlayingChanged`.
pub type SharedAudioPlaying = Rc<RefCell<Option<bool>>>;

pub fn new_shared_audio_playing() -> SharedAudioPlaying {
    Rc::new(RefCell::new(None))
}

/// The renderer's `page-state-result` replies, oldest first: the raw script texts, which `main.rs` drains in order
/// and parses with `manifold_view_protocol::PageState::parse`. A queue, so a sleep's reply and a close's in one tick
/// both go.
pub type SharedPageState = Rc<RefCell<std::collections::VecDeque<String>>>;

pub fn new_shared_page_state() -> SharedPageState {
    Rc::new(RefCell::new(Default::default()))
}

/// The renderer's `page-text-result` reply: the raw script text, which `main.rs` cleans with `page_text_reply`.
pub type SharedPageText = Rc<RefCell<Option<String>>>;

pub fn new_shared_page_text() -> SharedPageText {
    Rc::new(RefCell::new(None))
}

wrap_client! {
    pub struct ClientBuilder {
        render_handler: RenderHandler,
        display_handler: DisplayHandler,
        load_handler: LoadHandler,
        request_handler: RequestHandler,
        life_span_handler: LifeSpanHandler,
        find_handler: FindHandler,
        download_handler: DownloadHandler,
        context_menu_handler: ContextMenuHandler,
        jsdialog_handler: JsdialogHandler,
        dialog_handler: DialogHandler,
        permission_handler: PermissionHandler,
        frame_handler: FrameHandler,
        asks: Asks,
        json_body: SharedJsonBody,
        redirect_content_type: SharedRedirectContentType,
        audio_playing: SharedAudioPlaying,
        page_state: SharedPageState,
        page_text: SharedPageText,
        printed: crate::print::Pending,
    }

    impl Client {
        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            let Some(message) = message else { return 0 };
            let name = CefString::from(&message.name()).to_string();
            if name == JSON_BODY_RESULT {
                if let Some(args) = message.argument_list() {
                    *self.json_body.borrow_mut() = Some(CefString::from(&args.string(0)).to_string());
                }
                return 1;
            }
            if name == REDIRECT_RESULT {
                if let Some(args) = message.argument_list() {
                    *self.redirect_content_type.borrow_mut() =
                        Some(CefString::from(&args.string(0)).to_string());
                }
                return 1;
            }
            if name == AUDIO_PLAYING_RESULT {
                if let Some(args) = message.argument_list() {
                    *self.audio_playing.borrow_mut() = Some(args.bool(0) != 0);
                }
                return 1;
            }
            if name == PAGE_STATE_RESULT {
                if let Some(args) = message.argument_list() {
                    self.page_state.borrow_mut().push_back(CefString::from(&args.string(0)).to_string());
                }
                return 1;
            }
            if name == PAGE_TEXT_RESULT {
                if let Some(args) = message.argument_list() {
                    *self.page_text.borrow_mut() = Some(CefString::from(&args.string(0)).to_string());
                }
                return 1;
            }
            if name == SELECT_RESULT {
                if let (Some(frame), Some(args)) = (frame, message.argument_list()) {
                    let line = CefString::from(&args.string(0)).to_string();
                    if line.starts_with("passkey") {
                        // Only the main frame's wrapper is heard; `posting_origin` reads its origin against the tab's
                        // primary top document, and the app checks the arrival origin with `same_origin`.
                        if frame.is_main() != 0 {
                            let top = browser.and_then(|b| b.main_frame());
                            let top = top.map(|f| CefString::from(&f.url()).to_string()).unwrap_or_default();
                            let stamped = CefString::from(&args.string(1)).to_string();
                            passkey_posted(&self.asks, frame, &stamped, &top, &line);
                        }
                    } else if !queue_print_request(&mut self.printed.borrow_mut(), &line, frame.is_main() == 0) {
                        select_posted(&self.asks, frame.clone(), &line);
                    }
                }
                return 1;
            }
            0
        }

        fn render_handler(&self) -> Option<cef::RenderHandler> {
            Some(self.render_handler.clone())
        }

        fn display_handler(&self) -> Option<cef::DisplayHandler> {
            Some(self.display_handler.clone())
        }

        fn load_handler(&self) -> Option<cef::LoadHandler> {
            Some(self.load_handler.clone())
        }

        fn request_handler(&self) -> Option<cef::RequestHandler> {
            Some(self.request_handler.clone())
        }

        fn life_span_handler(&self) -> Option<cef::LifeSpanHandler> {
            Some(self.life_span_handler.clone())
        }

        fn find_handler(&self) -> Option<cef::FindHandler> {
            Some(self.find_handler.clone())
        }

        fn download_handler(&self) -> Option<cef::DownloadHandler> {
            Some(self.download_handler.clone())
        }

        fn context_menu_handler(&self) -> Option<cef::ContextMenuHandler> {
            Some(self.context_menu_handler.clone())
        }

        fn jsdialog_handler(&self) -> Option<cef::JsdialogHandler> {
            Some(self.jsdialog_handler.clone())
        }

        fn dialog_handler(&self) -> Option<cef::DialogHandler> {
            Some(self.dialog_handler.clone())
        }

        fn permission_handler(&self) -> Option<cef::PermissionHandler> {
            Some(self.permission_handler.clone())
        }

        fn frame_handler(&self) -> Option<cef::FrameHandler> {
            Some(self.frame_handler.clone())
        }
    }
}

impl ClientBuilder {
    pub fn build(
        render_handler: ViewRenderHandler,
        nav_state: SharedNavState,
        muted: SharedMuted,
        cursor: SharedCursor,
        pending_open_tab: SharedPendingOpenTab,
        find_result: SharedFindResult,
        download_path: SharedDownloadPath,
        closed: SharedClosed,
        context_menu_link: SharedContextMenuLink,
        asks: Asks,
        json_body: SharedJsonBody,
        redirect_content_type: SharedRedirectContentType,
        audio_playing: SharedAudioPlaying,
        page_state: SharedPageState,
        page_text: SharedPageText,
        printed: crate::print::Pending,
        signin_sender: SignInSender,
        signins: SignIns,
        capture: SharedCapture,
    ) -> Client {
        Self::new(
            RenderHandlerBuilder::build(render_handler),
            DisplayHandlerBuilder::build(ViewDisplayHandler::new(nav_state.clone(), cursor, capture)),
            LoadHandlerBuilder::build(ViewLoadHandler::new(nav_state.clone(), muted, asks.clone())),
            RequestHandlerBuilder::build(ViewRequestHandler::new(nav_state, asks.clone(), signin_sender, signins)),
            LifeSpanHandlerBuilder::build(ViewLifeSpanHandler::new(pending_open_tab, closed)),
            FindHandlerBuilder::build(ViewFindHandler::new(find_result)),
            DownloadHandlerBuilder::build(ViewDownloadHandler::new(download_path)),
            ContextMenuHandlerBuilder::build(ViewContextMenuHandler::new(context_menu_link)),
            JsdialogHandlerBuilder::build(ViewJsdialogHandler::new(asks.clone())),
            DialogHandlerBuilder::build(ViewDialogHandler::new(asks.clone())),
            PermissionHandlerBuilder::build(ViewPermissionHandler::new(asks.clone())),
            FrameHandlerBuilder::build(ViewFrameHandler::new(asks.clone())),
            asks,
            json_body,
            redirect_content_type,
            audio_playing,
            page_state,
            page_text,
            printed,
        )
    }
}
