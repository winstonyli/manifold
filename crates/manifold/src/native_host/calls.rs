//! The window-call thread: the only place the app calls into a host's window (spec §2). The UI thread posts the
//! `Desired` state to a one-slot mailbox (`Mailbox::post`, the newest wins); the thread reconciles it (`plan_calls`)
//! and makes the Win32 calls (`run`), so a stalled host stalls this thread and never the UI. The watchdog ends a
//! host that stays stalled.

use super::{Desired, RectPx};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// Where a host window waits while it is not lifted.
pub(crate) const PARK: i32 = -32000;

/// A move that shows nothing and takes no focus: no size, no z-order change, no activation, and no
/// `SWP_SHOWWINDOW`, so placing a window the system has hidden (a minimized app's owned host) leaves it hidden.
/// Asynchronous, so a stalled host does not stall the caller.
#[cfg(windows)]
pub(crate) const MOVE_FLAGS: u32 = {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    };
    SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS
};

/// One window call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Call {
    /// Moves `hwnd` to screen `(x, y)`; parking is a move to `(PARK, PARK)`.
    Move { hwnd: u64, x: i32, y: i32 },
    /// Clips `hwnd` to a `size` pane minus `holes` (pane-relative), a null region when there are none.
    Region { hwnd: u64, holes: Vec<RectPx>, size: (u32, u32) },
    /// Asks for `hwnd` to be the foreground window, if the foreground is still the app's (`app_owns`).
    Foreground { hwnd: u64 },
}

/// The calls that take the windows from `prev` to `next`. A move or a region goes out only on change; a window that
/// was not lifted (parked, or another one) always gets its region, so a re-lift never shows a stale clip; the old
/// window is parked before the new one is placed; the foreground request goes out on every post that wants it, a
/// level the thread makes a no-op once it holds.
pub(crate) fn plan_calls(prev: &Desired, next: &Desired) -> Vec<Call> {
    let mut calls = Vec::new();
    let was = prev.lift.as_ref();
    let now = next.lift.as_ref();
    if let Some(old) = was.filter(|old| now.is_none_or(|n| n.hwnd != old.hwnd)) {
        calls.push(Call::Move { hwnd: old.hwnd, x: PARK, y: PARK });
    }
    if let Some(lift) = now {
        let same_window = was.filter(|old| old.hwnd == lift.hwnd);
        if same_window.is_none_or(|old| old.holes_px != lift.holes_px || old.size_px != lift.size_px) {
            calls.push(Call::Region { hwnd: lift.hwnd, holes: lift.holes_px.clone(), size: lift.size_px });
        }
        if same_window.is_none() || prev.origin_screen_px != next.origin_screen_px {
            let (x, y) = next.origin_screen_px;
            calls.push(Call::Move { hwnd: lift.hwnd, x, y });
        }
    }
    if let Some(hwnd) = next.host_foreground {
        calls.push(Call::Foreground { hwnd });
    }
    calls
}

/// Makes one call on the app window `app`'s hosts and says whether it took effect. Never fails the caller: a call the
/// system refuses is a no-op that returns false. A move or region on a window that no longer exists is done (true),
/// since no retry could ever succeed and a permanent failure would pin `serve` to re-sending forever. A `Foreground`
/// is a level re-sent on every post and not part of the reconciled state, so it is always true.
#[cfg(windows)]
pub(crate) fn run(app: u64, call: &Call) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF};
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, SetForegroundWindow, SetWindowPos};
    // SAFETY: plain Win32 calls on window handles that may have gone (the calls then fail and are ignored) and on
    // regions created and, unless `SetWindowRgn` takes them, deleted here.
    unsafe {
        if let Call::Move { hwnd, .. } | Call::Region { hwnd, .. } = call {
            if IsWindow(*hwnd as _) == 0 {
                return true;
            }
        }
        match call {
            Call::Move { hwnd, x, y } => SetWindowPos(*hwnd as _, 0 as _, *x, *y, 0, 0, MOVE_FLAGS) != 0,
            Call::Region { hwnd, holes, size } => {
                if holes.is_empty() {
                    return SetWindowRgn(*hwnd as _, 0 as _, 1) != 0;
                }
                // A region that cannot be built makes no `SetWindowRgn` call: a failed clip must not remove the
                // existing one.
                let pane = CreateRectRgn(0, 0, size.0 as i32, size.1 as i32);
                if pane.is_null() {
                    return false;
                }
                for hole in holes {
                    let cut = CreateRectRgn(hole.x, hole.y, hole.x + hole.w, hole.y + hole.h);
                    if cut.is_null() {
                        DeleteObject(pane as _);
                        return false;
                    }
                    CombineRgn(pane, pane, cut, RGN_DIFF);
                    DeleteObject(cut as _);
                }
                // The system owns the region once it is set.
                if SetWindowRgn(*hwnd as _, pane, 1) == 0 {
                    DeleteObject(pane as _);
                    return false;
                }
                true
            }
            Call::Foreground { hwnd } => {
                // A late request with another application in front does nothing.
                let foreground = super::active::foreground_window();
                if foreground.hwnd != *hwnd && super::active::app_owns(foreground.root_owner, app) {
                    SetForegroundWindow(*hwnd as _);
                }
                true
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn run(_app: u64, _call: &Call) -> bool {
    true
}

#[derive(Default)]
struct Slot {
    next: Option<Desired>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    wake: Condvar,
}

impl Shared {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The UI thread's end of the one-slot mailbox. Dropping it ends the thread.
pub(super) struct Mailbox(Arc<Shared>);

impl Mailbox {
    /// Starts the thread for hosts owned by the app window `app`. It keeps that handle for its life.
    pub(super) fn start(app: u64) -> Self {
        Self::start_with(move |call| run(app, call)).0
    }

    /// `start` with the call-maker given (it returns whether the call took effect), and the thread's handle (`None` if
    /// it did not start): the test seam.
    pub(super) fn start_with(
        run: impl FnMut(&Call) -> bool + Send + 'static,
    ) -> (Self, Option<std::thread::JoinHandle<()>>) {
        let shared = Arc::new(Shared::default());
        let thread = shared.clone();
        let spawned = std::thread::Builder::new().name("native-window-calls".into()).spawn(move || serve(&thread, run));
        if let Err(err) = &spawned {
            eprintln!("native host: the window-call thread did not start: {err}");
        }
        (Self(shared), spawned.ok())
    }

    /// Replaces what is waiting with `desired`: the thread acts on the newest only.
    pub(super) fn post(&self, desired: Desired) {
        self.0.slot().next = Some(desired);
        self.0.wake.notify_one();
    }
}

impl Drop for Mailbox {
    fn drop(&mut self) {
        self.0.slot().closed = true;
        self.0.wake.notify_one();
    }
}

/// The thread: waits for a post, plans the calls from the state it last reached, and makes them. `prev` advances to
/// the post only when every call took effect; after a failure the next post replans from the last state fully
/// reached and re-sends the failed calls (and the succeeded ones, which are idempotent). The retry waits for the next
/// post (the UI posts every rendered frame), not a timer.
fn serve(shared: &Shared, mut run: impl FnMut(&Call) -> bool) {
    let mut prev = Desired::default();
    loop {
        let next = {
            let mut slot = shared.slot();
            loop {
                if slot.closed {
                    return;
                }
                if let Some(next) = slot.next.take() {
                    break next;
                }
                slot = shared.wake.wait(slot).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let mut reached = true;
        for call in plan_calls(&prev, &next) {
            reached &= run(&call);
        }
        if reached {
            prev = next;
        }
    }
}
