//! Who holds the keyboard and the foreground hand-over that follows it (spec §3). Each frame `place_native` evaluates
//! `keyboard_owner`, asks `handover` where the foreground must move, and `apply_handover` moves it: a request to the
//! host in front (`ForegroundToApp`) or a level in the next `Desired` (`NativeHost::host_foreground`) for the
//! window-call thread.

use super::{Lift, Owner};
use crate::App;
use manifold_view_protocol::HostToView;

/// The desired keyboard owner: the lifted host unless the app wants keys (`App::app_wants_keyboard`).
pub(crate) fn keyboard_owner(lift: Option<&Lift>, app_wants_keyboard: bool) -> Owner {
    match lift {
        Some(lift) if !app_wants_keyboard => Owner::Host(lift.hwnd),
        _ => Owner::App,
    }
}

/// The window the foreground must move to for `owner`, `None` when it is already there or must not move now: another
/// application is in front, a mouse button, Windows key or Alt is held, or a size/move or menu loop runs. `foreground` is
/// the app (`app`), another window the app owns (a host, registered or not), or 0 before any is known. An unregistered
/// host in front asks for `Owner::App`, which `apply_handover` cannot send yet: it retries each frame until the host's
/// `Window` registers it.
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

/// The modifiers a page input carries: the keys' real state while a host holds the keyboard (the app sees no key
/// events then), else winit's.
pub(crate) fn modifiers_for(owner: &Owner, async_bits: u8, winit_bits: u8) -> u8 {
    match owner {
        Owner::Host(_) => async_bits,
        Owner::App => winit_bits,
    }
}

/// The modifier bits of the keys `down` reports held, by virtual-key code (`VK_SHIFT`, `VK_CONTROL`, `VK_MENU`,
/// `VK_LWIN`, `VK_RWIN`): the pure half of `os::async_modifiers`, whose `GetAsyncKeyState` is the thin shell.
#[cfg_attr(not(any(windows, test)), allow(dead_code, reason = "only the Windows read calls it"))]
pub(crate) fn modifier_bits(down: impl Fn(u16) -> bool) -> u8 {
    [
        (0x10, manifold_view_protocol::modifiers::SHIFT),
        (0x11, manifold_view_protocol::modifiers::CONTROL),
        (0x12, manifold_view_protocol::modifiers::ALT),
        (0x5B, manifold_view_protocol::modifiers::SUPER),
        (0x5C, manifold_view_protocol::modifiers::SUPER),
    ]
    .into_iter()
    .filter(|&(vk, _)| down(vk))
    .fold(0, |bits, (_, bit)| bits | bit)
}

/// Whether `down` reports a key held that blocks a hand-over (`plan_handover`): the Windows key (`VK_LWIN`,
/// `VK_RWIN`) or Alt (`VK_MENU`). The pure half of `os::shell_keys_down`, as `modifier_bits` is of `async_modifiers`.
#[cfg_attr(not(any(windows, test)), allow(dead_code, reason = "only the Windows read calls it"))]
pub(crate) fn shell_keys_held(down: impl Fn(u16) -> bool) -> bool {
    [0x5B, 0x5C, 0x12].into_iter().any(down)
}

impl App {
    /// Whether the app's own widgets want this frame's keys (`m1`): a text field, a modal, the Ctrl+K palette (its
    /// Escape and arrows work even after its field loses focus), or a focus request whose field has not drawn yet.
    /// Not egui's `wants_keyboard_input`, which any focused button satisfies.
    pub(crate) fn app_wants_keyboard(&self) -> bool {
        crate::shortcuts::text_field_has_keys(&self.egui_ctx)
            || self.modal_open()
            || self.menus.omni_popup.open.is_some()
            || self.pending_focus.is_some()
    }

    /// A mouse button is down: egui's pointer, or the physical state, since the foreground hook's edge for a click
    /// arrives before winit delivers it.
    pub(crate) fn button_down(&self) -> bool {
        self.egui_ctx.input(|i| i.pointer.any_down()) || os::buttons_down()
    }

    /// The hand-over target for `owner` (`handover`) and whether a guard blocks the foreground now: another
    /// application in front, a button, the Windows key (the shell applies Win+arrow to the foreground window when the
    /// arrow goes down) or Alt held (a host's Alt+Space or Alt+F4 hand-back, `PostToOwner`, must reach its menu loop
    /// first), or a size/move or menu loop. While blocked `place_native` posts no level either.
    pub(crate) fn plan_handover(&self, owner: Owner) -> (Option<Owner>, bool) {
        let native = &self.page_input.native;
        let held = self.button_down() || os::shell_keys_down();
        let modal = os::in_modal_loop();
        let blocked = !native.app_active || held || modal;
        let to = native
            .app_hwnd
            .and_then(|app| handover(owner, native.last_foreground, app, native.app_active, held, modal));
        (to, blocked)
    }

    /// Moves the foreground toward `to`. To the app: ask the host in front (`requested_app` names the one asked, so
    /// a foreground that moved on to another host is asked again), post no level. To a host: let go of what the page
    /// saw held, record the level.
    pub(crate) fn apply_handover(&mut self, to: Owner) {
        match to {
            Owner::App => {
                self.page_input.native.host_foreground = None;
                let in_front = self.page_input.native.last_foreground;
                if self.page_input.native.requested_app != Some(in_front) {
                    if let Some(tab) = self.tab_of_hwnd(in_front).and_then(|id| self.nodes.get_mut(&id)?.as_tab_mut()) {
                        tab.tab.send(&HostToView::ForegroundToApp);
                        self.page_input.native.requested_app = Some(in_front);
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

    /// The foreground went from a host to the app (`note_foreground`): the app's own request is answered. Any move
    /// back to a host waits for a frame, which this asks for (the loop may be idle).
    pub(crate) fn host_to_app_edge(&mut self) {
        self.page_input.native.requested_app = None;
        self.wake_for_input();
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
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON},
        WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO, GUI_INMENUMODE, GUI_INMOVESIZE},
    };

    fn down(vk: u16) -> bool {
        // SAFETY: a plain Win32 call on a virtual-key code.
        unsafe { GetAsyncKeyState(vk as i32) < 0 }
    }

    pub(super) fn buttons_down() -> bool {
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().any(down)
    }

    pub(super) fn shell_keys_down() -> bool {
        super::shell_keys_held(down)
    }

    pub(super) fn async_modifiers() -> u8 {
        super::modifier_bits(down)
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
    pub(super) fn shell_keys_down() -> bool {
        false
    }
    pub(super) fn async_modifiers() -> u8 {
        0
    }
    pub(super) fn in_modal_loop() -> bool {
        false
    }
}
