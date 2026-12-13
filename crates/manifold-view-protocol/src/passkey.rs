//! The passkey wire between a view host and the app: what the page-side wrapper (`PASSKEY_SCRIPT`) posts, the rules a
//! post line must pass, the routing both engine hosts share (`route_passkey`), the script that answers the page, and
//! the blocker's calls and state. The keys, the signer and the ask are the app's; nothing here sees one.

use std::ops::Range;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::ask_table::{AskTable, LABEL_CAP};
use crate::messages::{Ask, ViewToHost};

/// The most bytes a post line may hold; a longer one is dropped unparsed.
pub const POST_CAP: usize = 131_072;
/// The most bytes a challenge decodes to.
pub const CHALLENGE_MAX: usize = 3072;
/// The most bytes a user handle decodes to (WebAuthn allows 1 to 64).
pub const USER_ID_MAX: usize = 64;
/// The most bytes a credential id decodes to.
pub const ID_MAX: usize = 1023;
/// The most entries of `allow`, `exclude` and `ids`.
pub const LIST_MAX: usize = 64;

/// What the page asked of user verification (`userVerification`; any other value is `Preferred`, as WebAuthn defaults).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Uv {
    Required,
    Preferred,
    Discouraged,
}

/// A page's `navigator.credentials.create` or `get`, as the app sees it. Every binary field is unpadded base64url.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PasskeyAsk {
    /// The posting document's origin, from the engine; never read from the line.
    pub origin: String,
    pub rp: String,
    pub challenge: String,
    pub uv: Uv,
    pub op: PasskeyOp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PasskeyOp {
    /// `name` is the page's `user.name`, well-formed and cut to `LABEL_CAP` characters by the wrapper.
    Create {
        user_id: String,
        name: String,
        exclude: Vec<String>,
        cred_props: bool,
    },
    Get {
        allow: Vec<String>,
    },
}

/// A `signal*` call: what the page says about the credentials it knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PasskeySignal {
    Unknown { rp: String, id: String },
    Accepted { rp: String, user_id: String, ids: Vec<String> },
    Details { rp: String, user_id: String, name: String },
}

