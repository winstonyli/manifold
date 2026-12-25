use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use manifold_view_protocol::wake::WakeEvent;
use manifold_view_protocol::{
    buttons as host_buttons, modifiers as host_modifiers, HostToView, InputEvent as HostInputEvent,
    KeyCode as HostKeyCode, PageCursor, ScrollDelta, ViewToHost,
};
use servo::{
    Code, EventLoopWaker, InputEvent as ServoInputEvent, JSValue, Key, KeyState, KeyboardEvent, Location, Modifiers,
    MouseButton as ServoMouseButton, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent,
    NamedKey, RenderingContext, ServoBuilder, SoftwareRenderingContext, WebViewPoint, WheelDelta, WheelEvent,
    WheelMode,
};
use url::Url;

mod ask;
mod pages;
mod views;
use views::{Load, Views};
use webrender_api::units::DevicePoint;

const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 768;
/// CSS px a wheel notch scrolls: Edge's 100 at Windows' default 3 lines a notch.
const NOTCH_PX: f64 = 100.0;

/// Ends the host loop's wait: Servo calls `wake` from any thread when it wants `spin_event_loop`.
#[derive(Clone)]
struct LoopWaker(Arc<WakeEvent>);

impl EventLoopWaker for LoopWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        self.0.set();
    }
}

