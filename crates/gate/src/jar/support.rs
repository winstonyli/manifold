//! The cookie server and the jar-file readers `gate jar` checks with.

use super::*;

/// One request the cookie server saw.
#[derive(Clone)]
pub(super) struct Req {
    pub(super) engine: String,
    pub(super) path: String,
    pub(super) auth: bool,
    pub(super) user: Option<String>,
    pub(super) names: String,
}

impl Req {
    pub(super) fn user_field(&self) -> String {
        format!("user={}", self.user.as_deref().unwrap_or("-"))
    }
}

pub(super) type Log = Arc<Mutex<Vec<Req>>>;

pub(super) fn header<'a>(head: &'a str, name: &str) -> &'a str {
    head.lines()
        .skip(1)
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then_some(v.trim())
        })
        .unwrap_or("")
}

/// The probe user whose session cookie `cookie` carries (`PROBE-SESSION-<user>`, `default` for none).
pub(super) fn user_of(cookie: &str) -> Option<String> {
    cookie.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        let rest = value.strip_prefix("PROBE-SESSION")?;
        (name == "sid").then(|| rest.strip_prefix('-').filter(|r| !r.is_empty()).unwrap_or("default").to_owned())
    })
}

/// `/login` sets an HttpOnly session cookie, a SameSite=Strict one and a `__Host-` one (Secure; browsers accept it over
/// http only on localhost names, if at all). `/login?u=X` signs in probe user X (`sid=PROBE-SESSION-X`); `/whoami`
/// answers `AUTH <user>` or `ANON` by whether a session cookie arrived. `/ls?k=v` stores `localStorage.k = v` and
/// `/ls?k` stores nothing; either then shows `localStorage.k` and reports it by fetching `/lsr?k=<value>` (`none` if
/// unset). A login whose query has `samesite=none` sets the session cookie `SameSite=None; Secure` (Chromium takes
/// Secure over http on localhost names), as an identity provider does; `/rp?h=<host>` loads `http://<host>:<this port>/renew` in a hidden
/// iframe, the renew request an identity provider's script makes from another site. `/login?session` sets the session
/// cookie with no `Max-Age`. `/ss` is `SS_PAGE`; `/hop` serves it on its first load and answers every later one with a
/// 302 to `jar2.localhost/ss` (same port, and the query's keys without their values, so the page there reads and
/// stores nothing), so a reload lands on another origin.
pub(super) fn cookie_server(log: Log) -> io::Result<http::Server> {
    let hopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    http::Server::start_head(Arc::new(move |line: &str, head: &str| {
        let target = line.split(' ').nth(1).unwrap_or("");
        let path = target.split_once('?').map_or(target, |(p, _)| p);
        let ua = header(head, "user-agent");
        let engine = if ua.contains("Chrome") && !ua.contains("Edg/") { "cef" } else { "webview2" };
        let cookie = header(head, "cookie");
        let user = user_of(cookie);
        let mut names: Vec<&str> = cookie.split(';').filter_map(|p| p.split_once('=')).map(|(k, _)| k.trim()).collect();
        names.sort_unstable();
        let names = if names.is_empty() { "-".to_owned() } else { names.join(",") };
        log.lock().unwrap_or_else(PoisonError::into_inner).push(Req {
            engine: engine.to_owned(),
            path: target.to_owned(),
            auth: user.is_some(),
            user: user.clone(),
            names,
        });
        let mut headers: Vec<(&str, String)> = vec![("Cache-Control", "no-store".to_owned())];
        let body = if path.starts_with("/login") {
            let sid = match query_param(url_query(target), "u", true).filter(|u| !u.is_empty()) {
                Some(u) => format!("sid=PROBE-SESSION-{u}"),
                None => "sid=PROBE-SESSION".to_owned(),
            };
            let same = if url_query(target).contains("samesite=none") { "None; Secure" } else { "Lax" };
            // `session` leaves the sid with no `Max-Age`: a session cookie, which only a live process or a jar seed
            // carries.
            let age = if url_query(target).split('&').any(|p| p == "session") { "" } else { "; Max-Age=3600" };
            headers.push(("Set-Cookie", format!("{sid}; Path=/; HttpOnly; SameSite={same}{age}")));
            headers.push(("Set-Cookie", "pref=dark; Path=/; SameSite=Strict; Max-Age=3600".to_owned()));
            headers
                .push(("Set-Cookie", "__Host-hp=1; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=3600".to_owned()));
            "logged in".to_owned()
        } else if path.starts_with("/whoami") {
            user.map_or("ANON".to_owned(), |u| format!("AUTH {u}"))
        } else if path == "/ls" {
            LS_PAGE.to_owned()
        } else if path == "/ss" || path == "/hop" {
            SS_PAGE.to_owned()
        } else if path == "/rp" {
            RP_PAGE.to_owned()
        } else {
            String::new()
        };
        if path == "/hop" && hopped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let port = header(head, "host").rsplit_once(':').map_or("80", |(_, p)| p);
            let keys =
                |q: &str| q.split('&').map(|p| p.split_once('=').map_or(p, |(k, _)| k)).collect::<Vec<_>>().join("&");
            let query = target.split_once('?').map_or(String::new(), |(_, q)| format!("?{}", keys(q)));
            headers.push(("Location", format!("http://jar2.localhost:{port}/ss{query}")));
            let extra: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            return response("302 Found", &extra, "text/html", b"");
        }
        let extra: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        response("200 OK", &extra, "text/html", body.as_bytes())
    }))
}

