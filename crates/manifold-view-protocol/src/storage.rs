use crate::host_env::DEEP_READ_WAIT;
use serde::{Deserialize, Serialize};

/// One origin's web storage. The values are page data (session tokens among them): never log one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageBody {
    pub origin: String,
    /// `None`: leave localStorage as it is; an empty area under `replace: true`: clear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<StorageArea>,
    pub session: StorageArea,
    /// The origin's IndexedDB, carried by a deep pull (`StorageRead::start(true)`); `None` only means it was not
    /// asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed: Option<IdbDump>,
}

/// What `idb_read.js` returned: the databases it carried and the names it left, both page data (never logged, no
/// `Debug`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdbDump {
    /// `[{name, version, stores}, ...]`, raw page JSON in the scripts' tagged encoding, compared by text.
    pub dbs: StorageArea,
    /// The databases not carried (blocked, too big, unreadable), by name.
    pub left: Vec<String>,
    /// The read failed or had not answered: nothing is known about what stayed behind.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unread: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

impl IdbDump {
    /// The dump of a read that failed or had not answered.
    fn unread() -> IdbDump {
        IdbDump { dbs: StorageArea::of(&[]), left: Vec::new(), unread: true }
    }

    /// The carried databases' names, for a toast. A name no Rust string holds (a lone surrogate) shows as its escaped
    /// JSON text.
    fn carried_names(&self) -> Vec<String> {
        #[derive(Deserialize)]
        struct Named<'a> {
            #[serde(borrow, default)]
            name: Option<&'a serde_json::value::RawValue>,
        }
        let dbs: Vec<Named> = serde_json::from_str(self.dbs.text()).unwrap_or_default();
        let unquote = |raw: &str| raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(raw).to_owned();
        let decode = |raw: &str| serde_json::from_str(raw).unwrap_or_else(|_| unquote(raw));
        dbs.iter().filter_map(|db| db.name).map(|name| decode(name.get())).collect()
    }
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

    /// The entries as one raw JSON list; `None` when the text is not a list.
    fn from_raw(entries: Box<serde_json::value::RawValue>) -> Option<StorageArea> {
        entries.get().starts_with('[').then_some(StorageArea(entries))
    }

    fn text(&self) -> &str {
        self.0.get()
    }
}

impl StorageBody {
    /// The body of a swap whose storage was never read: it writes nothing where it lands, and `left_toast` says so.
    pub fn unread(origin: String) -> StorageBody {
        StorageBody { origin, local: None, session: StorageArea::of(&[]), indexed: Some(IdbDump::unread()) }
    }

    /// Marks the IndexedDB as unread when no deep read reported it.
    pub fn require_indexed(&mut self) {
        self.indexed.get_or_insert_with(IdbDump::unread);
    }

    /// The size of the payload: the origin and both areas' entries as carried, in bytes. What a host logs for a pull's
    /// storage (sizes only, never a value).
    pub fn payload_bytes(&self) -> usize {
        self.origin.len()
            + self.local.as_ref().map_or(0, |l| l.text().len())
            + self.session.text().len()
            + self.indexed.as_ref().map_or(0, |i| i.dbs.text().len())
    }

    /// Clears `local` and `indexed`, the parts of a carry that are only ever written to a site's own storage.
    pub fn drop_kept(&mut self) {
        self.local = None;
        self.indexed = None;
    }

    /// What to tell the user once a deep read's carry lands: the databases that stayed on `engine`, or that none could
    /// be read, nor the web storage either (`unread`). Those the read left, and also those it carried unless the
    /// landing `written` them. `None` when all rode.
    pub fn left_toast(&self, engine: &str, written: bool) -> Option<String> {
        let indexed = self.indexed.as_ref()?;
        let host = self.origin.split_once("://").map_or(self.origin.as_str(), |(_, host)| host);
        let mut names = if written { Vec::new() } else { indexed.carried_names() };
        names.extend(indexed.left.iter().cloned());
        if !names.is_empty() {
            Some(format!("Offline data for {host} stayed on {engine}: {}", toast_names(&names)))
        } else if indexed.unread && self.local.is_none() {
            Some(format!("Saved data for {host} could not be read before the switch; any it had stayed on {engine}"))
        } else if indexed.unread {
            Some(format!("Offline data for {host} could not be read before the switch and stayed on {engine}"))
        } else {
            None
        }
    }

