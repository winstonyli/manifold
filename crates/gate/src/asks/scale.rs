//! The `scale` row of `gate asks` (spec 2026-12-24-menu-print-design, section 4): after `SCALE 1.25` the page's
//! `devicePixelRatio` is 1.25, a click lands on a 20-pixel target and a select list opens under its element. A window
//! point is a physical pixel for `CLICK`, and the page below sizes everything in physical pixels (`px`), so its
//! numbers are the window's whatever the scale; only the chrome above it grows, by `round(38 * ppp)` (`chrome_px`),
//! with `ppp` read from `EXPORTSTATE`.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use crate::check::check;
use crate::http::{self, response};
use crate::instance::poll;
use crate::probes::quit;
use crate::state::CHROME_HEIGHT;
use crate::suggest::query_param;

use super::select::list_under;
use super::{bring_up, cleared, click, launch_seeded, shown, Run};

/// The page's target, `left top size` in physical pixels (a square), and its select, `left top width height`.
const TARGET: (f64, f64, f64) = (40.0, 40.0, 20.0);
const SELECT: [f64; 4] = [100.0, 40.0, 200.0, 30.0];
/// Labels of the list's rows that are named controls.
const LABELS: [&str; 3] = ["alpha", "bravo", "charlie"];

/// Sizes `#t` and `#s` in CSS pixels that are `TARGET` and `SELECT` physical ones, again when the scale changes.
const PAGE: &str = "<!doctype html><title>scale</title><style>html,body{margin:0;overflow:hidden}\
#t{position:absolute;background:#c33}#s{position:absolute;font:12px monospace}</style>\
<div id=t></div><select id=s><optgroup label=Group><option value=a>alpha<option value=b>bravo\
<option value=c>charlie</optgroup><option value=e disabled>echo</select><script>\
const m=(t,c)=>fetch('/m?t='+t+'&c='+encodeURIComponent(c));\
const t=document.getElementById('t'),s=document.getElementById('s');\
const put=(e,[l,u,w,h])=>Object.assign(e.style,{left:l/devicePixelRatio+'px',top:u/devicePixelRatio+'px',\
width:w/devicePixelRatio+'px',height:h/devicePixelRatio+'px'});\
const lay=()=>{put(t,[__T__]);put(s,[__S__]);m('dpr',devicePixelRatio)};\
lay();addEventListener('resize',lay);\
t.addEventListener('click',()=>m('hit','t'));m('load','');</script>";

/// The chrome's height in window pixels at `ppp` (`App::chrome_height_px`).
fn chrome_px(ppp: f64) -> f64 {
    (CHROME_HEIGHT * ppp).round()
}

/// The page's `[x, y]` as a window point under chrome `chrome` tall.
fn window_point(chrome: f64, x: f64, y: f64) -> (f64, f64) {
    (x, chrome + y)
}

impl Run<'_> {
    /// `SCALE 1.25`: the page sees the ratio, a click reaches its small target and its select list opens under it.
    pub(super) fn scale(&self) -> io::Result<()> {
        let v = self.view;
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = lines.clone();
        let (t, s) = (TARGET, SELECT);
        let page = PAGE
            .replace("__T__", &format!("{},{},{},{}", t.0, t.1, t.2, t.2))
            .replace("__S__", &format!("{},{},{},{}", s[0], s[1], s[2], s[3]));
        let server = http::Server::start(Arc::new(move |line: &str| {
            let target = line.split(' ').nth(1).unwrap_or("");
            match target.split_once('?') {
                Some(("/m", query)) => {
                    let param = |k: &str| query_param(query, k, true).unwrap_or_default();
                    log.lock().unwrap_or_else(PoisonError::into_inner).push(format!("{} {}", param("t"), param("c")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                _ => response("200 OK", &[], "text/html", page.as_bytes()),
            }
        }))?;
        let seen = |line: &str| lines.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|l| l == line);
        let wait = |line: &str| poll(line, std::time::Duration::from_secs(20), || seen(line)).is_ok();

        let tabs = [(format!("{}/", server.base()), None)];
        let (mut inst, _) = launch_seeded(self.exe, self.work, v, "asks-scale", &tabs, &[], &[])?;
        let inst = &mut inst;
        bring_up(inst, || seen("load "))?;
        inst.send("SCALE 1.25")?;
        inst.send("WAITIDLE")?;
        check(&format!("asks {v} scale: the page's devicePixelRatio is 1.25"), wait("dpr 1.25"));
        let ppp = inst.export_until("scale-ppp", |st| st.ppp() == 1.25)?.ppp();
        check(&format!("asks {v} scale: the app reports its scale as 1.25 (got {ppp})"), ppp == 1.25);
        let chrome = chrome_px(ppp);

        click(inst, window_point(chrome, t.0 + t.2 / 2.0, t.1 + t.2 / 2.0))?;
        check(&format!("asks {v} scale: a click lands on a {}-pixel target", t.2), wait("hit t"));

        click(inst, window_point(chrome, s[0] + s[2] / 2.0, s[1] + s[3] / 2.0))?;
        shown(inst, "scale-select", "select")?;
        let st =
            inst.export_until("scale-list", |st| st.controls().iter().any(|c| LABELS.contains(&c.name.as_str())))?;
        // The list is drawn in points; the select's box is in window pixels under the chrome.
        let at = [s[0] / ppp, (chrome + s[1]) / ppp, s[2] / ppp, s[3] / ppp];
        let verdict = list_under(&st, at);
        let why = verdict.as_ref().err().map_or("", |e| e.as_str());
        check(&format!("asks {v} scale: a select list opens under its element ({why})"), verdict.is_ok());
        inst.send("ESCAPE")?;
        cleared(inst, "scale-list-gone")?;
        quit(inst, &format!("asks {v} scale"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chrome_grows_with_the_scale_and_a_click_point_sits_under_it() {
        assert_eq!((chrome_px(1.0), chrome_px(1.25)), (38.0, 48.0));
        assert_eq!(window_point(chrome_px(1.25), 50.0, 50.0), (50.0, 98.0));
    }
}
