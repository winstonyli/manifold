//! The `gate passkeys` page server: the page of named JS cases (`passkeys_page.html`), the queue of cases the stage
//! pushes, and the log of what the page reports. One server answers every host name (`a.localhost`, `x.a.localhost`,
//! `frame.localhost`), so each document is served by its own origin. Routes: `/` the page (it polls `/next`), `/frame`
//! and `/sandboxed` (the same page, one case from the URL query; `/sandboxed` under `Content-Security-Policy: sandbox
//! allow-scripts`), `/next` (the next queued case as JSON, or empty), `/m` (a report), `/dl` (an attachment).

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::http::{self, response};
use crate::instance::poll;
use crate::suggest::{query_param, url_query};

const PAGE: &str = include_str!("../passkeys_page.html");

#[derive(Default)]
struct Shared {
    jobs: Mutex<VecDeque<String>>,
    reports: Mutex<Vec<(String, Value)>>,
    /// The nonce of each top document that said hello, in order. Only the last one is handed cases.
    loads: Mutex<Vec<String>>,
}

pub(super) struct Page {
    server: http::Server,
    shared: Arc<Shared>,
    next_id: AtomicU32,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Page {
    pub(super) fn start() -> io::Result<Page> {
        let shared = Arc::new(Shared::default());
        let seen = shared.clone();
        let server = http::Server::start(Arc::new(move |line: &str| {
            let target = line.split(' ').nth(1).unwrap_or("");
            let path = target.split_once('?').map_or(target, |(p, _)| p);
            let html = |extra: &[(&str, &str)]| {
                let mut headers = vec![("Cache-Control", "no-store")];
                headers.extend_from_slice(extra);
                response("200 OK", &headers, "text/html", PAGE.as_bytes())
            };
            match path {
                "/" | "/frame" => html(&[]),
                "/sandboxed" => html(&[("Content-Security-Policy", "sandbox allow-scripts")]),
                "/hello" => {
                    let n = query_param(url_query(target), "n", true).unwrap_or_default();
                    lock(&seen.loads).push(n);
                    response("204 No Content", &[("Cache-Control", "no-store")], "text/plain", b"")
                }
                "/next" => {
                    // Cases go only to the newest top document: one that is on its way out takes none.
                    let n = query_param(url_query(target), "n", true).unwrap_or_default();
                    let newest = lock(&seen.loads).last().is_some_and(|last| *last == n);
                    let job = if newest { lock(&seen.jobs).pop_front().unwrap_or_default() } else { String::new() };
                    response("200 OK", &[("Cache-Control", "no-store")], "application/json", job.as_bytes())
                }
                "/m" => {
                    let query = url_query(target);
                    let id = query_param(query, "id", true).unwrap_or_default();
                    let report = query_param(query, "r", true).and_then(|r| serde_json::from_str(&r).ok());
                    lock(&seen.reports).push((id, report.unwrap_or(Value::Null)));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/dl" => response(
                    "200 OK",
                    &[("Content-Disposition", "attachment; filename=\"passkeys.bin\"")],
                    "application/octet-stream",
                    b"passkeys",
                ),
                _ => response("404 Not Found", &[], "text/plain", b""),
            }
        }))?;
        Ok(Page { server, shared, next_id: AtomicU32::new(1) })
    }

    /// `http://HOST:PORT/PATH`: the page's own address for the host name `host` (never an IP: an rp cannot be one).
    pub(super) fn url(&self, host: &str, path: &str) -> String {
        format!("http://{host}:{}{path}", self.server.port())
    }

    /// An id no case or document has used: what its report is filed under.
    pub(super) fn fresh_id(&self) -> String {
        self.next_id.fetch_add(1, Ordering::Relaxed).to_string()
    }

    /// Queues case `case` for the top page with `args`; the id its report will carry.
    pub(super) fn push(&self, case: &str, args: Value) -> String {
        let id = self.fresh_id();
        lock(&self.shared.jobs).push_back(serde_json::json!({"id": id, "case": case, "args": args}).to_string());
        id
    }

    /// The report under `id`, once it has come.
    pub(super) fn report(&self, id: &str) -> Option<Value> {
        lock(&self.shared.reports).iter().find(|(i, _)| i == id).map(|(_, v)| v.clone())
    }

    /// Every report whose id starts with `prefix`, for a failure's message.
    pub(super) fn reports_like(&self, prefix: &str) -> Vec<(String, Value)> {
        lock(&self.shared.reports).iter().filter(|(i, _)| i.starts_with(prefix)).cloned().collect()
    }

    /// Waits for the report under `id`.
    pub(super) fn wait(&self, id: &str, limit: Duration) -> io::Result<Value> {
        poll(&format!("the report of case {id}"), limit, || self.report(id).is_some())?;
        Ok(self.report(id).unwrap_or(Value::Null))
    }

    /// How many top documents have said hello: a new one has loaded, run its script and is taking cases.
    pub(super) fn loads(&self) -> usize {
        lock(&self.shared.loads).len()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::*;

    fn get(page: &Page, path: &str) -> String {
        let mut c = TcpStream::connect(("127.0.0.1", page.server.port())).unwrap();
        c.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
        let mut got = String::new();
        c.read_to_string(&mut got).unwrap();
        got
    }

    /// A case goes only to the newest top document that said hello: a page on its way out takes none, and `loads`
    /// counts the hellos the stage waits on.
    #[test]
    fn a_case_goes_to_the_newest_document_only() {
        let page = Page::start().unwrap();
        assert_eq!(page.loads(), 0);
        get(&page, "/hello?n=old");
        let id = format!("\"id\":\"{}\"", page.push("ping", serde_json::json!({})));
        get(&page, "/hello?n=new");
        assert_eq!(page.loads(), 2);
        assert!(!get(&page, "/next?n=old").contains(&id), "the old document took the case");
        assert!(get(&page, "/next?n=new").contains(&id), "the new document did not get the case");
        assert!(!get(&page, "/next?n=new").contains(&id), "a case was handed out twice");
    }
}
