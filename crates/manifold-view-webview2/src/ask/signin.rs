//! Sign-in asks (`BasicAuthenticationRequested`). The request is held under a deferral until the app answers; the
//! password goes from the answer into the engine's response and is never logged or kept.

use manifold_view_protocol::{Answer, Ask};
use webview2_com::take_pwstr;
use webview2_com::BasicAuthenticationRequestedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2BasicAuthenticationRequestedEventArgs, ICoreWebView2Deferral, ICoreWebView2_10,
};
use windows::core::{Interface, HSTRING, PWSTR};

use super::{Asks, Handle};

/// Takes every basic-authentication challenge: no engine sign-in dialog opens. A runtime without `ICoreWebView2_10` is
/// an error, since its dialog could not be kept off.
pub(super) fn register(webview: &ICoreWebView2, asks: &Asks) -> Result<(), webview2_com::Error> {
    let webview10 = webview.cast::<ICoreWebView2_10>()?;
    let table = asks.clone();
    let handler = BasicAuthenticationRequestedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            on_request(&table, args);
        }
        Ok(())
    }));
    let mut token = Default::default();
    unsafe { webview10.add_BasicAuthenticationRequested(&handler, &mut token) }?;
    Ok(())
}

fn on_request(asks: &Asks, args: ICoreWebView2BasicAuthenticationRequestedEventArgs) {
    let (mut uri, mut challenge) = (PWSTR::null(), PWSTR::null());
    let read = unsafe { args.Uri(&mut uri).and(args.Challenge(&mut challenge)) };
    let (origin, challenge) = (take_pwstr(uri), take_pwstr(challenge));
    // Without a deferral or a readable request nothing can be held: the request is cancelled, never left to the engine.
    match (read, unsafe { args.GetDeferral() }) {
        (Ok(()), Ok(deferral)) => {
            let ask = Ask::SignIn { origin, realm: realm_of(&challenge) };
            asks.borrow_mut().ask(Handle::SignIn(args, deferral), ask);
        }
        _ => {
            let _ = unsafe { args.SetCancel(true) };
        }
    }
}

/// The `realm="…"` of a `WWW-Authenticate` challenge, else empty.
pub(crate) fn realm_of(challenge: &str) -> String {
    // ASCII lower-casing keeps byte offsets, so the match position indexes the original.
    let lower = challenge.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("realm=\"") {
        let start = from + at;
        let value = start + "realm=\"".len();
        if start == 0 || matches!(lower.as_bytes()[start - 1], b' ' | b',' | b'\t') {
            return challenge[value..].split('"').next().unwrap_or("").to_owned();
        }
        from = value;
    }
    String::new()
}

/// Ends the request: the answer's credentials go in the response, anything else (or a response that cannot be set)
/// cancels it. The deferral is completed last, always.
pub(super) fn complete(
    args: ICoreWebView2BasicAuthenticationRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    answer: Answer,
) {
    unsafe {
        let signed_in = match answer {
            Answer::SignIn { user, password } => args
                .Response()
                .and_then(|r| {
                    r.SetUserName(&HSTRING::from(user))?;
                    r.SetPassword(&HSTRING::from(password.0))
                })
                .is_ok(),
            _ => false,
        };
        if !signed_in {
            let _ = args.SetCancel(true);
        }
        let _ = deferral.Complete();
    }
}

#[cfg(test)]
mod tests {
    use super::realm_of;

    #[test]
    fn realm_of_challenge() {
        assert_eq!(realm_of(r#"Basic realm="gate""#), "gate");
        assert_eq!(realm_of(""), "");
    }
}
