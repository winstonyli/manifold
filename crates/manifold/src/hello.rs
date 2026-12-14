//! Windows Hello as the "is it you" step of a passkey ask: `UserConsentVerifier`, asked for through its window interop
//! so the prompt belongs to the app's window. The prompt runs in a `CredentialUIBroker` process and takes seconds, so
//! it runs on a thread of its own and reports through `done`.

use std::sync::atomic::{AtomicU64, Ordering};

/// Windows Hello's answer to the prompt `nonce` stood for (`UserEvent::Passkey`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PasskeyVerified {
    pub(crate) nonce: u64,
    pub(crate) hello: Hello,
}

/// How a Windows Hello prompt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hello {
    /// The user was confirmed.
    Verified,
    /// The prompt ran and the user did not confirm: cancelled it, or ran out of tries. A no, as in Windows' own
    /// passkey flow.
    Refused,
    /// Hello could not ask: not set up, no device, turned off by policy, busy, no window, an error, or not Windows.
    Unavailable,
}

/// A number no earlier prompt of this process had: what ties a result back to the ask that wanted it.
pub(crate) fn next_nonce() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Asks Windows Hello to confirm the user, showing `message`, as a child of the window `hwnd`, and calls `done` once
/// with how it ended. With no window it is `Unavailable` at once, on this thread, and the call never reaches the OS
/// (an unowned Hello prompt would open on screen: x2, 2026-12-12). Off Windows it is `Unavailable` at once.
pub(crate) fn verify(hwnd: Option<u64>, message: String, done: impl FnOnce(Hello) + Send + 'static) {
    #[cfg(windows)]
    if let Some(hwnd) = hwnd.filter(|&h| h != 0) {
        std::thread::spawn(move || done(request(hwnd, &message).map_or(Hello::Unavailable, outcome)));
        return;
    }
    let _ = (hwnd, message);
    done(Hello::Unavailable);
}

#[cfg(windows)]
fn outcome(r: windows::Security::Credentials::UI::UserConsentVerificationResult) -> Hello {
    use windows::Security::Credentials::UI::UserConsentVerificationResult as R;
    match r {
        R::Verified => Hello::Verified,
        R::Canceled | R::RetriesExhausted => Hello::Refused,
        _ => Hello::Unavailable,
    }
}

#[cfg(windows)]
fn request(
    hwnd: u64,
    message: &str,
) -> windows::core::Result<windows::Security::Credentials::UI::UserConsentVerificationResult> {
    use windows::core::{factory, HSTRING};
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::{IUserConsentVerifierInterop, RoInitialize, RO_INIT_MULTITHREADED};

    // SAFETY: a fresh thread; the interface calls below are plain COM calls on objects this function owns.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    let operation: windows_future::IAsyncOperation<UserConsentVerificationResult> =
        unsafe { interop.RequestVerificationForWindowAsync(HWND(hwnd as *mut _), &HSTRING::from(message))? };
    operation.join()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_without_a_window_reports_unavailable_once() {
        let (tx, rx) = std::sync::mpsc::channel();
        verify(None, "Confirm it's you".into(), move |h| tx.send(h).unwrap());
        assert_eq!(rx.try_recv(), Ok(Hello::Unavailable), "at once, no thread, no prompt");
        assert!(rx.try_recv().is_err(), "once");

        // A zero handle is no window either: it must never reach the call.
        let (tx, rx) = std::sync::mpsc::channel();
        verify(Some(0), "Confirm it's you".into(), move |h| tx.send(h).unwrap());
        assert_eq!(rx.try_recv(), Ok(Hello::Unavailable));
    }

    #[cfg(windows)]
    #[test]
    fn only_a_cancel_or_used_up_tries_is_a_refusal() {
        use windows::Security::Credentials::UI::UserConsentVerificationResult as R;
        assert_eq!(outcome(R::Verified), Hello::Verified);
        for r in [R::Canceled, R::RetriesExhausted] {
            assert_eq!(outcome(r), Hello::Refused, "{r:?}");
        }
        for r in [R::DeviceNotPresent, R::NotConfiguredForUser, R::DisabledByPolicy, R::DeviceBusy] {
            assert_eq!(outcome(r), Hello::Unavailable, "{r:?}");
        }
    }

    #[test]
    fn nonces_are_distinct() {
        let (a, b) = (next_nonce(), next_nonce());
        assert!(b > a);
    }
}
