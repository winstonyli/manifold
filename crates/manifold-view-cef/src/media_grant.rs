//! The engine's copy of an allowed camera or microphone, so Chromium does not cancel a starting capture whose
//! permission it reads as ask (why: devlog "CEF's first getUserMedia cancel"; the design: spec 2026-12-04 page asks,
//! l1 "Engine copy"). The copy is a DevTools permission override for the tab's top origin, set before the request is
//! continued and set back to ask by a `Revoke`. It lives in the browser process's memory, so it ends with the host and
//! nothing is written to the profile. It has no authority: CEF asks the host for every request whatever it says. All of
//! it runs on the browser process's UI thread, the host loop's.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use cef::*;
use manifold_view_protocol::PermissionKind;

use crate::ask_handlers::media_kinds;

/// The first DevTools message id of an override, far above the passkey blocker's and the storage reads' ids
/// (`jar_cookies::pull_id`), which would need 2^28 pulls to reach it.
const ID_BASE: i32 = 1 << 30;

/// How long a grant waits for its overrides' reply before the request is continued without it. CEF has answered inside
/// the send so far; this only keeps a dropped reply from leaving the page's request pending for good.
const REPLY_DEADLINE: Duration = Duration::from_secs(2);

/// A grant whose overrides are out: the request is continued when the reply to `last`, its final message, arrives, or
/// at `due`. Generic over the callback only so the tests can hold one.
struct Waiting<C = MediaAccessCallback> {
    last: i32,
    due: Instant,
    callback: C,
    mask: u32,
}

thread_local! {
    /// The next override id, unique across the process's DevTools sessions so one list serves every browser.
    static NEXT: Cell<i32> = const { Cell::new(ID_BASE) };
    static WAITING: RefCell<Vec<Waiting>> = const { RefCell::new(Vec::new()) };
}

/// The Permissions API name of a kind that has an override: only the camera and the microphone are copied.
fn permission_name(kind: PermissionKind) -> Option<&'static str> {
    match kind {
        PermissionKind::Camera => Some("camera"),
        PermissionKind::Microphone => Some("microphone"),
        _ => None,
    }
}

/// The `Browser.setPermission` message setting `name` to `setting` for `origin`, under id `id`.
fn set_permission(id: i32, name: &str, setting: &str, origin: &str) -> String {
    let origin = serde_json::Value::from(origin);
    format!(
        r#"{{"id":{id},"method":"Browser.setPermission","params":{{"permission":{{"name":"{name}"}},"setting":"{setting}","origin":{origin}}}}}"#
    )
}

