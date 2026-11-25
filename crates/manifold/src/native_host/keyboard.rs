//! Who holds the keyboard and the foreground hand-over that follows it (spec §3). Each frame `place_native` evaluates
//! `keyboard_owner`, asks `handover` where the foreground must move, and `apply_handover` moves it: a request to the
//! host in front (`ForegroundToApp`) or a level in the next `Desired` (`NativeHost::host_foreground`) for the
//! window-call thread.

use super::{Lift, NativeHost, Owner};
use crate::App;
use manifold_view_protocol::HostToView;
use std::time::{Duration, Instant};

/// How long a foreground edge the app did not ask for keeps the owner at the app, waiting for its chord's `AppKey` to
/// replay (`NativeHost::hold`).
pub(crate) const CHORD_HOLD: Duration = Duration::from_millis(250);

/// The desired keyboard owner: the lifted host unless the app wants keys (`App::app_wants_keyboard`) or a hold keeps
/// the app in front of a chord's frame.
pub(crate) fn keyboard_owner(lift: Option<&Lift>, app_wants_keyboard: bool, held: bool) -> Owner {
    match lift {
        Some(lift) if !app_wants_keyboard && !held => Owner::Host(lift.hwnd),
        _ => Owner::App,
    }
}

/// The window the foreground must move to for `owner`, `None` when it is already there or must not move now: another
/// application is in front, a mouse button or Windows key is held, or a size/move or menu loop runs. `foreground` is
/// the app (`app`), one of its hosts, or 0 before any is known.
pub(crate) fn handover(
    owner: Owner,
    foreground: u64,
    app: u64,
    app_active: bool,
    input_held: bool,
    in_modal_loop: bool,
) -> Option<Owner> {
    if !app_active || input_held || in_modal_loop {
        return None;
    }
    let host_in_front = foreground != 0 && foreground != app;
    match owner {
        Owner::Host(h) if foreground == app => Some(Owner::Host(h)),
        Owner::Host(h) if foreground == h => None,
        Owner::App | Owner::Host(_) if host_in_front => Some(Owner::App),
        _ => None,
    }
}

/// Whether a foreground edge from a host to the app starts a hold: it was not asked for, no chord was replayed in the
/// last `CHORD_HOLD` (its frame has run), and no button is down (a page click activates the app natively).
pub(crate) fn edge_holds(requested_app: bool, replayed_recently: bool, button_down: bool) -> bool {
    !requested_app && !replayed_recently && !button_down
}

/// The modifiers a page input carries: the keys' real state while a host holds the keyboard (the app sees no key
/// events then), else winit's.
pub(crate) fn modifiers_for(owner: &Owner, async_bits: u8, winit_bits: u8) -> u8 {
    match owner {
        Owner::Host(_) => async_bits,
        Owner::App => winit_bits,
    }
}

impl NativeHost {
    /// Whether a hold started by an unrequested edge still keeps the owner at the app at `now`.
    pub(crate) fn holding(&self, now: Instant) -> bool {
        self.hold.is_some_and(|t| now.saturating_duration_since(t) < CHORD_HOLD)
    }
}

impl App {
    /// Whether the app's own widgets want this frame's keys (`m1`): a text field, a modal, or a focus request whose
    /// field has not drawn yet. Not egui's `wants_keyboard_input`, which any focused button satisfies.
    pub(crate) fn app_wants_keyboard(&self) -> bool {
        crate::shortcuts::text_field_has_keys(&self.egui_ctx) || self.modal_open() || self.pending_focus.is_some()
    }

    /// A mouse button is down: egui's pointer, or the physical state, since the foreground hook's edge for a click
    /// arrives before winit delivers it.
    pub(crate) fn button_down(&self) -> bool {
        self.egui_ctx.input(|i| i.pointer.any_down()) || os::buttons_down()
    }

    /// The owner for this frame's `place_native` before the hand-over: the foreground must not move while input is
    /// held, since the shell applies Win+arrow to the foreground window when the arrow goes down.
    pub(crate) fn wanted_handover(&self, owner: Owner) -> Option<Owner> {
        let native = &self.page_input.native;
        let held = self.button_down() || os::windows_key_down();
        handover(owner, native.last_foreground, native.app_hwnd?, native.app_active, held, os::in_modal_loop())
    }

