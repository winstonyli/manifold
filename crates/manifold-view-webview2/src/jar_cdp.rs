//! Conversions between manifold's jar file and the DevTools `Network` cookie shapes.

use manifold_view_protocol::{PulledBody, SeedBody, ViewToHost};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::core::HSTRING;

/// The `Network.setCookies` cookie list from neutral cookies. A cookie without a name or domain is left out: one
/// cookie CDP cannot build may fail the whole `setCookies` call.
pub fn cdp_cookies_from_jar(list: &[Value]) -> Vec<Value> {
    let usable = |c: &Value| {
        c["name"].as_str().is_some_and(|s| !s.is_empty())
            && c["domain"].as_str().is_some_and(|s| !s.trim_start_matches('.').is_empty())
    };
    list.iter()
        .filter(|c| usable(c))
        .map(|c| {
            let mut o = json!({
                "name": c["name"], "value": c["value"], "domain": c["domain"], "path": c["path"],
                "secure": c["secure"], "httpOnly": c["http_only"],
            });
            if let Some(s @ ("Strict" | "Lax" | "None")) = c["same_site"].as_str() {
                o["sameSite"] = s.into();
            }
            if !c["expires"].is_null() {
                o["expires"] = c["expires"].clone();
            }
            o
        })
        .collect()
}

/// `Network.setCookies` params for `cookies`.
pub fn set_cookies_params(cookies: &[Value]) -> String {
    json!({ "cookies": cookies }).to_string()
}

/// The `Pulled` body (`PulledBody` of `jar::Cookie`-shaped cookies, no storage yet) from a `Network.getAllCookies`
/// result. `None` when the result has no `cookies` array (an error object, say): that is no read at all, and must not
/// be reported as an empty jar.
pub fn jar_from_cdp(result: &Value) -> Option<String> {
    let neutral: Vec<Value> = result["cookies"]
        .as_array()?
        .iter()
        .map(|c| {
            json!({
                "name": c["name"], "value": c["value"], "domain": c["domain"], "path": c["path"],
                "expires": if c["session"].as_bool() == Some(true) { Value::Null } else { c["expires"].clone() },
                "secure": c["secure"], "http_only": c["httpOnly"],
                "same_site": c["sameSite"].as_str().unwrap_or("Unspecified"),
            })
        })
        .collect();
    serde_json::to_string(&PulledBody { cookies: neutral, storage: None }).ok()
}

/// The DevTools calls a seed makes, in order. `replace` clears the profile's cookies first, even with nothing to set
/// (a cleared generation must not keep stale cookies); without it the profile's cookies are read first so that only
/// the ones it lacks are set (`missing_from`).
pub fn seed_plan<C>(body: &SeedBody<C>) -> Vec<&'static str> {
    let first = if body.replace { "Network.clearBrowserCookies" } else { "Network.getAllCookies" };
    match (body.replace, body.cookies.is_empty()) {
        (true, true) => vec![first],
        (false, true) => vec![],
        (_, false) => vec![first, "Network.setCookies"],
    }
}

/// The cookies of `jar` whose `(name, domain, path)` the profile's `Network.getAllCookies` result `live` lacks.
pub fn missing_from(jar: &[Value], live: &Value) -> Vec<Value> {
    let key = |c: &Value| (c["name"].clone(), c["domain"].clone(), c["path"].clone());
    let have: Vec<_> = live["cookies"].as_array().map(|l| l.iter().map(key).collect()).unwrap_or_default();
    jar.iter().filter(|c| !have.contains(&key(c))).cloned().collect()
}

/// How a host's wait for the seed ended.
#[derive(Debug, Clone, Copy)]
pub enum SeedOutcome {
    Applied,
    TimedOut,
    Failed,
}

/// Ends a seed wait, however it ended: sends `Seeded`, so a tab waiting for this profile never waits on a silent host.
pub fn seed_done(outcome: SeedOutcome, mut send: impl FnMut(ViewToHost)) {
    if !matches!(outcome, SeedOutcome::Applied) {
        eprintln!("jar: seed wait ended: {outcome:?}");
    }
    send(ViewToHost::Seeded);
}

