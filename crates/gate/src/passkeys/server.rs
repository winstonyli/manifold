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
    /// Every request path (query cut off), in order.
    hits: Mutex<Vec<String>>,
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
            lock(&seen.hits).push(path.to_owned());
            let html = |extra: &[(&str, &str)]| {
                let mut headers = vec![("Cache-Control", "no-store")];
                headers.extend_from_slice(extra);
                response("200 OK", &headers, "text/html", PAGE.as_bytes())
            };
            match path {
                "/" | "/frame" => html(&[]),
                "/sandboxed" => html(&[("Content-Security-Policy", "sandbox allow-scripts")]),
                "/next" => {
                    let job = lock(&seen.jobs).pop_front().unwrap_or_default();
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

    /// How many requests the server has answered for `path`.
    pub(super) fn hits(&self, path: &str) -> usize {
        lock(&self.shared.hits).iter().filter(|p| *p == path).count()
    }
}