/// `/ls`: stores and reports a `localStorage` key (`cookie_server`).
const LS_PAGE: &str = "<body><script>\
var q = location.search.slice(1), i = q.indexOf('='), k = i < 0 ? q : q.slice(0, i);\
if (i >= 0) localStorage.setItem(k, q.slice(i + 1));\
var v = localStorage.getItem(k); v = v === null ? 'none' : v;\
document.body.textContent = k + '=' + v;\
fetch('/lsr?' + k + '=' + v);\
</script></body>";

/// `/ss`: a `sessionStorage` key and a `localStorage` key, the first and second query parameters. `/ss?k=v&l=w` stores
/// `sessionStorage.k = v` and `localStorage.l = w` (`l=-` removes `l`; a value `~` stores U+D800 then `x`, a lone
/// UTF-16 surrogate, and every surrogate is reported as `U` and its hex code); `/ss?k&l` stores nothing. Either then
/// shows both and reports them by fetching `/ssr?k=<value>&l=<value>` (`none` if unset), and links to the same read on
/// the other of `jar.localhost` and `jar2.localhost` (`#other`). With `&gone` it then deletes `window.localStorage` and
/// `window.sessionStorage`, as Discord does once loaded (plan D10), so only a DevTools read sees the storage.
const SS_PAGE: &str = "<body><script>var p = location.search.slice(1).split('&'), kv = function (s) { var i = s.indexOf('='); return i < 0 ? [s] : [s.slice(0, i), s.slice(i + 1)]; };var u = function (v) { return v === '~' ? '\\ud800x' : v; }, esc = function (v) { return v.replace(/[\\ud800-\\udfff]/g, function (c) { return 'U' + c.charCodeAt(0).toString(16); }); };var s = kv(p[0] || 'k'), l = kv(p[1] || 'l');if (s.length > 1) sessionStorage.setItem(s[0], u(s[1]));if (l.length > 1) { if (l[1] === '-') localStorage.removeItem(l[0]); else localStorage.setItem(l[0], u(l[1])); }var sv = sessionStorage.getItem(s[0]), lv = localStorage.getItem(l[0]); sv = sv === null ? 'none' : esc(sv); lv = lv === null ? 'none' : esc(lv);document.body.textContent = s[0] + '=' + sv + ' ' + l[0] + '=' + lv;var a = document.createElement('a'); a.id = 'other'; a.textContent = 'other';a.href = 'http://' + (location.hostname === 'jar.localhost' ? 'jar2.localhost' : 'jar.localhost') + ':' + location.port + '/ss?' + s[0] + '&' + l[0];document.body.appendChild(a);fetch('/ssr?' + s[0] + '=' + sv + '&' + l[0] + '=' + lv);if (p.indexOf('gone') >= 0) { delete window.localStorage; delete window.sessionStorage; }</script></body>";