/// Seeds the profile from a `SeedBody` of neutral cookies, following `seed_plan`; every call is awaited.
/// Either mode's profile is the jar's own (`Mode`). Never logs cookie values.
pub fn seed_cookies(webview: &ICoreWebView2, seed_json: &str) -> SeedOutcome {
    use SeedOutcome::{Applied, Failed};
    let Ok(raw) = serde_json::from_str::<SeedBody<serde_json::Value>>(seed_json) else {
        eprintln!("jar: unreadable seed");
        return Failed;
    };
    let mut body = SeedBody { replace: raw.replace, cookies: cdp_cookies_from_jar(&raw.cookies), storage: raw.storage };
    for step in seed_plan(&body) {
        match step {
            "Network.clearBrowserCookies" if cdp_call(webview, step, "{}").is_none() => {
                eprintln!("jar: clearing cookies failed; not seeding");
                return Failed;
            }
            "Network.getAllCookies" => {
                let live = cdp_call(webview, step, "{}").and_then(|r| serde_json::from_str(&r).ok());
                let Some(live) = live else {
                    eprintln!("jar: Network.getAllCookies failed; not seeding");
                    return Failed;
                };
                body.cookies = missing_from(&body.cookies, &live);
            }
            "Network.setCookies" => set_all(webview, &body.cookies),
            _ => {}
        }
    }
    eprintln!("jar: seeded {} cookies (replace {})", body.cookies.len(), body.replace);
    Applied
}

/// Sets `cookies`. One cookie CDP rejects may fail the whole batch, so a failed batch is set one at a time and the
/// rest still go in.
fn set_all(webview: &ICoreWebView2, cookies: &[serde_json::Value]) {
    if cookies.is_empty() || set_cookies(webview, cookies) {
        return;
    }
    let ok = cookies.iter().filter(|c| set_cookies(webview, std::slice::from_ref(c))).count();
    eprintln!("jar: batch seed failed; seeded {ok} of {} one at a time", cookies.len());
}

/// `Network.setCookies` with `cookies`, awaited. Whether it succeeded. Logs nothing (the params hold cookie values;
/// the caller logs counts).
fn set_cookies(webview: &ICoreWebView2, cookies: &[serde_json::Value]) -> bool {
    cdp_call(webview, "Network.setCookies", &set_cookies_params(cookies)).is_some()
}

/// Calls DevTools `method` with `params` and waits for it: its result JSON, or `None` when it failed.
fn cdp_call(webview: &ICoreWebView2, method: &str, params: &str) -> Option<String> {
    let (webview, method, params) = (webview.clone(), HSTRING::from(method), HSTRING::from(params));
    let out = Rc::new(RefCell::new(None));
    let done = out.clone();
    let res = CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            webview.CallDevToolsProtocolMethod(&method, &params, &handler).map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error_code, result| {
            if error_code.is_ok() {
                *done.borrow_mut() = Some(result.to_string());
            }
            Ok(())
        }),
    );
    res.ok().and_then(|_| out.take())
}

/// Answers to `Pull`, in the order their reads completed, each with the `last` its own request carried.
#[derive(Default)]
pub struct PullReplies(std::collections::VecDeque<(bool, String)>);

impl PullReplies {
    /// One read done: `json` is `None` when it failed, which answers nothing.
    pub fn complete(&mut self, last: bool, json: Option<String>) {
        if let Some(json) = json {
            self.0.push_back((last, json));
        }
    }

