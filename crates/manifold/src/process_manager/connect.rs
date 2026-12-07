//! Connecting to a just-spawned local host and reading what it sends: the accept with its liveness poll and the failure
//! text built from the host's log (`connect_host`), the per-tab log header, and the reader thread of one connection
//! (`spawn_reader_thread`).

use super::*;

/// Waits for a just-spawned same-machine host to connect, giving up early if
/// it exits. On failure the child is killed and reaped, and the error says
/// which way it failed: "exited with code N before connecting: <the last
/// lines of its log since this spawn's header>", or "still running but did not connect within ...".
/// A host that exited after writing an `manifold_view_protocol::HOST_FATAL` line (among
/// those last lines) gets that line's reason alone, e.g. "CEF runtime doesn't support CEF API version ...".
/// The log is the per-tab file the child writes its stdout and stderr to.
pub(super) fn connect_host(
    listeners: &transport::LocalListenerPair,
    child: &mut Child,
    log_path: &Path,
    timeout: Duration,
) -> std::io::Result<(LocalTransport, LocalTransport)> {
    let mut exited = None;
    let result = transport::accept_local_pair_while(listeners, timeout, &mut || match child.try_wait() {
        Ok(Some(status)) => {
            exited = Some(status);
            false
        }
        _ => true,
    });
    let err = match result {
        Ok(pair) => return Ok(pair),
        Err(err) => err,
    };
    // It may have exited during the final poll interval, after the last check.
    let exited = exited.or_else(|| child.try_wait().ok().flatten());
    let _ = child.kill();
    let _ = child.wait();
    let message = match exited {
        Some(status) => {
            let mut lines = log_tail_lines(log_path, 5);
            // This spawn's lines only (from its header on): the log is appended to across spawns.
            if let Some(header) = lines.iter().rposition(|l| is_spawn_header(l)) {
                lines.drain(..header);
            }
            // The host said why in a line of its own (`HOST_FATAL`): that line alone is the reason.
            if let Some(reason) = host_fatal(&lines) {
                return Err(std::io::Error::new(err.kind(), reason));
            }
            let how = match status.code() {
                Some(code) if code < 0 => format!("with code {:#x}", code as u32),
                Some(code) => format!("with code {code}"),
                None => format!("({status})"),
            };
            let tail = lines.join(" | ");
            let tail = if tail.is_empty() { String::from(" (its log is empty)") } else { format!(": {tail}") };
            format!("view-host exited {how} before connecting{tail}")
        }
        None if err.kind() == std::io::ErrorKind::TimedOut => {
            format!("view-host is still running but did not connect within {timeout:?} (log: {})", log_path.display())
        }
        None => return Err(err),
    };
    Err(std::io::Error::new(err.kind(), message))
}

