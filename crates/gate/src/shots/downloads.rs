//! The download views: real downloads into the instance's own folder, from local servers that stall, die and resume.

use std::fs;
use std::io;

use super::Shots;
use crate::shots_net::{lock_port, resume_body, Downloads, SLOW_SENT};
use crate::state::{State, TAB};

impl Shots {
    /// Real downloads into the instance's own folder (`instance::download_dir`), each checked by its exact path: a
    /// local HTTP server answers /real.zip as a small attachment, /slow as a 1 MB one it stalls after 300 KB
    /// (`download-failed` kills the server mid-transfer), and /resume as one an engine can resume after its transfer
    /// breaks; the live tab navigates to it, so the engine starts the download (the card keeps the URL as its source
    /// line). Before json-zoom, which must run last.
    pub(super) fn download_views(&mut self) -> io::Result<()> {
        // Held to the end: a server `download-failed` kills must stay gone, not be answered by another run's.
        let _port = lock_port()?;
        let folder = self.downloads.clone();
        // A rerun in the same work folder starts from an empty one, so every name below is exact.
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        let at = |name: &str| folder.join(name).to_string_lossy().into_owned();
        // The seeded tab, which each download opens in (the steps add download cards, not tabs).
        let tab = self.card_id(TAB)?;
        if self.has_any(&["download-progress", "download-failed"]) {
            let server = Downloads::start()?;
            self.open_tab(&tab)?;
            let (url, slow) = (server.url("/slow"), at("slow.zip"));
            // Still arriving: all 300 KB the server sends before it stalls, so the shot shows the same count each run.
            // The fit button frames the new card, which opens above the tab's.
            send!(self, format!("ADDRESSBAR {url}"), "WAITIDLE", "ENTER", "WAITIDLE")?;
            let named = |s: &State| matches!(s.downloads_from(&url)[..], [d] if d["path"] == slow.as_str() && d["bytes"] == SLOW_SENT);
            let state = self.inst.export_until("download-progress", named)?;
            if !named(&state) {
                return Err(io::Error::other(format!(
                    "the download of {url} is not one card saving to {slow} with {SLOW_SENT} bytes in: {:?}",
                    state.downloads_from(&url)
                )));
            }
            send!(self, "TOGGLEVIEW", "WAITIDLE")?;
            self.inst.click_control(crate::state::FIT_VIEW)?;
            send!(self, "WAITIDLE", "MOUSEMOVE 5 790", "WAITIDLE")?;
            if self.has("download-progress") {
                self.shot("download-progress")?;
            }
            if self.has("download-failed") {
                // The server dies mid-transfer. WebView2 retries the download as a second one, which its host gives
                // the first one's path (`retry_path`) and which fails once the retry is refused (runs
                // 2026-10-27-dl-probe-*); the card shows it failed for the network (`NETWORK_FAILED`, run
                // 2026-10-27-dl-probe-hold).
                server.kill();
                // The download cards' names as a screen reader hears them (`controls`): kind, title, then the tooltip.
                let card_names = |s: &State| -> Vec<String> {
                    s.controls().into_iter().map(|c| c.name).filter(|n| n.starts_with("Download:")).collect()
                };
                let failed = |s: &State| {
                    matches!(s.downloads_from(&url)[..], [d]
                        if d["failed"] == true && d["path"] == slow.as_str() && d["failure"] == "Network")
                        && card_names(s).iter().any(|n| {
                            n.starts_with("Download: slow.zip. ") && n.contains("The connection failed or timed out")
                        })
                };
                let state = self.inst.export_until("download-failed", failed)?;
                if !failed(&state) {
                    return Err(io::Error::other(format!(
                        "the one card downloading {url} to {slow} did not show why the download failed (card names \
                         {:?}): {:?}",
                        card_names(&state),
                        state.downloads_from(&url)
                    )));
                }
                send!(self, "MOUSEMOVE 5 780")?;
                self.shot("download-failed")?;
            }
        }
        if self.has("download-real") {
            // A server of its own: `download-failed` killed the first.
            let server = Downloads::start()?;
            self.open_tab(&tab)?;
            let (url, real) = (server.url("/real.zip"), at("real.zip"));
            send!(self, format!("ADDRESSBAR {url}"), "WAITIDLE", "ENTER", "WAITIDLE")?;
            let saved = |s: &State| matches!(s.downloads_from(&url)[..], [d] if d["completed"] == true && d["path"] == real.as_str());
            let state = self.inst.export_until("download-real", saved)?;
            if !saved(&state) {
                return Err(io::Error::other(format!(
                    "the download of {url} is not one completed card saving to {real}: {:?}",
                    state.downloads_from(&url)
                )));
            }
            // The tab once the download is saved: its Saved toast is up by then, so the shot's clear drops it. Shot
            // before that, the toast came or not depending on whether the download beat the capture (shots-aa
            // 2026-12-16).
            self.shot("download-real-tab")?;
            let bytes = fs::read(folder.join("real.zip")).unwrap_or_default();
            if bytes != b"data" {
                return Err(io::Error::other(format!("{real} holds {} bytes, not the server's 4", bytes.len())));
            }
            // The card opens above the tab's, off the frame an earlier step's fit left.
            send!(self, "TOGGLEVIEW", "WAITIDLE")?;
            self.inst.click_control(crate::state::FIT_VIEW)?;
            send!(self, "WAITIDLE", "MOUSEMOVE 5 790")?;
            self.shot("download-real")?;
        }
        if self.has("download-resume") {
            // A file the engine can resume: its transfer breaks, the engine asks for the rest with a `Range` request,
            // and the WebView2 host gives that retry the first one's path (`retry_path`), so one card completes one
            // whole file.
            let server = Downloads::start()?;
            self.open_tab(&tab)?;
            let (url, resume) = (server.url("/resume"), at("resume.zip"));
            send!(self, format!("ADDRESSBAR {url}"), "WAITIDLE", "ENTER")?;
            let arriving = |s: &State| s.downloads_from(&url).iter().any(|d| d["bytes"].as_u64() > Some(0));
            let state = self.inst.export_until("download-resume-arriving", arriving)?;
            if !arriving(&state) {
                return Err(io::Error::other(format!("no bytes of {url} arrived: {:?}", state.downloads_from(&url))));
            }
            // The connection drops while the engine still expects the rest; the server keeps answering.
            server.break_transfers();
            let settled = |s: &State| {
                let cards = s.downloads_from(&url);
                cards.len() > 1 || cards.iter().any(|d| d["completed"] == true || d["failed"] == true)
            };
            let state = self.inst.export_until("download-resume", settled)?;
            let cards = state.downloads_from(&url);
            if !matches!(cards[..], [d] if d["completed"] == true && d["path"] == resume.as_str()) {
                return Err(io::Error::other(format!(
                    "the resumed download of {url} is not one completed card saving to {resume} ({} ranges answered): \
                     {cards:?}",
                    server.ranges_answered()
                )));
            }
            let saved = fs::read(folder.join("resume.zip")).unwrap_or_default();
            let sent = resume_body();
            if saved != sent {
                return Err(io::Error::other(format!(
                    "{resume} is not the file the server sent ({} of {} bytes)",
                    saved.len(),
                    sent.len()
                )));
            }
            if server.ranges_answered() == 0 {
                return Err(io::Error::other(format!(
                    "the engine never asked for the rest of {url} with an open-ended Range (`bytes=N-`, the only form \
                     shots_net answers with a 206)"
                )));
            }
            send!(self, "TOGGLEVIEW", "WAITIDLE")?;
            self.inst.click_control(crate::state::FIT_VIEW)?;
            send!(self, "WAITIDLE", "MOUSEMOVE 5 790")?;
            self.shot("download-resume")?;
        }
        Ok(())
    }
}