    /// The replies to send now, oldest first.
    pub fn drain(&mut self) -> impl Iterator<Item = ViewToHost> + '_ {
        self.0.drain(..).map(|(last, json)| ViewToHost::Pulled { last, json })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_jar_becomes_cdp_set_cookies_params() {
        let jar = r#"[{"name":"sid","value":"1","domain":"a.com","path":"/","expires":4102444800.0,"secure":true,"http_only":true,"same_site":"Lax"},
                      {"name":"s","value":"2","domain":"a.com","path":"/","expires":null,"secure":false,"http_only":false,"same_site":"Unspecified"}]"#;
        let jar: Vec<Value> = serde_json::from_str(jar).unwrap();
        let p: Value = serde_json::from_str(&set_cookies_params(&cdp_cookies_from_jar(&jar))).unwrap();
        assert_eq!(p["cookies"][0]["httpOnly"], true);
        assert_eq!(p["cookies"][0]["sameSite"], "Lax");
        assert_eq!(p["cookies"][0]["expires"], 4102444800.0);
        assert!(p["cookies"][1].get("expires").is_none(), "a session cookie has no expiry");
        assert!(p["cookies"][1].get("sameSite").is_none(), "Unspecified is left to the engine");
    }

    #[test]
    fn cdp_cookies_become_neutral_json() {
        let r = json!({"cookies":[{"name":"sid","value":"1","domain":".a.com","path":"/","session":false,"expires":99.0,
                                   "secure":true,"httpOnly":true,"sameSite":"Strict"},
                                  {"name":"t","value":"2","domain":"b.com","path":"/","session":true,"expires":-1,"secure":false,"httpOnly":false}]});
        let out: serde_json::Value = serde_json::from_str(&jar_from_cdp(&r).unwrap()).unwrap();
        let out = &out["cookies"];
        assert_eq!(out[0]["http_only"], true);
        assert_eq!(out[0]["same_site"], "Strict");
        assert_eq!(out[1]["expires"], serde_json::Value::Null);
        assert_eq!(out[1]["same_site"], "Unspecified");
    }

    #[test]
    fn a_non_cookie_entry_seeds_nothing() {
        assert!(cdp_cookies_from_jar(&[json!("garbage")]).is_empty());
    }

    #[test]
    fn a_cookie_without_a_name_or_domain_is_left_out_of_the_batch() {
        let jar = r#"[{"name":"","value":"1","domain":"a.com","path":"/"},{"name":"x","value":"1","domain":".","path":"/"},
                      {"name":"y","value":"1","path":"/"},{"name":"ok","value":"1","domain":"a.com","path":"/"}]"#;
        let list = cdp_cookies_from_jar(&serde_json::from_str::<Vec<Value>>(jar).unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["name"], "ok");
    }

    #[test]
    fn an_error_or_odd_result_is_no_read_not_an_empty_jar() {
        assert_eq!(jar_from_cdp(&json!({"code": -32601, "message": "not found"})), None);
        assert_eq!(jar_from_cdp(&json!({"cookies": null})), None);
        assert_eq!(jar_from_cdp(&json!({"cookies": []})).as_deref(), Some(r#"{"cookies":[]}"#), "a real empty store");
    }

    #[test]
    fn missing_from_keeps_only_cookies_the_profile_lacks() {
        let jar = [
            json!({"name":"a","value":"1","domain":"x","path":"/"}),
            json!({"name":"b","value":"2","domain":"x","path":"/"}),
            json!({"name":"a","value":"3","domain":"x","path":"/sub"}),
        ];
        let live = json!({"cookies":[{"name":"a","domain":"x","path":"/","value":"other"}]});
        let kept = missing_from(&jar, &live);
        let names: Vec<_> = kept.iter().map(|c| (c["name"].as_str().unwrap(), c["path"].as_str().unwrap())).collect();
        assert_eq!(names, [("b", "/"), ("a", "/sub")], "same name on another path is another cookie");
    }

    #[test]
    fn seed_plan_clears_on_replace_even_when_empty() {
        let body = |replace, cookies: Vec<Value>| SeedBody { replace, cookies, storage: None };
        assert_eq!(seed_plan(&body(true, vec![])), ["Network.clearBrowserCookies"]);
        let one = vec![json!({"name":"a","domain":"x","path":"/"})];
        assert_eq!(seed_plan(&body(true, one.clone())), ["Network.clearBrowserCookies", "Network.setCookies"]);
        assert_eq!(seed_plan(&body(false, one)), ["Network.getAllCookies", "Network.setCookies"]);
        assert!(seed_plan(&body(false, vec![])).is_empty(), "nothing to add, nothing to read");
    }

    #[test]
    fn seed_done_sends_seeded_on_applied_timeout_and_failure() {
        for outcome in [SeedOutcome::Applied, SeedOutcome::TimedOut, SeedOutcome::Failed] {
            let mut sent = Vec::new();
            seed_done(outcome, |m| sent.push(m));
            assert!(matches!(sent[..], [ViewToHost::Seeded]), "{outcome:?}");
        }
    }

    #[test]
    fn pull_reply_echoes_last() {
        let mut replies = PullReplies::default();
        // `Pull { last: false }` then `Pull { last: true }`, both in flight; their completions arrive in order.
        replies.complete(false, Some("stale".into()));
        replies.complete(true, Some("fresh".into()));
        // A failed read answers nothing.
        replies.complete(true, None);
        let sent: Vec<_> = replies
            .drain()
            .map(|m| match m {
                ViewToHost::Pulled { last, json } => (last, json),
                _ => panic!("not Pulled"),
            })
            .collect();
        assert_eq!(sent, [(false, "stale".to_owned()), (true, "fresh".to_owned())]);
        assert_eq!(replies.drain().count(), 0);
    }
}