/// The last `lines` non-empty lines of a log, trimmed, read from at most its
/// last 16 KiB. Empty when there is no such file.
pub(super) fn log_tail_lines(path: &Path, lines: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut bytes = Vec::new();
    if let Ok(mut file) = std::fs::File::open(path) {
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = file.seek(SeekFrom::Start(len.saturating_sub(16 * 1024)));
        let _ = file.read_to_end(&mut bytes);
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut tail: Vec<String> =
        text.lines().map(str::trim).filter(|l| !l.is_empty()).rev().take(lines).map(String::from).collect();
    tail.reverse();
    tail
}

/// The reason in the last `manifold_view_protocol::HOST_FATAL` line among `lines`, without the prefix. Only lines
/// after the last spawn header (`spawn_header`) count: the log is appended to, so a line above it is an
/// earlier host's.
pub(super) fn host_fatal(lines: &[String]) -> Option<String> {
    lines
        .iter()
        .rev()
        .take_while(|l| !is_spawn_header(l))
        .find_map(|l| l.strip_prefix(manifold_view_protocol::HOST_FATAL))
        .map(|r| r.trim().to_string())
}

/// Starts the line `per_tab_log_files` writes before each spawn.
pub(super) const SPAWN_HEADER_START: &str = "---- manifold pid ";

/// The line `per_tab_log_files` writes to a tab's log before each spawn.
pub(super) fn spawn_header(tab_id: NodeId) -> String {
    format!("{SPAWN_HEADER_START}{} spawning a host for {tab_id} ----", std::process::id())
}

pub(super) fn is_spawn_header(line: &str) -> bool {
    line.starts_with(SPAWN_HEADER_START) && line.contains(" spawning a host for ")
}

/// Synthesizes `ViewToHost::Crashed` when the connection to an
/// view-host drops, since a hard-killed/panicked process cannot send a
/// message about its own death. Also fires on an *intentional* teardown
/// (a swap's old tab getting dropped, which sends `Shutdown` then kills
/// the child) — harmless there: `tx`'s paired `rx` was owned by that same
/// now-dropped `ViewTab`, so the `send` below simply fails and is
/// ignored; only a tab that's still the *current* one has a live `rx` to
/// actually receive this.
///
/// Reads the engine's `PROTOCOL_VERSION` first. A host speaking another protocol gets a `Crashed` whose reason is
/// `HOST_FATAL` plus the `Skew`, so no message of it is ever misread and the tab becomes a failed card saying which
/// side to rebuild (`tabs::after_crash`). The app refuses such a host before spawning it when it can read its stamp
/// (`OnDisk::skew`); this is the backstop for one it cannot.
///
/// Frames go to `frame` (newest wins); everything else goes through an unbounded channel, so the reader never waits
/// and an engine's pipe write always finishes (native hosting §1).
///
/// A WSL host's download paths are put in the app's terms here (`in_app_terms`), before anything stores, shows or
/// reveals them.
pub(super) fn spawn_reader_thread<S: std::io::Read + std::io::Write + Send + 'static>(
    mut from_view: manifold_view_protocol::MessageChannel<S>,
    frame: view_io::FrameSlot,
    runtime: HostRuntime,
    wake: view_io::Wake,
) -> mpsc::Receiver<ViewToHost> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let lost = || ViewToHost::Crashed { reason: "view-host connection lost".to_string() };
        let skew = match from_view.recv_version() {
            Ok(version) => {
                manifold_view_protocol::Skew::between(Some(version), manifold_view_protocol::PROTOCOL_VERSION)
            }
            Err(_) => {
                let _ = tx.send(lost());
                wake();
                return;
            }
        };
        if let Some(skew) = skew {
            eprintln!("{skew}");
            let reason = format!("{}{skew}", manifold_view_protocol::HOST_FATAL);
            let _ = tx.send(ViewToHost::Crashed { reason });
            wake();
            return;
        }
        while let Ok(msg) = from_view.recv::<ViewToHost>() {
            match msg {
                ViewToHost::FrameReady { generation, width, height, damage, pixels } => {
                    let mut slot = frame.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    // A frame the app never took folds its rows into this one's; a new size or file makes it whole.
                    let rows = view_io::frame_rows(damage, height);
                    let taken = slot.take();
                    let was_empty = taken.is_none();
                    let rows = match taken {
                        Some(prev) if (prev.generation, prev.width, prev.height) == (generation, width, height) => {
                            view_io::merge_rows(prev.rows, rows)
                        }
                        Some(_) => None,
                        None => rows,
                    };
                    *slot = Some(view_io::Frame { generation, width, height, rows, pixels });
                    drop(slot);
                    // Only a frame the app has not yet been told of: a loop that slowed down while idle must take
                    // a page's own change now, and frames piling up behind it cost no more wakes.
                    if was_empty {
                        wake();
                    }
                }
                // Fails once the tab is gone (its receiver dropped).
                msg => {
                    let sent = tx.send(in_app_terms(runtime, msg));
                    wake();
                    if sent.is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(lost());
        wake();
    });
    rx
}

/// A host's message in the app's terms: a WSL host's download paths as Windows ones (`HostRuntime::app_path`), so the
/// store, the toasts and Reveal see one form.
pub(super) fn in_app_terms(runtime: HostRuntime, msg: ViewToHost) -> ViewToHost {
    match msg {
        ViewToHost::DownloadStarted { path, total_bytes, url } => {
            ViewToHost::DownloadStarted { path: runtime.app_path(path), total_bytes, url }
        }
        ViewToHost::DownloadProgress { path, bytes_received } => {
            ViewToHost::DownloadProgress { path: runtime.app_path(path), bytes_received }
        }
        ViewToHost::DownloadCompleted { path } => ViewToHost::DownloadCompleted { path: runtime.app_path(path) },
        ViewToHost::DownloadFailed { path, failure } => {
            ViewToHost::DownloadFailed { path: runtime.app_path(path), failure }
        }
        other => other,
    }
}