fn main() {
    // Servo needs a process-level TLS crypto provider installed before
    // anything touches HTTPS (matches servo's own components/servo/examples/
    // winit_minimal.rs, which does this before constructing anything else).
    rustls::crypto::aws_lc_rs::default_provider().install_default().expect("install rustls crypto provider");

    // Env vars, not argv, as for every view-host (`manifold_view_protocol::host_env`).
    let manifold_view_protocol::HostEnv { socket_id, initial_url, settings, .. } =
        manifold_view_protocol::HostEnv::from_env();
    manifold_view_protocol::host_env::apply(&settings);

    // Two one-directional control sockets back to manifold (it already
    // created both listeners before spawning this process — see
    // manifold_view_protocol::transport::listen_local_pair). Using two sockets
    // instead of one bidirectional stream means the reader thread below
    // never needs to duplicate a stream handle to read concurrently with
    // the main thread's sends.
    let (host_to_view, mut control) =
        manifold_view_protocol::transport::connect_local_pair(&socket_id).expect("connect to manifold control sockets");

    // A dedicated IO thread owns receiving HostToView messages so the
    // main thread stays free to drive Servo's event loop (Servo is not
    // Send, so it must live entirely on this thread). Each message ends the loop's wait, as Servo's own wakes do.
    let wake = Arc::new(WakeEvent::new().expect("wake event"));
    let rx = manifold_view_protocol::transport::spawn_host_reader(host_to_view, {
        let wake = wake.clone();
        move || wake.set()
    });

    let rendering_context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT))
            .expect("create SoftwareRenderingContext"),
    );
    // Matches servo's own headless test harness
    // (components/servo/tests/common/mod.rs): make_current() right after
    // construction, nothing else. No prepare_for_rendering() call — an
    // earlier attempt added one alongside make_current() and it made things
    // worse, not better; the reference code doesn't call it at all here.
    rendering_context.make_current().expect("make rendering context current");

    let servo = ServoBuilder::default()
        .event_loop_waker(Box::new(LoopWaker(wake.clone())))
        .protocol_registry(pages::registry())
        .build();
    // Servo's own `log` output reaches the per-tab log only through its logger: errors by default, more with
    // `RUST_LOG` (e.g. `servo_constellation=warn` shows a load the constellation drops).
    servo.setup_logging();

    // Filled by the `QueryPageState` script callback, drained and sent each tick.
    let pending_page_state: Rc<RefCell<std::collections::VecDeque<manifold_view_protocol::PageState>>> =
        Rc::new(RefCell::new(Default::default()));
    // Filled by the `QueryPageText` script callback, drained and sent each tick.
    let pending_page_text: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    // The app sends only urls that parse (its `url_parts::openable`); Servo wants a `Url`, so a refusal still needs an
    // answer here.
    let start = Url::parse(&initial_url).unwrap_or_else(|err| {
        eprintln!("initial url {initial_url:?} doesn't parse ({err}); opening about:blank");
        Url::parse("about:blank").expect("about:blank parses")
    });
    let mut views = Views::new(&servo, &rendering_context, start, PhysicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT));

    let mut sink = manifold_view_protocol::FrameSink::shared(&socket_id);
    let mut width = DEFAULT_WIDTH;
    let mut height = DEFAULT_HEIGHT;
    // The last cursor sent; the page starts on the default arrow.
    let mut last_cursor = PageCursor::default();
    // The open page asks of the shown view, filled from its delegate's queue each tick.
    let mut asks = ask::Asks::default();

    loop {
        servo.spin_event_loop();
        views.promote(&mut asks);

        while let Ok(msg) = rx.try_recv() {
            // Handles to the shown view, so the arms below that change `views` can run beside them.
            let (webview, delegate) = (views.shown().webview.clone(), views.shown().delegate.clone());
            match msg {
                HostToView::Navigate { url, .. } => {
                    if let Ok(parsed) = Url::parse(&url) {
                        ask::end_all(&mut delegate.asks.borrow_mut(), &mut asks);
                        views.load(&servo, &rendering_context, Load::Url(parsed));
                    }
                }
                HostToView::GoBack | HostToView::GoForward => {
                    // A step the history has ends the page's open asks, as the page's own navigation does elsewhere;
                    // one it lacks does nothing.
                    let back = matches!(msg, HostToView::GoBack);
                    if views.can_traverse(back) {
                        ask::end_all(&mut delegate.asks.borrow_mut(), &mut asks);
                        views.traverse(&servo, &rendering_context, back);
                    }
                }
                HostToView::Reload => {
                    ask::end_all(&mut delegate.asks.borrow_mut(), &mut asks);
                    views.load(&servo, &rendering_context, Load::Reload);
                }
                HostToView::Resize { width: w, height: h, .. } => {
                    // A minimized window delivers a real 0x0 `inner_size()`
                    // on Windows — nothing to render either way, and a
                    // zero-length shared frame buffer can't be mapped at
                    // all, so skip the resize entirely rather than
                    // panicking on the next real frame this tab would need.
                    if w == 0 || h == 0 {
                        continue;
                    }
                    width = w;
                    height = h;
                    // Only the webview: it resizes the rendering context itself, and Servo's painter skips its
                    // viewport update when the context already has the new size (resizing it here left the page
                    // laid out at the old width).
                    views.resize(PhysicalSize::new(w, h));
                    // A static page paints nothing by itself after a resize, so the old frame would stay on screen
                    // stretched: force one paint at the new size (as `SetVisible` does).
                    *delegate.frame_ready.borrow_mut() = true;
                }
                HostToView::Input(event) => {
                    for servo_event in translate_input_event(event, (width as f32, height as f32)) {
                        webview.notify_input_event(servo_event);
                    }
                }
                HostToView::SetZoom { factor } => {
                    // `set_page_zoom` is a plain linear multiplier (1.0 =
                    // 100%, clamped internally to [0.1, 10.0]) — matches
                    // `factor`'s own semantics directly, no conversion
                    // needed (contrast CEF's log-scale zoom_level).
                    views.set_zoom(factor as f32);
                }
                HostToView::SetVisible(v) => {
                    // Resuming from background: force one repaint even if
                    // `notify_new_frame_ready` never fired while hidden
                    // (static page, nothing changed) — otherwise the
                    // capture-and-FrameReady-send block below stays gated
                    // shut forever and manifold never gets a fresh
                    // texture to display.
                    if v && !sink.visible() {
                        *delegate.frame_ready.borrow_mut() = true;
                    }
                    sink.set_visible(v);
                    views.set_visible(v);
                }
                HostToView::GetState => {
                    for m in delegate.nav.borrow_mut().answer_get_state() {
                        let _ = control.send(&m);
                    }
                }
                // This engine has no cookie jar to seed or read, and no PDF call (`Tag::Print` is off, so the app never
                // asks); stays silent.
                HostToView::Seed(_)
                | HostToView::Pull { .. }
                | HostToView::OpenBrowser { .. }
                | HostToView::Revoke { .. }
                | HostToView::Print { .. } => {}
                HostToView::QueryPageState { leave_guard } => {
                    let pending = pending_page_state.clone();
                    webview.evaluate_javascript(
                        manifold_view_protocol::page_state_script(leave_guard),
                        move |result| {
                            if let Ok(JSValue::String(text)) = result {
                                if let Some(state) = manifold_view_protocol::PageState::parse(&text) {
                                    pending.borrow_mut().push_back(state);
                                }
                            }
                        },
                    );
                }
                HostToView::QueryPageText => {
                    let pending = pending_page_text.clone();
                    webview.evaluate_javascript(manifold_view_protocol::PAGE_TEXT_SCRIPT, move |result| {
                        if let Ok(JSValue::String(raw)) = result {
                            if let Some(text) = manifold_view_protocol::page_text_reply(Some(&raw)) {
                                *pending.borrow_mut() = Some(text);
                            }
                        }
                    });
                }
                HostToView::Answer { id, answer } => ask::answer(&mut asks, id, answer),
                HostToView::ForegroundToApp => {}
                HostToView::RestoreScroll { x, y } => {
                    webview.evaluate_javascript(manifold_view_protocol::restore_scroll_script(x, y), |_| {});
                }
                // Servo's embedding API (`WebView`) has no
                // find-in-page method at all — silent no-op, same per-engine
                // support gap as popup interception (see
                // `manifold_view_protocol::ViewToHost::OpenTabRequested`'s doc
                // comment). `manifold`'s find bar still opens on a Servo
                // tab; it just never receives a `FindResult`.
                // Same gap for DevTools: no inspector/DevTools method
                // exists in Servo's embedding API either. Same gap again
                // for mute: no audio control at all in this embedding API.
                HostToView::FindStart { .. }
                | HostToView::FindNext
                | HostToView::FindPrevious
                | HostToView::FindStop
                | HostToView::OpenDevTools
                | HostToView::SetMuted { .. } => {}
                HostToView::SetSettings(settings) => manifold_view_protocol::host_env::apply(&settings),
                HostToView::Shutdown => {
                    // Each open ask ends with its default before the table drops.
                    ask::end_all(&mut delegate.asks.borrow_mut(), &mut asks);
                    return;
                }
            }
        }

        let views::View { webview, delegate } = views.shown();
        // The url before the asks, so a new page's dialog follows its url (`ask::drain` holds it until the url is in).
        // Servo's `NavigationRequest` carries only the url, so after the host's own first navigation
        // (`NavState::new`) `nav.label` stays at its default and every message says `user_started: None`.
        if let Some(m) = delegate.nav.borrow_mut().take_message() {
            let _ = control.send(&m);
        }
        let url_pending = delegate.load.borrow().url_pending();
        let held = ask::drain(&mut delegate.asks.borrow_mut(), &mut asks, url_pending);
        views.default_pending_asks();
        for m in asks.outbox() {
            let _ = control.send(&m);
        }

        if let Some((x, y, href)) = delegate.context_menu_link.borrow_mut().take() {
            let _ = control.send(&ViewToHost::ContextMenuLink { x, y, href });
        }

        if let Some(body) = delegate.json_body.borrow_mut().take() {
            let _ = control.send(&ViewToHost::JsonBody { body });
        }

        // Polled each tick for the shown view: a switch of the shown view, or a load, changes it without a callback
        // here.
        if let Some(m) = cursor_report(&mut last_cursor, page_cursor(webview.cursor())) {
            let _ = control.send(&m);
        }

        // A queue, so a sleep's reply and a close's in one tick both go, in order.
        while let Some(state) = pending_page_state.borrow_mut().pop_front() {
            let _ = control.send(&ViewToHost::PageState(state));
        }

        if let Some(text) = pending_page_text.borrow_mut().take() {
            let _ = control.send(&ViewToHost::PageText { text });
        }

        if let Some(content_type) = delegate.redirect_content_type.borrow_mut().take() {
            let _ = control.send(&ViewToHost::RedirectableContent { content_type });
        }

        if sink.visible() && *delegate.frame_ready.borrow() {
            *delegate.frame_ready.borrow_mut() = false;
            webview.paint();
            let rect = euclid::Box2D::from_size(euclid::Size2D::new(width as i32, height as i32));
            if let Some(image) = rendering_context.read_to_image(rect) {
                sink.offer(image.as_raw(), image.width() as usize * 4, image.width(), image.height());
            }
            rendering_context.present();
        }
        // Outside the paint gate: a failed create is retried on later turns without a new paint (at worst at the
        // wait's 1 s backstop).
        if let Some(msg) = sink.take() {
            let _ = control.send(&msg);
        }

        // Nothing in this loop is due on a clock but a held dialog: it waits for Servo or a message, and the wait's
        // backstop bounds a missed wake.
        wake.wait(held.unwrap_or_else(|| Instant::now() + Duration::from_secs(60)));
    }
}