    /// Moves the foreground toward `to`. To the app: ask the host in front once (`requested_app`), post no level. To a
    /// host: let go of what the page saw held, post the level.
    pub(crate) fn apply_handover(&mut self, to: Owner) {
        match to {
            Owner::App => {
                self.page_input.native.host_foreground = None;
                if !self.page_input.native.requested_app {
                    let in_front = self.page_input.native.last_foreground;
                    if let Some(tab) = self.tab_of_hwnd(in_front).and_then(|id| self.nodes.get_mut(&id)?.as_tab_mut()) {
                        tab.tab.send(&HostToView::ForegroundToApp);
                        self.page_input.native.requested_app = true;
                    }
                }
            }
            Owner::Host(h) => {
                self.release_page_keys();
                self.page_input.key_modifiers = 0;
                self.page_input.native.host_foreground = Some(h);
            }
        }
    }

    /// The foreground went from a host to the app (`note_foreground`): the app's own request is answered; otherwise a
    /// chord may have sent it, so the owner stays at the app until the chord's key replays.
    pub(crate) fn host_to_app_edge(&mut self) {
        let button = self.button_down();
        let native = &mut self.page_input.native;
        let replayed = native.last_replayed.is_some_and(|t| t.elapsed() < CHORD_HOLD);
        if edge_holds(native.requested_app, replayed, button) {
            native.hold = Some(Instant::now());
        }
        native.requested_app = false;
    }

    /// The modifiers a page input carries now (`modifiers_for`).
    pub(crate) fn page_modifiers(&self) -> u8 {
        let native = &self.page_input.native;
        let async_bits = if matches!(native.owner, Owner::Host(_)) { os::async_modifiers() } else { 0 };
        modifiers_for(&native.owner, async_bits, self.page_input.key_modifiers)
    }
}

/// The Win32 reads. Off Windows, and under `cfg(test)` so a test never depends on the real mouse and keyboard, they
/// read nothing held.
#[cfg(all(windows, not(test)))]
mod os {
    use manifold_view_protocol::modifiers;
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO, GUI_INMENUMODE, GUI_INMOVESIZE},
    };

    fn down(vk: u16) -> bool {
        // SAFETY: a plain Win32 call on a virtual-key code.
        unsafe { GetAsyncKeyState(vk as i32) < 0 }
    }

    pub(super) fn buttons_down() -> bool {
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().any(down)
    }

    pub(super) fn windows_key_down() -> bool {
        down(VK_LWIN) || down(VK_RWIN)
    }

    pub(super) fn async_modifiers() -> u8 {
        [
            (VK_SHIFT, modifiers::SHIFT),
            (VK_CONTROL, modifiers::CONTROL),
            (VK_MENU, modifiers::ALT),
            (VK_LWIN, modifiers::SUPER),
            (VK_RWIN, modifiers::SUPER),
        ]
        .into_iter()
        .filter(|&(vk, _)| down(vk))
        .fold(0, |bits, (_, bit)| bits | bit)
    }

    /// Whether the foreground thread is in a size/move or menu loop (`GetGUIThreadInfo(0)`).
    pub(super) fn in_modal_loop() -> bool {
        // SAFETY: a zeroed `GUITHREADINFO` with its size set is what the call fills in.
        unsafe {
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = size_of::<GUITHREADINFO>() as u32;
            GetGUIThreadInfo(0, &mut info) != 0 && info.flags & (GUI_INMOVESIZE | GUI_INMENUMODE) != 0
        }
    }
}

#[cfg(not(all(windows, not(test))))]
mod os {
    pub(super) fn buttons_down() -> bool {
        false
    }
    pub(super) fn windows_key_down() -> bool {
        false
    }
    pub(super) fn async_modifiers() -> u8 {
        0
    }
    pub(super) fn in_modal_loop() -> bool {
        false
    }
}
