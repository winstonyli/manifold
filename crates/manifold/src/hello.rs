//! Windows Hello as the "is it you" step of a passkey ask: `UserConsentVerifier`, asked for through its window interop
//! so the prompt belongs to the app's window. The prompt runs in a `CredentialUIBroker` process and takes seconds, so
//! it runs on a thread of its own and reports through `done`.

use std::sync::atomic::{AtomicU64, Ordering};

/// Windows Hello's answer to the prompt `nonce` stood for (`UserEvent::Passkey`): `ok` only for a verified user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PasskeyVerified {
    pub(crate) nonce: u64,
    pub(crate) ok: bool,
}

/// A number no earlier prompt of this process had: what ties a result back to the ask that wanted it.
pub(crate) fn next_nonce() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Asks Windows Hello to confirm the user, showing `message`, as a child of the window `hwnd`, and calls `done` once:
/// `true` only for `Verified`. A missing window, any other result and any error are `false`; with no window it is
/// at once, on this thread, and the call never reaches the OS (an unowned Hello prompt would open on screen: x2,
/// 2026-12-12). Off Windows it is `false` at once.
pub(crate) fn verify(hwnd: Option<u64>, message: String, done: impl FnOnce(bool) + Send + 'static) {
    #[cfg(windows)]
    if let Some(hwnd) = hwnd.filter(|&h| h != 0) {
        std::thread::spawn(move || done(request(hwnd, &message).unwrap_or(false)));
        return;
    }
    let _ = (hwnd, message);
    done(false);
}

#[cfg(windows)]
fn request(hwnd: u64, message: &str) -> windows::core::Result<bool> {
    use windows::core::{factory, HSTRING};
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::{IUserConsentVerifierInterop, RoInitialize, RO_INIT_MULTITHREADED};

    // SAFETY: a fresh thread; the interface calls below are plain COM calls on objects this function owns.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    let operation: windows_future::IAsyncOperation<UserConsentVerificationResult> =
        unsafe { interop.RequestVerificationForWindowAsync(HWND(hwnd as *mut _), &HSTRING::from(message))? };
    Ok(operation.join()? == UserConsentVerificationResult::Verified)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_without_a_window_reports_false_once() {
        let (tx, rx) = std::sync::mpsc::channel();
        verify(None, "Confirm it's you".into(), move |ok| tx.send(ok).unwrap());
        assert_eq!(rx.try_recv(), Ok(false), "at once, no thread, no prompt");
        assert!(rx.try_recv().is_err(), "once");

        // A zero handle is no window either: it must never reach the call.
        let (tx, rx) = std::sync::mpsc::channel();
        verify(Some(0), "Confirm it's you".into(), move |ok| tx.send(ok).unwrap());
        assert_eq!(rx.try_recv(), Ok(false));
    }

    #[test]
    fn nonces_are_distinct() {
        let (a, b) = (next_nonce(), next_nonce());
        assert!(b > a);
    }
}