/// The Servo events for one host input event. Every point is clamped to the viewport's edge pixels: Servo treats a
/// point outside the view as leaving it (`MouseLeftViewport`), which leaves held buttons held, so a drag that goes
/// past the edge is sent as a drag to the edge. `PointerCancel` is a move to the corner and a release of each held
/// button there (the spike's candidate for Servo, `docs/superpowers/specs/2026-11-11-page-cursor-design.md`).
/// `ReenterMove` is a leave and then the move: the leave makes Servo forget the point it last saw, so a move at the
/// same point is not dropped.
fn translate_input_event(event: HostInputEvent, viewport: (f32, f32)) -> Vec<ServoInputEvent> {
    let point = |x: f64, y: f64| {
        let clamp = |v: f64, size: f32| f64::from((v as f32).clamp(0.0, (size - 1.0).max(0.0)));
        webview_point(clamp(x, viewport.0), clamp(y, viewport.1))
    };
    match event {
        // Servo keeps its own held buttons from the down and up events, so a move's `buttons` is not needed.
        HostInputEvent::MouseMove { x, y, .. } => {
            vec![ServoInputEvent::MouseMove(MouseMoveEvent::new(point(x, y)))]
        }
        // Servo drops a move at the point it last saw (`most_recent_mousemove_point`); the leave resets that point.
        HostInputEvent::ReenterMove { x, y, modifiers } => {
            let mut out = vec![ServoInputEvent::MouseLeftViewport(MouseLeftViewportEvent::default())];
            out.extend(translate_input_event(HostInputEvent::MouseMove { x, y, buttons: 0, modifiers }, viewport));
            out
        }
        HostInputEvent::MouseDown { x, y, button, .. } => vec![ServoInputEvent::MouseButton(MouseButtonEvent::new(
            MouseButtonAction::Down,
            translate_mouse_button(button),
            point(x, y),
        ))],
        HostInputEvent::MouseUp { x, y, button, .. } => vec![ServoInputEvent::MouseButton(MouseButtonEvent::new(
            MouseButtonAction::Up,
            translate_mouse_button(button),
            point(x, y),
        ))],
        HostInputEvent::PointerCancel { buttons } => {
            if buttons == 0 {
                return Vec::new();
            }
            let corner = point(0.0, 0.0);
            let mut out = vec![ServoInputEvent::MouseMove(MouseMoveEvent::new(corner))];
            for (bit, button) in [
                (host_buttons::LEFT, manifold_view_protocol::MouseButton::Left),
                (host_buttons::RIGHT, manifold_view_protocol::MouseButton::Right),
                (host_buttons::MIDDLE, manifold_view_protocol::MouseButton::Middle),
            ] {
                if buttons & bit != 0 {
                    out.push(ServoInputEvent::MouseButton(MouseButtonEvent::new(
                        MouseButtonAction::Up,
                        translate_mouse_button(button),
                        corner,
                    )));
                }
            }
            out
        }
        HostInputEvent::Scroll { x, y, delta, .. } => {
            // Servo scrolls by the pixels it is given whatever the mode (the mode is what the page's `wheel` event
            // reports), and leaves a notch's distance to the embedder: servoshell uses 76 px, this host Edge's 100
            // (`wheel::WheelUnits`), so a notch goes as far as in the Chromium tabs. Its CSS px are the surface's.
            // Both are sent as pixels, as Edge reports a notch to the page.
            let (x_px, y_px) = match delta {
                ScrollDelta::Lines { x, y } => (x * NOTCH_PX, y * NOTCH_PX),
                ScrollDelta::Pixels { x, y } => (x, y),
            };
            vec![ServoInputEvent::Wheel(WheelEvent::new(
                WheelDelta { x: x_px, y: y_px, z: 0.0, mode: WheelMode::DeltaPixel },
                point(x, y),
            ))]
        }
        HostInputEvent::KeyDown { key, modifiers } => {
            vec![ServoInputEvent::Keyboard(KeyboardEvent::new_without_event(
                KeyState::Down,
                key_to_servo_key(key),
                key_to_servo_code(key),
                Location::Standard,
                translate_modifiers(modifiers),
                false,
                false,
            ))]
        }
        HostInputEvent::KeyUp { key, modifiers } => vec![ServoInputEvent::Keyboard(KeyboardEvent::new_without_event(
            KeyState::Up,
            key_to_servo_key(key),
            key_to_servo_code(key),
            Location::Standard,
            translate_modifiers(modifiers),
            false,
            false,
        ))],
        // Text insertion drives off `Key::Character`, which is what a page's
        // `<input>`/`<textarea>` actually reads — not `KeyDown`'s `code`
        // (see `key_to_servo_key`'s doc comment on why that's a best-effort
        // guess and not the real produced text for most keys).
        HostInputEvent::Char { codepoint } => char::from_u32(codepoint)
            .map(|ch| {
                ServoInputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                    KeyState::Down,
                    Key::Character(ch.to_string()),
                ))
            })
            .into_iter()
            .collect(),
    }
}