    /// The origin and `payload_bytes`, what `pull_log_line` reports.
    pub fn sized(&self) -> (&str, usize) {
        (&self.origin, self.payload_bytes())
    }
}

/// Page-chosen database names as the app's chrome shows them: control characters as spaces, each cut to 40
/// characters, at most three named, the rest counted, so a page cannot fill a toast with text of its choosing.
fn toast_names(names: &[String]) -> String {
    const SHOWN: usize = 3;
    const CHARS: usize = 40;
    let cut = |n: &String| {
        let shown = n.chars().take(CHARS).map(|c| if c.is_control() { ' ' } else { c });
        let more = n.chars().nth(CHARS).is_some();
        shown.chain(more.then_some('…')).collect::<String>()
    };
    let shown: Vec<String> = names.iter().take(SHOWN).map(cut).collect();
    match names.len().saturating_sub(SHOWN) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// What a pull's log line says of a pull that asked for no storage read.
pub const NO_READ: &str = "no read was asked";

/// The line a host logs for each `Pulled` it sends: the cookie count, and `gave_up` when that count is the
/// empty-store answer of a cookie read that never called back (CEF's `EMPTY_PULL_TIMEOUT`); the storage's size and
/// origin (`StorageBody::sized`), or why there is none (`StorageRead::why_empty`, `NO_READ`); and how long the pull
/// took. Never a value.
pub fn pull_log_line(
    cookies: usize,
    gave_up: bool,
    storage: Result<(&str, usize), &str>,
    took: std::time::Duration,
) -> String {
    let given_up = if gave_up { " (no cookie callback came; an empty store)" } else { "" };
    let storage = match storage {
        Ok((origin, bytes)) => format!("storage {bytes} bytes from {origin}"),
        Err(why) => format!("no storage ({why})"),
    };
    format!("jar: reported {cookies} cookies{given_up}, {storage}, pull took {took:?}")
}

/// The page-side read: one function expression, spliced as `(<js>)()` into a `Runtime.evaluate`.
const STORAGE_READ_JS: &str = include_str!("storage_read.js");

/// The page-side IndexedDB read of a deep pull: an async function expression of (budget, total ms).
const IDB_READ_JS: &str = include_str!("idb_read.js");

/// The page-side IndexedDB write: a function expression of the carried `dbs`.
const IDB_WRITE_JS: &str = include_str!("idb_write.js");

/// The most tagged-JSON length one origin's carried databases may add up to (`idb_read.js`'s estimate).
const IDB_BUDGET: usize = 1_048_576;

/// How long `idb_read.js` runs before it returns what it has, in ms.
const IDB_READ_TOTAL: u32 = 1_200;

/// How long past `IDB_READ_TOTAL` `idb_read.js` waits for the carried databases' Blobs to be read, in ms.
const IDB_BLOB_GRACE: u32 = 300;

/// What the host's wait leaves for the three setup round trips (frame tree, world, web storage) and the reply, in ms.
const IDB_SETUP_MARGIN: u32 = 500;

const _: () = assert!(
    (IDB_READ_TOTAL + IDB_BLOB_GRACE + IDB_SETUP_MARGIN) as u128 <= DEEP_READ_WAIT.as_millis(),
    "the read, its Blob grace and the setup margin fit inside the host's wait"
);

/// One DevTools call of a `StorageRead`.
pub struct ReadCall {
    /// The call's index, 0 from `StorageRead::start`.
    pub step: u8,
    pub method: &'static str,
    pub params: String,
}

/// One pull's read of the top frame's web storage through DevTools, shared by both hosts: a page can delete its own
/// `localStorage` and `sessionStorage` globals, and can clobber what a script in its own world sees, but not an
/// isolated world's. Three calls (four when deep), each `offer`ed back as it answers: the frame tree, an isolated world
/// in the main frame, and an evaluate of `storage_read.js` in it. A deep read adds a fourth, `idb_read.js` with
/// `awaitPromise`.
pub struct StorageRead {
    deep: bool,
    step: u8,
    frame: String,
    context: i64,
    finished: bool,
    body: Option<StorageBody>,
}

impl StorageRead {
    /// A read and its first call. A `deep` read also reads IndexedDB, once the web storage is in.
    pub fn start(deep: bool) -> (StorageRead, ReadCall) {
        let read = StorageRead { deep, step: 0, frame: String::new(), context: 0, finished: false, body: None };
        (read, ReadCall { step: 0, method: "Page.getFrameTree", params: "{}".to_owned() })
    }

    /// Step `step`'s reply: the call's result text, `None` for a failed call. The next call, or `None` once the read
    /// is finished (a reply after that changes nothing).
    pub fn offer(&mut self, reply: Option<&str>) -> Option<ReadCall> {
        if self.finished {
            return None;
        }
        let next = reply.and_then(|reply| self.advance(reply));
        self.finished = next.is_none();
        next
    }

    /// The next call after `reply`, or `None` when the read is over (failed, or the last reply taken).
    fn advance(&mut self, reply: &str) -> Option<ReadCall> {
        let value: serde_json::Value = serde_json::from_str(reply).ok()?;
        self.step += 1;
        match self.step {
            1 => {
                self.frame = value["frameTree"]["frame"]["id"].as_str()?.to_owned();
                let params = serde_json::json!({"frameId": self.frame, "worldName": "manifold-storage"});
                Some(ReadCall { step: 1, method: "Page.createIsolatedWorld", params: params.to_string() })
            }
            2 => {
                self.context = value["executionContextId"].as_i64()?;
                let expression = format!("({})()", STORAGE_READ_JS.trim());
                let params =
                    serde_json::json!({"expression": expression, "contextId": self.context, "returnByValue": true});
                Some(ReadCall { step: 2, method: "Runtime.evaluate", params: params.to_string() })
            }
            3 => {
                if value.get("exceptionDetails").is_none() {
                    self.body = value["result"]["value"].as_str().and_then(parse_page_storage);
                }
                // A deep read's body carries an `unread` dump until the IndexedDB answer replaces it.
                let body = self.body.as_mut().filter(|_| self.deep)?;
                body.indexed = Some(IdbDump::unread());
                let expression = format!("({})({IDB_BUDGET}, {IDB_READ_TOTAL}, {IDB_BLOB_GRACE})", IDB_READ_JS.trim());
                let params = serde_json::json!({
                    "expression": expression, "contextId": self.context, "returnByValue": true, "awaitPromise": true
                });
                Some(ReadCall { step: 3, method: "Runtime.evaluate", params: params.to_string() })
            }
            _ => {
                if value.get("exceptionDetails").is_none() {
                    let dump = value["result"]["value"].as_str().and_then(|v| serde_json::from_str::<IdbDump>(v).ok());
                    if let (Some(dump), Some(body)) = (dump, self.body.as_mut()) {
                        body.indexed = Some(dump);
                    }
                }
                None
            }
        }
    }

    /// Every step answered, or one failed.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Why the read has no body yet, for the pull's log line: the call it still waits on, or that it ended without
    /// one. A read whose answer went out on time has a body, so this names a wait that ran out or a read that failed.
    pub fn why_empty(&self) -> String {
        if self.finished {
            return "it ended without a body: a failed call, or a page with no storage origin".to_owned();
        }
        let call =
            ["frame tree", "isolated world", "storage evaluate", "IndexedDB evaluate"][usize::from(self.step.min(3))];
        format!("no reply to its {call} call in time")
    }

    /// The web storage (and, for a deep read, the IndexedDB or an `unread` dump), once the evaluate's reply parsed;
    /// `None` before that, and for a failed call, an unparsable reply, or a page with no storage origin.
    pub fn body(&self) -> Option<StorageBody> {
        self.body.clone()
    }
}

/// `storage_read.js`'s string result as a `StorageBody` (both areas).
fn parse_page_storage(text: &str) -> Option<StorageBody> {
    #[derive(Deserialize)]
    struct Page {
        origin: String,
        local: Box<serde_json::value::RawValue>,
        session: Box<serde_json::value::RawValue>,
    }
    let page: Page = serde_json::from_str(text).ok()?;
    Some(StorageBody {
        origin: page.origin,
        local: Some(StorageArea::from_raw(page.local)?),
        session: StorageArea::from_raw(page.session)?,
        indexed: None,
    })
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
    if let Some(indexed) = &body.indexed {
        // `JSON.parse` of a string literal keeps a `__proto__` key an own property.
        lines.push(format!(
            "try {{ ({})(JSON.parse({})) }} catch (x) {{}}",
            IDB_WRITE_JS.trim(),
            lit(indexed.dbs.text())
        ));
    }
    format!(
        "(() => {{ if (window !== window.top || location.origin !== {}) return; {} }})();",
        lit(&body.origin),
        lines.join(" ")
    )
}

#[cfg(test)]
mod tests;
