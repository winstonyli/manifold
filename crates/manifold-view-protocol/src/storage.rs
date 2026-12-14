use serde::{Deserialize, Serialize};

/// One origin's web storage. The values are page data (session tokens among them): never log one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageBody {
    pub origin: String,
    /// `None`: leave localStorage as it is; an empty area under `replace: true`: clear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<StorageArea>,
    pub session: StorageArea,
}

/// One storage area's entries, `[[key, value], ...]`: raw page JSON, kept as the engine returned it and never decoded.
/// A value no Rust `String` holds (a lone UTF-16 surrogate, which lz-string's `compress` output can contain) rides the
/// wire and `storage_apply_script` unchanged, and JavaScript decodes it exactly. No `Debug`: it is page data.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StorageArea(Box<serde_json::value::RawValue>);

impl PartialEq for StorageArea {
    fn eq(&self, other: &Self) -> bool {
        self.0.get() == other.0.get()
    }
}

impl Eq for StorageArea {}

impl StorageArea {
    /// An area of these entries.
    pub fn of(entries: &[[&str; 2]]) -> StorageArea {
        StorageArea(serde_json::value::to_raw_value(entries).expect("a list of string pairs serializes"))
    }

    /// A DevTools `DOMStorage.getDOMStorageItems` result's entries; `None` when the text is not one, or its entries
    /// are no list.
    fn from_items(result: &str) -> Option<StorageArea> {
        #[derive(Deserialize)]
        struct Items {
            entries: Box<serde_json::value::RawValue>,
        }
        let entries = serde_json::from_str::<Items>(result).ok()?.entries;
        entries.get().starts_with('[').then_some(StorageArea(entries))
    }

    fn text(&self) -> &str {
        self.0.get()
    }
}

impl StorageBody {
    /// The size of the payload: the origin and both areas' entries as carried, in bytes. What a host logs for a pull's
    /// storage (sizes only, never a value).
    pub fn payload_bytes(&self) -> usize {
        self.origin.len() + self.local.as_ref().map_or(0, |l| l.text().len()) + self.session.text().len()
    }

    /// The origin and `payload_bytes`, what `pull_log_line` reports.
    pub fn sized(&self) -> (&str, usize) {
        (&self.origin, self.payload_bytes())
    }
}

/// The line a host logs for each `Pulled` it sends, the same for every engine: the cookie count, the storage's size
/// and origin (`StorageBody::sized`), and how long the pull took. Never a value.
pub fn pull_log_line(cookies: usize, storage: Option<(&str, usize)>, took: std::time::Duration) -> String {
    let storage = match storage {
        Some((origin, bytes)) => format!("storage {bytes} bytes from {origin}"),
        None => "no storage".to_owned(),
    };
    format!("jar: reported {cookies} cookies, {storage}, pull took {took:?}")
}

/// One pull's read of the top frame's web storage through DevTools (`DOMStorage.getDOMStorageItems`, plan D10), shared
/// by both hosts: a page can delete its own `localStorage` and `sessionStorage` globals, but not this read. Two calls,
/// one per area, each `offer`ed back as it answers.
pub struct StorageRead {
    origin: String,
    /// Each area's reply once it came: `None` inside for a failed call.
    local: Option<Option<String>>,
    session: Option<Option<String>>,
}

impl StorageRead {
    /// The read for a top frame at `url`, as its engine reports it (canonical, so no parser is needed here). Only
    /// `http` and `https` have a storage origin to carry (D10); any other page has none. The origin is serialized as
    /// `location.origin` gives it, since the seed's apply compares the two: lowercase scheme and host, and the port
    /// only when it is not the scheme's default.
    pub fn for_url(url: &str) -> Option<StorageRead> {
        let (scheme, rest) = url.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "http" => "80",
            "https" => "443",
            _ => return None,
        };
        let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h).to_ascii_lowercase();
        let (host, port) = match host_port.rfind(':') {
            Some(i) if !host_port[i..].contains(']') => (&host_port[..i], Some(&host_port[i + 1..])),
            _ => (host_port.as_str(), None),
        };
        if host.is_empty() {
            return None;
        }
        let origin = match port {
            Some(port) if port != default_port && !port.is_empty() => format!("{scheme}://{host}:{port}"),
            _ => format!("{scheme}://{host}"),
        };
        Some(StorageRead { origin, local: None, session: None })
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The `DOMStorage.getDOMStorageItems` parameters for one area.
    pub fn params(&self, local: bool) -> String {
        serde_json::json!({"storageId": {"securityOrigin": self.origin, "isLocalStorage": local}}).to_string()
    }

    /// One area's reply: the call's result text, `None` for a failed call.
    pub fn offer(&mut self, local: bool, reply: Option<&str>) {
        let slot = if local { &mut self.local } else { &mut self.session };
        *slot = Some(reply.map(str::to_owned));
    }

    /// `None` while an area has not answered; `Some(None)` once either failed or is unreadable; the storage once both
    /// read.
    pub fn done(&self) -> Option<Option<StorageBody>> {
        let parse = |reply: &Option<String>| StorageArea::from_items(reply.as_deref()?);
        let failed = |half: &Option<Option<String>>| half.as_ref().is_some_and(|r| parse(r).is_none());
        if failed(&self.local) || failed(&self.session) {
            return Some(None);
        }
        let (local, session) = (parse(self.local.as_ref()?)?, parse(self.session.as_ref()?)?);
        Some(Some(StorageBody { origin: self.origin.clone(), local: Some(local), session }))
    }
}

/// The script a host runs at the creation of a seeded tab's first real document, before the site's own scripts (plan
/// D5): it writes `body`'s storage, and only in a top frame of `body`'s origin. `sessionStorage` gets `session`; when
/// `local` is `Some`, `localStorage` is cleared and set to it (the app sends `local` only when it may be written).
/// Values enter only as JSON string literals, and each write is in its own `try`, so one refused write (a quota, a
/// blocked area) leaves the rest.
pub fn storage_apply_script(body: &StorageBody) -> String {
    let lit = |s: &str| serde_json::to_string(s).unwrap_or_default();
    // The entries are JSON text, and JSON is a JavaScript expression: they enter the script as a literal, never as
    // code.
    let writes = |area: &str, entries: &StorageArea| {
        format!("for (const e of {}) {{ try {{ {area}.setItem(e[0], e[1]) }} catch (x) {{}} }}", entries.text())
    };
    let mut lines = Vec::new();
    if let Some(local) = &body.local {
        lines.push("try { localStorage.clear() } catch (x) {}".to_owned());
        lines.push(writes("localStorage", local));
    }
    lines.push(writes("sessionStorage", &body.session));
    format!(
        "(() => {{ if (window !== window.top || location.origin !== {}) return; {} }})();",
        lit(&body.origin),
        lines.join(" ")
    )
}

#[cfg(test)]
mod tests;