/// The *logical* key (what a DOM `KeyboardEvent.key` would read) for a
/// `KeyDown`/`KeyUp` — used for arrow/enter/backspace/etc. shortcut
/// handling, where the physical key's identity is what matters. Letters,
/// digits, and space (`KeyCode::produces_text`) map to
/// `Key::Named(NamedKey::Unidentified)` rather than a guessed
/// `Key::Character` — the *correct* produced text arrives separately via
/// `InputEvent::Char` (see `translate_input_event`'s `Char` arm), and
/// sending a guessed character here too double-inserts text (confirmed by
/// hand: typing showed up doubled, e.g. "Hello" as "hHeellllooo", before
/// this was `Unidentified`). Shortcuts mostly key off `code` anyway, not
/// `key`, so `Unidentified` here costs nothing real.
fn key_to_servo_key(key: HostKeyCode) -> Key {
    if key.produces_text() {
        return Key::Named(NamedKey::Unidentified);
    }
    match key {
        HostKeyCode::Enter => Key::Named(NamedKey::Enter),
        HostKeyCode::Backspace => Key::Named(NamedKey::Backspace),
        HostKeyCode::Tab => Key::Named(NamedKey::Tab),
        HostKeyCode::Escape => Key::Named(NamedKey::Escape),
        HostKeyCode::Delete => Key::Named(NamedKey::Delete),
        HostKeyCode::ArrowLeft => Key::Named(NamedKey::ArrowLeft),
        HostKeyCode::ArrowRight => Key::Named(NamedKey::ArrowRight),
        HostKeyCode::ArrowUp => Key::Named(NamedKey::ArrowUp),
        HostKeyCode::ArrowDown => Key::Named(NamedKey::ArrowDown),
        HostKeyCode::Home => Key::Named(NamedKey::Home),
        HostKeyCode::End => Key::Named(NamedKey::End),
        HostKeyCode::PageUp => Key::Named(NamedKey::PageUp),
        HostKeyCode::PageDown => Key::Named(NamedKey::PageDown),
        HostKeyCode::ShiftLeft | HostKeyCode::ShiftRight => Key::Named(NamedKey::Shift),
        HostKeyCode::ControlLeft | HostKeyCode::ControlRight => Key::Named(NamedKey::Control),
        HostKeyCode::AltLeft | HostKeyCode::AltRight => Key::Named(NamedKey::Alt),
        HostKeyCode::F1 => Key::Named(NamedKey::F1),
        HostKeyCode::F2 => Key::Named(NamedKey::F2),
        HostKeyCode::F5 => Key::Named(NamedKey::F5),
        HostKeyCode::F12 => Key::Named(NamedKey::F12),
        // Text keys returned above; a new non-text key lands here until it gets its own arm.
        _ => Key::Named(NamedKey::Unidentified),
    }
}