/// `url`'s origin as DevTools takes it (`http://127.0.0.1:8080`, no trailing slash); `None` for an opaque one.
fn origin_of(url: &str) -> Option<String> {
    let origin = url::Url::parse(url).ok()?.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// The messages setting `setting` for each of `kinds` on `url`'s origin, each with a fresh id; none for an opaque
/// origin or no kind with an override.
fn messages(url: &str, kinds: &[PermissionKind], setting: &str) -> Vec<(i32, String)> {
    let Some(origin) = origin_of(url) else { return Vec::new() };
    kinds
        .iter()
        .filter_map(|&k| permission_name(k))
        .map(|name| {
            let id = NEXT.with(|n| n.replace(n.get().wrapping_add(1).max(ID_BASE)));
            (id, set_permission(id, name, setting, &origin))
        })
        .collect()
}

/// Grants media `mask` to a request of the tab whose top page is `top`: the overrides go out first and the request is
/// continued at the reply to the last (`replied`), or without it after `REPLY_DEADLINE` (`expire`). The wait is
/// recorded before anything is sent, since CEF may answer inside `send_dev_tools_message` (it did for
/// `Browser.setPermission`, run `2026-12-19-k1-override-probe`). With no message to send, or the last refused, the
/// request is continued at once, at the risk of the abort the copy prevents.
pub fn grant(host: Option<&BrowserHost>, top: &str, mask: u32, callback: MediaAccessCallback) {
    let (Some(host), messages) = (host, messages(top, &media_kinds(mask).0, "granted")) else {
        return callback.cont(mask);
    };
    let Some(&(last, _)) = messages.last() else { return callback.cont(mask) };
    let due = Instant::now() + REPLY_DEADLINE;
    WAITING.with(|w| w.borrow_mut().push(Waiting { last, due, callback, mask }));
    let mut sent = false;
    for (_, message) in &messages {
        sent = host.send_dev_tools_message(Some(message.as_bytes())) != 0;
    }
    if !sent {
        finish(last);
    }
}

/// Sets `kinds` on `origin` back to ask (a `Revoke`); its replies are not waited on.
pub fn revoke(host: &BrowserHost, origin: &str, kinds: &[PermissionKind]) {
    for (_, message) in messages(origin, kinds, "prompt") {
        host.send_dev_tools_message(Some(message.as_bytes()));
    }
}

/// The DevTools reply to message `id`; `true` when it is an override's (`ID_BASE` and up), so the caller passes it to
/// nothing else. A grant waiting on it is continued whether the call succeeded or not: the user said yes.
pub fn replied(id: i32, success: bool) -> bool {
    if id < ID_BASE {
        return false;
    }
    if !success {
        eprintln!("media grant: DevTools override {id} failed");
    }
    finish(id);
    true
}

/// Continues the grant waiting on message `id`, if one is.
fn finish(id: i32) {
    let done = WAITING.with(|w| {
        let mut w = w.borrow_mut();
        w.iter().position(|g| g.last == id).map(|i| w.swap_remove(i))
    });
    if let Some(Waiting { callback, mask, .. }) = done {
        callback.cont(mask);
    }
}

/// Continues every grant whose reply is past `REPLY_DEADLINE` at `now`, and returns when the next one falls due, for
/// the host loop's wait. A reply arriving later finds nothing to continue.
pub fn expire(now: Instant) -> Option<Instant> {
    let due = WAITING.with(|w| take_due(&mut w.borrow_mut(), now));
    for Waiting { last, callback, mask, .. } in due {
        eprintln!("media grant: no reply to DevTools override {last} within {REPLY_DEADLINE:?}; continuing");
        callback.cont(mask);
    }
    WAITING.with(|w| w.borrow().iter().map(|g| g.due).min())
}

/// Removes and returns the grants due by `now`.
fn take_due<C>(waiting: &mut Vec<Waiting<C>>, now: Instant) -> Vec<Waiting<C>> {
    let (due, kept) = std::mem::take(waiting).into_iter().partition(|g| g.due <= now);
    *waiting = kept;
    due
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_permission_and_quotes_the_origin() {
        let m: serde_json::Value = serde_json::from_str(&set_permission(7, "camera", "granted", "https://a.test"))
            .expect("the message is JSON");
        assert_eq!(m["id"], 7);
        assert_eq!(m["method"], "Browser.setPermission");
        assert_eq!(m["params"]["permission"]["name"], "camera");
        assert_eq!(m["params"]["setting"], "granted");
        assert_eq!(m["params"]["origin"], "https://a.test");
    }

    #[test]
    fn an_origin_keeps_ip_hosts_and_ports_and_drops_the_path() {
        assert_eq!(origin_of("http://127.0.0.1:8080/capture?x").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(origin_of("https://[::1]/").as_deref(), Some("https://[::1]"));
        assert_eq!(origin_of("https://a.test:443/x").as_deref(), Some("https://a.test"));
        assert_eq!(origin_of("data:text/html,x"), None);
    }

    #[test]
    fn only_capture_kinds_have_an_override() {
        assert_eq!(permission_name(PermissionKind::Camera), Some("camera"));
        assert_eq!(permission_name(PermissionKind::Microphone), Some("microphone"));
        assert_eq!(permission_name(PermissionKind::Geolocation), None);
    }

    #[test]
    fn a_grant_past_its_deadline_is_taken_and_one_before_it_stays() {
        let t0 = Instant::now();
        let at = |last, due| Waiting { last, due, callback: (), mask: 0 };
        let mut waiting = vec![at(1, t0), at(2, t0 + REPLY_DEADLINE)];
        let due: Vec<i32> = take_due(&mut waiting, t0).iter().map(|g| g.last).collect();
        assert_eq!(due, [1]);
        assert_eq!(waiting.iter().map(|g| g.last).collect::<Vec<_>>(), [2]);
        assert!(take_due(&mut waiting, t0 + REPLY_DEADLINE - Duration::from_millis(1)).is_empty());
    }

    #[test]
    fn only_ids_from_the_base_are_overrides() {
        assert!(!replied(ID_BASE - 1, true));
        assert!(replied(ID_BASE, true));
    }
}