/// The one strict codec for binary fields: unpadded base64url.
pub fn b64u(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `None` for anything `b64u` would not write: padding, the standard alphabet, a stray bit, a bad length.
pub fn unb64u(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

/// The origin of a document the passkey wire may serve: `https`, or `http` on `localhost` or `*.localhost`, with a
/// domain host. Built from the parsed parts, never from the input text; an IP, a trailing dot or any other scheme is
/// `None`.
pub fn top_origin(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let Host::Domain(host) = url.host()? else { return None };
    let local = host == "localhost" || host.ends_with(".localhost");
    let secure = match url.scheme() {
        "https" => true,
        "http" => local,
        _ => false,
    };
    if !secure || host.is_empty() || host.ends_with('.') {
        return None;
    }
    Some(match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

/// The origin of the posting document when it is the tab's top document's too, else `None`. Origins, not URLs: the
/// renderer's stamp and the browser's `frame.url()` can differ by a `pushState` or a fragment.
pub fn posting_origin(document_url: &str, top_url: &str) -> Option<String> {
    let origin = top_origin(document_url)?;
    (top_origin(top_url).as_deref() == Some(origin.as_str())).then_some(origin)
}

fn plain_host(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

/// Whether a page on `host` may name `rp` as its relying party: the rp is the host, or a parent of it that is not a
/// public suffix (the public suffix list, its implicit `*` rule included, so `corp` and `localhost` are suffixes).
/// Both are plain lower-case `[a-z0-9.-]`, so an `_` is refused.
pub fn rp_allowed(host: &str, rp: &str) -> bool {
    if !plain_host(host) || !plain_host(rp) {
        return false;
    }
    if host == rp {
        return true;
    }
    host.strip_suffix(rp).is_some_and(|head| head.ends_with('.'))
        && psl::suffix(rp.as_bytes()).is_none_or(|s| s.as_bytes() != rp.as_bytes())
}

/// What a post line is, once it passed the rules (`passkey_post`).
#[derive(Debug, Clone, PartialEq)]
pub enum PasskeyPost {
    Ask {
        token: u64,
        ask: PasskeyAsk,
    },
    End(u64),
    Signal(PasskeySignal),
    /// The page gets `{"error": error}` for `token`.
    Refuse {
        token: u64,
        error: &'static str,
    },
}

const NOT_ALLOWED: &str = "NotAllowedError";
const SECURITY: &str = "SecurityError";

/// The ask's JSON, as the wrapper writes it: `PasskeyAsk` without `origin`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskLine {
    rp: String,
    challenge: String,
    uv: Uv,
    op: PasskeyOp,
}

fn token_of(text: &str) -> Option<u64> {
    let hex = text.len() == 16 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    hex.then(|| u64::from_str_radix(text, 16).ok()).flatten()
}

fn bytes_in(text: &str, range: Range<usize>) -> bool {
    unb64u(text).is_some_and(|b| range.contains(&b.len()))
}

fn ids_ok(ids: &[String]) -> bool {
    ids.len() <= LIST_MAX && ids.iter().all(|id| bytes_in(id, 1..ID_MAX + 1))
}

fn name_ok(name: &str) -> bool {
    name.chars().count() <= LABEL_CAP
}

/// The origin's host, when it parses (the engine's origins always do).
fn host_of(origin: &str) -> Option<String> {
    Some(Url::parse(origin).ok()?.host_str()?.to_string())
}

/// The engine's origin when it equals the line's own: a post an honest wrapper made, which WebView2 may credit to the
/// next document, differs and is refused.
fn same_origin<'a>(engine: Option<&'a str>, line: &str) -> Option<&'a str> {
    engine.filter(|e| *e == line)
}

fn rp_ok(origin: &str, rp: &str) -> bool {
    host_of(origin).is_some_and(|host| rp_allowed(&host, rp))
}

fn ask_of(rest: &str, engine: Option<&str>) -> Result<PasskeyAsk, &'static str> {
    let (line_origin, json) = rest.split_once(' ').ok_or(NOT_ALLOWED)?;
    let origin = same_origin(engine, line_origin).ok_or(NOT_ALLOWED)?;
    let AskLine { rp, challenge, uv, op } = serde_json::from_str(json).map_err(|_| NOT_ALLOWED)?;
    let fields = bytes_in(&challenge, 0..CHALLENGE_MAX + 1)
        && match &op {
            PasskeyOp::Create { user_id, name, exclude, .. } => {
                bytes_in(user_id, 1..USER_ID_MAX + 1) && name_ok(name) && ids_ok(exclude)
            }
            PasskeyOp::Get { allow } => ids_ok(allow),
        };
    if !fields {
        return Err(NOT_ALLOWED);
    }
    if !rp_ok(origin, &rp) {
        return Err(SECURITY);
    }
    Ok(PasskeyAsk { origin: origin.to_string(), rp, challenge, uv, op })
}

fn signal_of(rest: &str, engine: Option<&str>) -> Option<PasskeySignal> {
    let (line_origin, json) = rest.split_once(' ')?;
    let origin = same_origin(engine, line_origin)?;
    let signal: PasskeySignal = serde_json::from_str(json).ok()?;
    let (rp, fields) = match &signal {
        PasskeySignal::Unknown { rp, id } => (rp, bytes_in(id, 1..ID_MAX + 1)),
        PasskeySignal::Accepted { rp, user_id, ids } => (rp, bytes_in(user_id, 1..USER_ID_MAX + 1) && ids_ok(ids)),
        PasskeySignal::Details { rp, user_id, name } => (rp, bytes_in(user_id, 1..USER_ID_MAX + 1) && name_ok(name)),
    };
    (fields && rp_ok(origin, rp)).then_some(signal)
}

/// Reads one post line (`passkey <token> <origin> <json>`, `passkey-end <token>` or `passkey-signal <origin> <json>`)
/// against `origin`, the engine's `posting_origin` for the document that posted it. A line that breaks a rule is
/// `Refuse` when its token parsed (an ask), else `None`, as is any signal that breaks one.
pub fn passkey_post(text: &str, origin: Option<&str>) -> Option<PasskeyPost> {
    if let Some(rest) = text.strip_prefix("passkey-end ") {
        return Some(PasskeyPost::End(token_of(rest)?));
    }
    if let Some(rest) = text.strip_prefix("passkey-signal ") {
        return signal_of(rest, origin).map(PasskeyPost::Signal);
    }
    let (token, rest) = text.strip_prefix("passkey ")?.split_once(' ')?;
    let token = token_of(token)?;
    Some(match ask_of(rest, origin) {
        Ok(ask) => PasskeyPost::Ask { token, ask },
        Err(error) => PasskeyPost::Refuse { token, error },
    })
}

/// A token bucket: `burst` at the start, `rate` a second back.
#[derive(Debug)]
struct Bucket {
    rate: f64,
    burst: f64,
    level: f64,
    at: Option<Instant>,
}

impl Bucket {
    fn new(rate: f64, burst: f64) -> Self {
        Self { rate, burst, level: burst, at: None }
    }

    fn take(&mut self, now: Instant) -> bool {
        if let Some(at) = self.at {
            self.level = (self.level + now.saturating_duration_since(at).as_secs_f64() * self.rate).min(self.burst);
        }
        self.at = Some(self.at.map_or(now, |at| at.max(now)));
        let ok = self.level >= 1.0;
        if ok {
            self.level -= 1.0;
        }
        ok
    }
}

/// How fast one host takes post lines: 8 ask lines a second (burst 16), and a signal per 10 s (burst 4), since each
/// changing signal writes the jar. A `passkey ` line the ask bucket drops still gets its refusal script, from the
/// `reply` bucket (32 a second, burst 64), so the page's call does not hang; past that the line drops unanswered.
/// `passkey-end` lines are never limited.
#[derive(Debug)]
pub struct PostLimit {
    ask: Bucket,
    signal: Bucket,
    reply: Bucket,
}

impl Default for PostLimit {
    fn default() -> Self {
        Self { ask: Bucket::new(8.0, 16.0), signal: Bucket::new(0.1, 4.0), reply: Bucket::new(32.0, 64.0) }
    }
}

/// What a host's ask handle must say so `route_passkey` can withdraw it on a `passkey-end`.
pub trait PasskeyHandle {
    /// The token of a passkey ask's handle; `None` for any other.
    fn passkey_token(&self) -> Option<u64>;
}

/// The script a host runs in the posting document to answer `token`: `reply` is JSON written by the app (or
/// `{"error":name}` from the routing), embedded as is, and `None` is `null`. It is bound to `origin` (JSON-encoded
/// here), so it reaches no other document; the token is 16 lower-case hex digits.
pub fn passkey_answer_script(token: u64, reply: Option<&str>, origin: &str) -> String {
    let origin = serde_json::to_string(origin).unwrap_or_else(|_| String::from("null"));
    let reply = reply.unwrap_or("null");
    format!("location.origin==={origin}&&window.__mfPasskeyAnswer&&window.__mfPasskeyAnswer(\"{token:016x}\",{reply});")
}

/// Takes one post line from a page: charges the host's buckets, reads it against `origin` (the engine's, from
/// `posting_origin`), and raises, withdraws, queues or refuses. Returns the script the host must run in the posting
/// document (a refusal's answer), or `None`. `make` builds the host's handle from the token and the checked origin.
pub fn route_passkey<H: PasskeyHandle>(
    table: &mut AskTable<H>,
    now: Instant,
    origin: Option<&str>,
    text: &str,
    make: impl FnOnce(u64, &str) -> H,
) -> Option<String> {
    let charged = if text.starts_with("passkey-end ") {
        true
    } else if text.starts_with("passkey-signal ") {
        table.post_limit.signal.take(now)
    } else if text.starts_with("passkey ") {
        table.post_limit.ask.take(now)
    } else {
        return None;
    };
    if text.len() > POST_CAP {
        return None;
    }
    if !charged {
        // A dropped ask line the page is waiting on gets NotAllowedError, within the reply bucket.
        if !text.starts_with("passkey ") || !table.post_limit.reply.take(now) {
            return None;
        }
        let Some(PasskeyPost::Ask { token, ask }) = passkey_post(text, origin) else { return None };
        let reply = format!(r#"{{"error":"{NOT_ALLOWED}"}}"#);
        return Some(passkey_answer_script(token, Some(&reply), &ask.origin));
    }
    match passkey_post(text, origin)? {
        PasskeyPost::Ask { token, ask } => {
            let handle = make(token, &ask.origin);
            table.ask(handle, Ask::Passkey(ask));
            None
        }
        PasskeyPost::End(token) => {
            table.withdraw_where(|h| h.passkey_token() == Some(token));
            None
        }
        PasskeyPost::Signal(signal) => {
            table.queue(ViewToHost::PasskeySignal(signal));
            None
        }
        PasskeyPost::Refuse { token, error } => {
            let line_origin = text.split(' ').nth(2).unwrap_or_default();
            let reply = format!(r#"{{"error":"{error}"}}"#);
            Some(passkey_answer_script(token, Some(&reply), origin.unwrap_or(line_origin)))
        }
    }
}

/// The two CDP calls that give the page an authenticator that answers nothing: no Windows Security dialog can open
/// for a call that skipped the wrapper. Sent in this order, before any document.
pub const BLOCKER: [(&str, &str); 2] = [
    ("WebAuthn.enable", r#"{"enableUI":false}"#),
    (
        "WebAuthn.addVirtualAuthenticator",
        r#"{"options":{"protocol":"ctap2","transport":"internal","hasResidentKey":true,"hasUserVerification":true,"isUserVerified":true,"automaticPresenceSimulation":false}}"#,
    ),
];

/// The message ids of the `BLOCKER` calls: below every pull id, since the blocker goes first and CEF documents message
/// ids as incremental.
pub const BLOCK_IDS: Range<i32> = 1..1 + BLOCKER.len() as i32;
/// The first id a pull may use.
pub const PULL_ID_BASE: i32 = BLOCK_IDS.end;

/// How far the blocker is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blocker {
    Pending(Instant),
    Ready,
}

/// The state after the reply to call `id`: `Ready` when the last call succeeded (one DevTools session answers in
/// order, so the first did too); a failure leaves it as it was.
pub fn block_reply(state: Blocker, id: i32, ok: bool) -> Blocker {
    if ok && id == BLOCK_IDS.end - 1 {
        Blocker::Ready
    } else {
        state
    }
}

/// Whether the blocker has been pending for over 5 s: the host cannot guarantee that no native call opens a dialog.
pub fn block_fatal(state: Blocker, now: Instant) -> bool {
    matches!(state, Blocker::Pending(since) if now.saturating_duration_since(since) > Duration::from_secs(5))
}

/// The variable the gate's native-call launch sets to `1` so a debug host skips `PASSKEY_SCRIPT` (the blocker still
/// runs), to prove the blocker alone stops a native call.
pub const NO_PASSKEY_SCRIPT_ENV: &str = "MANIFOLD_GATE_NO_PASSKEY_SCRIPT";

pub fn no_passkey_script() -> bool {
    cfg!(debug_assertions) && std::env::var_os(NO_PASSKEY_SCRIPT_ENV).is_some_and(|v| v == "1")
}

/// The wrapper: a function expression of `post` and `secret`, installed in every frame before the page's own script
/// as `"(" + PASSKEY_SCRIPT + ")(" + post + "," + secret + ")"` (`SELECT_SCRIPT`'s way, with a second argument). With
/// a non-empty `secret`, every line it posts starts `<secret> `, which only a host that holds it accepts. Its
/// behaviour is stated in the jar passkeys plan, Task 1.
pub const PASSKEY_SCRIPT: &str = include_str!("passkey_script.js");

#[cfg(test)]
mod tests;