/// `KeyCode::dom_code` is the DOM `KeyboardEvent.code` string, which is what `Code` parses.
fn key_to_servo_code(key: HostKeyCode) -> Code {
    key.dom_code().parse().expect("every KeyCode's DOM code is a keyboard_types::Code")
}

fn translate_modifiers(bits: u8) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    if bits & host_modifiers::SHIFT != 0 {
        modifiers |= Modifiers::SHIFT;
    }
    if bits & host_modifiers::CONTROL != 0 {
        modifiers |= Modifiers::CONTROL;
    }
    if bits & host_modifiers::ALT != 0 {
        modifiers |= Modifiers::ALT;
    }
    if bits & host_modifiers::SUPER != 0 {
        // `Modifiers::SUPER` is deprecated in `keyboard_types` (legacy name
        // from an earlier draft of the UI Events spec) in favor of `META`,
        // which is what the DOM's `KeyboardEvent.metaKey` actually checks.
        modifiers |= Modifiers::META;
    }
    modifiers
}

/// The protocol's cursor kind for Servo's: the same 35 names.
fn page_cursor(c: servo::Cursor) -> PageCursor {
    use servo::Cursor as C;
    match c {
        C::None => PageCursor::None,
        C::Default => PageCursor::Default,
        C::Pointer => PageCursor::Pointer,
        C::ContextMenu => PageCursor::ContextMenu,
        C::Help => PageCursor::Help,
        C::Progress => PageCursor::Progress,
        C::Wait => PageCursor::Wait,
        C::Cell => PageCursor::Cell,
        C::Crosshair => PageCursor::Crosshair,
        C::Text => PageCursor::Text,
        C::VerticalText => PageCursor::VerticalText,
        C::Alias => PageCursor::Alias,
        C::Copy => PageCursor::Copy,
        C::Move => PageCursor::Move,
        C::NoDrop => PageCursor::NoDrop,
        C::NotAllowed => PageCursor::NotAllowed,
        C::Grab => PageCursor::Grab,
        C::Grabbing => PageCursor::Grabbing,
        C::EResize => PageCursor::EResize,
        C::NResize => PageCursor::NResize,
        C::NeResize => PageCursor::NeResize,
        C::NwResize => PageCursor::NwResize,
        C::SResize => PageCursor::SResize,
        C::SeResize => PageCursor::SeResize,
        C::SwResize => PageCursor::SwResize,
        C::WResize => PageCursor::WResize,
        C::EwResize => PageCursor::EwResize,
        C::NsResize => PageCursor::NsResize,
        C::NeswResize => PageCursor::NeswResize,
        C::NwseResize => PageCursor::NwseResize,
        C::ColResize => PageCursor::ColResize,
        C::RowResize => PageCursor::RowResize,
        C::AllScroll => PageCursor::AllScroll,
        C::ZoomIn => PageCursor::ZoomIn,
        C::ZoomOut => PageCursor::ZoomOut,
    }
}