/// `/rp`: a relying party's page renewing in a hidden iframe on the host its `h` names (`cookie_server`).
const RP_PAGE: &str = "<body><script>var f = document.createElement('iframe'); f.style.display = 'none';f.src = 'http://' + new URLSearchParams(location.search).get('h') + ':' + location.port + '/renew';document.body.appendChild(f);</script></body>";

/// DPAPI `CryptUnprotectData` (current user), as the app's jar file uses it.
pub(super) fn dpapi_unprotect(data: &[u8]) -> io::Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    #[allow(unsafe_code, reason = "DPAPI has no safe wrapper here; the blobs outlive the call and the output is freed")]
    // SAFETY: `input` points at `data`, which outlives the call; `out` is filled by the call and freed with
    // `LocalFree`.
    unsafe {
        if CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        ) == 0
        {
            return Err(io::Error::other("DPAPI unprotect failed"));
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }
}

/// The jar file's cookies; an error when it is missing, unreadable or not MJR1-protected.
pub(super) fn load_jar(path: &Path) -> io::Result<Vec<Value>> {
    let raw = fs::read(path)?;
    let blob = raw
        .strip_prefix(b"MJR1")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "NOT PROTECTED (no MJR1 header)"))?;
    let doc: Value = serde_json::from_slice(&dpapi_unprotect(blob)?).map_err(io::Error::other)?;
    Ok(match doc {
        Value::Array(a) => a,
        other => other["cookies"].as_array().cloned().unwrap_or_default(),
    })
}

/// The probe user whose sid the jar holds (`none` without one); never a cookie value.
pub(super) fn jar_user(path: &Path) -> String {
    let cookies = match load_jar(path) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return "none(no file)".to_owned(),
        Err(_) => return "unreadable".to_owned(),
    };
    let sids: Vec<&str> = cookies.iter().filter(|c| c["name"] == "sid").filter_map(|c| c["value"].as_str()).collect();
    let users: Vec<String> = sids
        .iter()
        .filter_map(|v| v.strip_prefix("PROBE-SESSION"))
        .map(|r| r.strip_prefix('-').filter(|r| !r.is_empty()).unwrap_or("default").to_owned())
        .collect();
    if !users.is_empty() {
        users.join(",")
    } else if sids.is_empty() {
        "none".to_owned()
    } else {
        "other".to_owned()
    }
}

/// The `jar:` lines the view hosts logged to `%TEMP%/manifold-<tab id>-<manifold pid>.log` since `since`
/// (process_manager:: per_tab_log_path), as (count, line) sorted by line.
pub(super) fn host_jar_lines(since: SystemTime) -> Vec<(usize, String)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let fresh = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= since);
        if name.starts_with("manifold-") && name.ends_with(".log") && fresh {
            let text = String::from_utf8_lossy(&fs::read(entry.path()).unwrap_or_default()).into_owned();
            for line in text.lines().filter(|l| l.starts_with("jar:")) {
                *counts.entry(line.chars().take(200).collect()).or_default() += 1;
            }
        }
    }
    counts.into_iter().map(|(l, n)| (n, l)).collect()
}

/// The `manifold_N` profile names in WebView2's Local State, sorted; `None` if unreadable.
pub(super) fn profile_names(local_state: &Path) -> Option<Vec<String>> {
    let doc: Value = serde_json::from_slice(&fs::read(local_state).ok()?).ok()?;
    let mut names: Vec<String> = doc["profile"]["info_cache"]
        .as_object()?
        .keys()
        .map(|k| k.strip_prefix("WV2Profile_").unwrap_or(k))
        .filter(|k| k.strip_prefix("manifold_").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .map(str::to_owned)
        .collect();
    names.sort();
    Some(names)
}