/// The message for a polled cursor, only when it differs from the last one sent.
fn cursor_report(last: &mut PageCursor, now: PageCursor) -> Option<ViewToHost> {
    (*last != now).then(|| {
        *last = now;
        ViewToHost::Cursor { cursor: now }
    })
}

fn webview_point(x: f64, y: f64) -> WebViewPoint {
    WebViewPoint::Device(DevicePoint::new(x as f32, y as f32))
}

fn translate_mouse_button(button: manifold_view_protocol::MouseButton) -> ServoMouseButton {
    match button {
        manifold_view_protocol::MouseButton::Left => ServoMouseButton::Primary,
        manifold_view_protocol::MouseButton::Middle => ServoMouseButton::Auxiliary,
        manifold_view_protocol::MouseButton::Right => ServoMouseButton::Secondary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Servo mouse event as (kind, device x, device y): kinds are "move", "up", "down", "leave".
    fn shape(event: &ServoInputEvent) -> (String, f32, f32, Option<ServoMouseButton>) {
        let device = |p: &WebViewPoint| match p {
            WebViewPoint::Device(d) => (d.x, d.y),
            WebViewPoint::Page(_) => panic!("the host sends device points"),
        };
        match event {
            ServoInputEvent::MouseMove(e) => {
                let (x, y) = device(&e.point);
                ("move".into(), x, y, None)
            }
            ServoInputEvent::MouseButton(e) => {
                let (x, y) = device(&e.point);
                let kind = if e.action == MouseButtonAction::Up { "up" } else { "down" };
                (kind.into(), x, y, Some(e.button))
            }
            ServoInputEvent::MouseLeftViewport(_) => ("leave".into(), 0.0, 0.0, None),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_point_outside_the_viewport_is_clamped_to_its_edge_pixel() {
        let event = HostInputEvent::MouseMove { x: -5.0, y: 900.0, buttons: 0, modifiers: 0 };
        let out = translate_input_event(event, (800.0, 600.0));
        assert_eq!(out.iter().map(shape).collect::<Vec<_>>(), vec![("move".to_string(), 0.0, 599.0, None)]);
    }

    #[test]
    fn a_reentry_leaves_the_viewport_then_moves_to_the_point() {
        let event = HostInputEvent::ReenterMove { x: 10.0, y: 20.0, modifiers: 0 };
        let out: Vec<_> = translate_input_event(event, (800.0, 600.0)).iter().map(shape).collect();
        assert_eq!(out, vec![("leave".to_string(), 0.0, 0.0, None), ("move".to_string(), 10.0, 20.0, None)]);
    }

    #[test]
    fn a_cancel_releases_each_held_button_at_the_corner() {
        let cancel = |buttons| translate_input_event(HostInputEvent::PointerCancel { buttons }, (800.0, 600.0));
        let out: Vec<_> = cancel(manifold_view_protocol::buttons::RIGHT).iter().map(shape).collect();
        assert_eq!(
            out,
            vec![("move".to_string(), 0.0, 0.0, None), ("up".to_string(), 0.0, 0.0, Some(ServoMouseButton::Secondary)),]
        );
        assert!(cancel(0).is_empty());
    }

    #[test]
    fn two_equal_polled_kinds_send_one_report() {
        let mut last = PageCursor::default();
        assert!(matches!(
            cursor_report(&mut last, PageCursor::Pointer),
            Some(ViewToHost::Cursor { cursor: PageCursor::Pointer })
        ));
        assert!(cursor_report(&mut last, PageCursor::Pointer).is_none());
    }

    #[test]
    fn every_servo_cursor_maps_to_the_page_cursor_of_its_name() {
        // Both enums list the same names in the same order; the mapping is by name.
        for (servo, page) in [(servo::Cursor::None, PageCursor::None), (servo::Cursor::ZoomOut, PageCursor::ZoomOut)] {
            assert_eq!(page_cursor(servo), page);
        }
    }

    #[test]
    fn every_host_key_has_a_servo_code() {
        for &key in HostKeyCode::ALL {
            assert_eq!(key_to_servo_code(key).to_string(), key.dom_code());
        }
    }
}
