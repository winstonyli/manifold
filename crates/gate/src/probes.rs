//! The five small probes that were bash scripts (a Git Bash fork costs seconds on this machine), as `gate` stages. Each
//! launches `manifold --headless` on an isolated profile seeded with one tab and checks what the app or the page saw:
//!
//! - `page-kind` (was scripts/page-kind-probe.sh): a tab at a local URL answering `application/json` or `image/png`
//!   turns into a Json or Image card; a plain HTML page stays a live tab
//! - `wheel` (was hscroll-probe.sh): a wheel notch scrolls a page 100 CSS px, as in Edge, right and back, then down,
//!   and the sign of each axis is the right way round; a touchpad's pixel scroll moves the page back up
//! - `key` (was key-probe.sh): the keys `KEYPAGE` sends arrive at the page with the code/key/keyCode `key_codes!` says
//! - `bad-url` (was bad-url-probe.sh): a view host given an initial URL it cannot open shows about:blank, no panic
//! - `failed-spawn` (was failed-spawn-probe.sh): a spawn the OS refuses leaves one failed tab card, kept by New and
//!   Retry
//!
//! `VIEWS="webview2 cef servo"` picks the view kinds (default `webview2`; CEF and Servo need their hosts built). The
//! local site is served in process (was scripts/probe_server.py).

use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use manifold_hosts::{Os, WEBVIEW2};
use serde_json::{json, Value};

use crate::check::{check, check_eq, note_failure, Section};
use crate::http::{self, response};
use crate::instance::{register_log, seed_settings, Instance, QUIT_TIMEOUT, STEP_TIMEOUT};
use crate::state::{State, JAR, TAB};
use crate::suggest::{query_param, url_query};
use crate::windows_main::Ctx;

/// The key probe's page. Each report waits for the one before it: separate requests race, so the server would log
/// keys sent close together out of order (CEF once logged Enter third, 2026-11-09).
const PAGE: &str = "<!doctype html><title>keys</title><textarea id=t autofocus></textarea>\n<script>\n\
document.getElementById('t').focus();\n\
let sent = Promise.resolve();\n\
addEventListener('keydown', e => {\n  const q = new URLSearchParams({code: e.code, key: e.key, kc: e.keyCode});\n  \
sent = sent.then(() => fetch('/k?' + q)).catch(() => {});\n});\n</script>";
/// A page of one paragraph for the click-count probe: it reports each mouse release's click count (`detail`) and the
/// selection a moment later. The line box is 300 px tall, so a click anywhere in it lands on the text's line.
pub(crate) const CLICKS: &str =
    "<!doctype html><title>clicks</title><style>body{margin:0}p{margin:0;font:40px/300px monospace}</style>
<p>alpha beta gamma delta</p>
<script>
addEventListener('mouseup', e => setTimeout(() => {
  const q = new URLSearchParams({d: e.detail, s: getSelection().toString()});
  fetch('/c?' + q);
}, 100));
</script>";
/// The inner page of the iframe probe: one big input, focused, reporting its value on every edit.
pub(crate) const FRAME: &str = "<!doctype html><title>frame</title><body style=\"margin:0\"><input id=i autofocus style=\"width:100%;height:280px;font-size:40px\">
<script>
addEventListener('input', e => fetch('/v?v=' + encodeURIComponent(e.target.value)));
\nfor (const t of ['mousedown', 'focusin', 'keydown']) addEventListener(t, () => fetch('/v?e=' + t));
</script>";
/// A page that scrolls both ways, for the wheel probe: it reports its scroll position once each scroll settles.
const PLANE: &str = "<!doctype html><title>plane</title>\n\
<div style=\"width:6000px;height:6000px;background:linear-gradient(135deg,#fff,#9cf)\"></div>\n<script>\nlet t;\n\
addEventListener('scroll', () => {\n  clearTimeout(t);\n  \
t = setTimeout(() => fetch('/w?x=' + Math.round(scrollX) + '&y=' + Math.round(scrollY)), 300);\n});\n</script>";

/// A page with known text, for the page-text probe: a script and a style (neither is page text) around two paragraphs.
const TEXT: &str = "<!doctype html><title>text</title><style>.x{color:STYLEMARK}</style>
\n<p>The quick brown fox</p><script>var s='SCRIPTMARK';</script>
<p>jumps   over
 the lazy dog</p>";

/// A page whose pixels change on every frame, for the frame-rate probe (`hostrate`): a hard-edged conic gradient,
/// larger than the window so its edges stay out of view, turning once a second. A uniform box would change no pixels,
/// so the host's damage check would send nothing.
const ANIMATE: &str = "<!doctype html><title>animate</title><style>body{margin:0;overflow:hidden}\
div{position:fixed;left:-50vmax;top:-50vmax;width:200vmax;height:200vmax;\
background:conic-gradient(#e33 0 25%,#3a3 0 50%,#33e 0 75%,#ec3 0);animation:spin 1s infinite linear}\
@keyframes spin{to{transform:rotate(1turn)}}</style><div></div>";

/// A page taller than any window, for the sleep probe: it reports its scroll position on load and after each scroll
/// settles, and `?dirty` makes its input differ from the default.
const TALL: &str = "<!doctype html><title>tall</title><input id=i>\n\
<div style=\"height:6000px;background:linear-gradient(#fff,#9cf)\"></div>\n<script>\n\
if (location.search.includes('dirty')) document.getElementById('i').value = 'draft';\n\
fetch('/s?e=load&y=' + Math.round(scrollY));\nlet t;\n\
addEventListener('scroll', () => {\n  clearTimeout(t);\n  t = setTimeout(() => fetch('/s?e=scroll&y=' + Math.round(scrollY)), 300);\n});\n</script>";

/// The cursor page's grid: cells of `CURSOR_CELL` CSS px in rows of `CURSOR_COLS`, from the page's top left, in the
/// order of `cursor_cells`.
pub(crate) const CURSOR_COLS: usize = 8;
pub(crate) const CURSOR_CELL: (u32, u32) = (100, 70);

/// The cursor page's cell ids in grid order: one per CSS keyword (its id the keyword), then the stage's other cells.
pub(crate) fn cursor_cells() -> Vec<&'static str> {
    let keywords = manifold_view_protocol::PageCursor::ALL.map(manifold_view_protocol::PageCursor::css_name);
    keywords
        .into_iter()
        .chain(["url-crosshair", "link", "input", "scroll", "drag", "drag-grab", "switch", "nav"])
        .collect()
}

/// The page of the `cursor` stage: a grid of cells, each with its cursor (see `cursor_cells`), and the parts the stage
/// drives. `url-crosshair` has an image cursor (a 1x1 gif) with a `crosshair` fallback; `scroll` is a scroller whose
/// plain top is `Default` and whose link, under the pointer after one wheel notch, is `Pointer`; `drag` holds a link
/// (its href counts up, `#hit1`, `#hit2`, so each click is seen) beside text; `drag-grab` is `grab` and `grabbing`
/// while `:active`; `switch` turns `wait` when the page is hidden after the pointer has been over it (a page loaded
/// hidden would turn it before the cell is visited); `nav` links to `/cursor-next`. Every move, press and release
/// beacons `/m?c=<cell>&t=<type>` (`move`, `mousedown`, `mouseup`), and the `scroll` cell's scrolling `scroll scroll`;
/// a release counts for the cell its press
/// began on, so a release outside the page still reads as one on that cell. The page zooms itself by
/// `1 / devicePixelRatio`, so a CSS pixel is a window pixel on every engine: WebView2 alone keeps its own CSS scale
/// (the host monitor's DPI, `InputEvent`'s doc), and the headless window may sit nearest a scaled monitor.
pub(crate) fn cursor_page() -> String {
    const GIF: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
    let cell = |id: &str, style: &str, inner: &str| format!("<div id=\"{id}\" class=c style=\"{style}\">{inner}</div>");
    let cells: String = cursor_cells()
        .into_iter()
        .map(|id| match id {
            "url-crosshair" => cell(id, &format!("cursor:url({GIF}) 0 0,crosshair"), id),
            "link" => cell(id, "", "<a href=\"#link\">link</a>"),
            "input" => cell(id, "", "<input type=text value=input>"),
            "scroll" => cell(
                id,
                "cursor:default;overflow:auto;scrollbar-width:none;overscroll-behavior:contain",
                "<div style=\"height:70px\">scroll</div><a href=\"#scroll\" style=\"display:block;height:120px\">more</a>\
                 <div style=\"height:200px\"></div>",
            ),
            "drag" => cell(id, "", "<a href=\"#hit1\" style=\"display:inline-block;width:60px\">drag</a>text"),
            "drag-grab" => cell(id, "cursor:grab", "grab"),
            "switch" => cell(id, "cursor:default", "switch"),
            "nav" => cell(id, "", "<a href=\"/cursor-next\">nav</a>"),
            keyword => cell(keyword, &format!("cursor:{keyword}"), keyword),
        })
        .collect();
    let (w, h) = CURSOR_CELL;
    format!(
        "<!doctype html><title>cursor</title><style>html,body{{margin:0;overflow:hidden}}\
         #g{{display:grid;grid-template-columns:repeat({CURSOR_COLS},{w}px);grid-auto-rows:{h}px}}\
         .c{{box-sizing:border-box;border:1px solid #888;overflow:hidden;font:11px monospace;user-select:none}}\
         .c a{{display:block;height:100%}}.c input{{box-sizing:border-box;width:100%;height:100%}}\
         #drag a{{display:inline-block}}#drag-grab:active{{cursor:grabbing !important}}</style>\
         <script>document.documentElement.style.zoom = 1 / devicePixelRatio;</script>\
         <div id=g>{cells}</div><script>\
         let down = null, hit = 1;\
         const cellOf = e => {{ const c = e.target.closest ? e.target.closest('.c') : null; return c ? c.id : '-'; }};\
         const beacon = (t, c) => fetch('/m?c=' + c + '&t=' + t);\
         addEventListener('mousemove', e => beacon('move', cellOf(e)));\
         addEventListener('mousedown', e => {{ down = cellOf(e); beacon('mousedown', down); }});\
         addEventListener('mouseup', e => {{ beacon('mouseup', down || cellOf(e)); down = null; }});\
         const a = document.querySelector('#drag a');\
         a.addEventListener('click', () => setTimeout(() => {{ a.href = '#hit' + (++hit); }}, 0));\
         document.getElementById('scroll').addEventListener('scroll', () => beacon('scroll', 'scroll'));\
         const sw = document.getElementById('switch'); let armed = false;\
         sw.addEventListener('mousemove', () => {{ armed = true; }});\
         document.addEventListener('visibilitychange', () => {{\
           if (armed && document.visibilityState === 'hidden') sw.style.cursor = 'wait';\
         }});</script>"
    )
}

/// The `asks` stage's buttons, each `(id, top)`: 120 x 30 CSS px at left 10, which `asks::button` clicks the middle of.
pub(crate) const ASKS_BUTTONS: [(&str, u32); 4] = [("alert", 10), ("confirm", 50), ("prompt", 90), ("later", 130)];

/// The page of the `asks` stage: one button per script dialog, each beaconing what the dialog returned to `/m` (`alert
/// done`, `confirm false`, `prompt probe`); `later` fires its alert 1.5 s after the click (`later start`, then `later
/// done`), so the tab can be left first. `guard` installs a `beforeunload` guard, and the page beacons `load` with its
/// query. Zoomed by `1 / devicePixelRatio` as the cursor page is, so a CSS pixel is a window pixel on every engine.
pub(crate) fn asks_page(query: &str, guard: bool) -> String {
    let buttons: String =
        ASKS_BUTTONS.iter().map(|(id, top)| format!("<div id={id} class=b style=\"top:{top}px\">{id}</div>")).collect();
    let guard =
        if guard { "onbeforeunload = e => { e.preventDefault(); e.returnValue = 'x'; return 'x'; };" } else { "" };
    format!(
        "<!doctype html><title>asks</title><style>html,body{{margin:0;overflow:hidden}}\
         .b{{position:absolute;left:10px;width:120px;height:30px;border:1px solid #888;font:12px monospace}}</style>\
         <script>document.documentElement.style.zoom = 1 / devicePixelRatio;</script>{buttons}<script>\
         const m = (t, c) => fetch('/m?t=' + t + '&c=' + encodeURIComponent(c));\
         m('load', '{query}'); {guard}\
         const on = (id, f) => document.getElementById(id).addEventListener('click', f);\
         on('alert', () => {{ alert('hello'); m('alert', 'done'); }});\
         on('confirm', () => m('confirm', confirm('sure?')));\
         on('prompt', () => m('prompt', prompt('name?', 'dflt')));\
         on('later', () => setTimeout(() => {{ m('later', 'start'); alert('later'); m('later', 'done'); }}, 1500));\
         </script>"
    )
}

/// The `asks` stage's `nav-dialog` row: `jump_page(to)` sends itself on to `to` once loaded (a navigation the page
/// starts, as a link or `location` does), and `ARRIVE` alerts from inline script as it loads, then beacons `arrive
/// done`.
pub(crate) fn jump_page(to: &str) -> String {
    let to = to.replace(['\'', '"', '<', '\\'], "");
    format!("<!doctype html><title>jump</title><script>onload = () => setTimeout(() => {{ location.href = '{to}'; }}, 300);</script>")
}

const ARRIVE: &str =
    "<!doctype html><title>arrive</title><script>alert('arrived'); fetch('/m?t=arrive&c=done');</script>";

/// The outer page of the `asks` stage's `frame-nav` row: `select_page`'s select and an iframe on `src` (another
/// origin's `/frgo`), which keeps navigating itself.
pub(crate) fn asks_frame_outer(src: &str) -> String {
    format!(
        "{}<iframe src=\"{}\" style=\"position:absolute;left:300px;top:10px;width:300px;height:100px\"></iframe>",
        select_page("nav"),
        src.replace('"', "")
    )
}

/// The inner page of the `frame-nav` row: beacons `fr <n>` at load and, 2 s later, navigates itself to `n + 1` with
/// `location.href` (a frame's own navigation, as a link or a refreshing widget makes), until `n` is 40.
pub(crate) fn frame_go(query: &str) -> String {
    let n: u32 = query.parse().unwrap_or(1);
    format!(
        "<!doctype html><title>frgo</title><script>fetch('/m?t=fr&c={n}');         if ({n} < 40) setTimeout(() => {{ location.href = '/frgo?{}'; }}, 2000);</script>",
        n + 1
    )
}

/// The page of the `asks` stage's `<select>` rows: one single-choice select at CSS (10, 20), 200 x 30, holding a group
/// `Group` over `alpha` (selected), `bravo`, `charlie` and a disabled `echo`. It beacons `geom <x> <y> <w> <h>` (the
/// select's `getBoundingClientRect()` times `devicePixelRatio`: its place in physical pixels in this page's
/// viewport) at load and on `resize` (and `post <typeof __manifoldPost>` and `answer kept|replaced`, whether
/// `__mfSelectAnswer` survived an assignment: the script's bindings must be out of the page's reach), and again as
/// `rect` on a mousedown on the select, then `input` and `change` with the value, and `key <key> <defaultPrevented>`
/// for each keydown on it (Space as `space`). At load it forges an open of a list `forged` through the page's own
/// `chrome.webview` post where it has one (WebView2) and beacons `forge posted|none`. Not zoomed: the stage reads the
/// geometry from the page, so a page zoom shows. `go` navigates the page itself to `/select?2` 1.5 s after the
/// select is pressed; `frame` is the copy a cross-origin iframe shows (`select_outer`). Every mousedown anywhere in
/// the page beacons `down <x> <y> <target id or tag> <visibilityState> <hasFocus>`, to tell which frame a click
/// reached.
pub(crate) fn select_page(query: &str) -> String {
    let go = if query == "go" {
        "s.addEventListener('mousedown', () => setTimeout(() => { location.href = '/select?2'; }, 1500));"
    } else {
        ""
    };
    format!(
        "<!doctype html><title>select</title><style>html,body{{margin:0;overflow:hidden}}\
             #s{{position:absolute;left:10px;top:20px;width:200px;height:30px;font:12px monospace}}</style>\
             <select id=s><optgroup label=Group><option value=a>alpha<option value=b>bravo<option value=c>charlie</optgroup>\
             <option value=e disabled>echo</select><script>\
             const m = (t, c) => fetch('/m?t=' + t + '&c=' + encodeURIComponent(c));\
             const s = document.getElementById('s');\
             const geom = () => {{ const r = s.getBoundingClientRect(), d = devicePixelRatio;\
             return [r.left, r.top, r.width, r.height].map(v => Math.round(v * d)).join(' '); }};\
             m('load', '{query}'); m('dpr', devicePixelRatio); m('geom', geom()); m('post', typeof __manifoldPost);\
             const f = window.__mfSelectAnswer; try {{ window.__mfSelectAnswer = () => 1; }} catch (x) {{}}\
             m('answer', window.__mfSelectAnswer === f ? 'kept' : 'replaced');\
             const w = window.chrome && chrome.webview;\
             if (w) w.postMessage('open 1 0 0 10 10 -1\\noforged'); m('forge', w ? 'posted' : 'none');\
             addEventListener('resize', () => m('geom', geom()));\
             s.addEventListener('mousedown', () => m('rect', geom()));\
             s.addEventListener('input', () => m('input', s.value));\
             s.addEventListener('change', () => m('change', s.value));\
             s.addEventListener('keydown', e => m('key', (e.key === ' ' ? 'space' : e.key) + ' ' + e.defaultPrevented));\
             addEventListener('mousedown', e => m('down', e.clientX + ' ' + e.clientY + ' ' + (e.target.id || e.target.tagName)\
             + ' ' + document.visibilityState + ' ' + document.hasFocus()), true);{go}</script>"
    )
}

/// The outer page of the `<select>` row in a cross-origin iframe: `src` (another origin's `/select?frame`) in an
/// iframe whose content box starts at CSS (35, 45) (30 + 5 border, 40 + 5 border), 420 x 300. The page is the embedder
/// a hostile site would be: it listens for every `message` and beacons `msg` for each and `leak` for one whose payload
/// holds an option label of the select (`select_page`'s), which a framed select's list must never reach it as. Like
/// `select_page`, it beacons `down <x> <y> <tag> <visibilityState> <hasFocus>` for each mousedown in its own document,
/// and `size <w> <h>` on each resize.
pub(crate) fn select_outer(src: &str) -> String {
    format!(
        "<!doctype html><title>outer</title><body style=\"margin:0\"><iframe src=\"{}\"\
             style=\"position:absolute;left:30px;top:40px;border:5px solid #c33;padding:0;width:420px;height:300px\"></iframe>\
             <script>\
             addEventListener('message', e => {{\
             let s;\
             try {{ s = JSON.stringify(e.data); }} catch (x) {{ s = String(e.data); }}\
             const t = /alpha|bravo|charlie|echo|Group/.test(s) ? 'leak' : 'msg';\
             fetch('/m?t=' + t + '&c=' + encodeURIComponent(s));\
             }});\
             addEventListener('mousedown', e => fetch('/m?t=down&c=' + encodeURIComponent(e.clientX + ' ' + e.clientY + ' '\
             + e.target.tagName + ' ' + document.visibilityState + ' ' + document.hasFocus())), true);\
             addEventListener('resize', () => fetch('/m?t=size&c=' + innerWidth + ' ' + innerHeight));</script>",
        src.replace('"', "")
    )
}

/// The second page of the cursor stage's navigation cell: `wait` all over, so it shows at the point the link was.
pub(crate) const CURSOR_NEXT_PAGE: &str = "<!doctype html><title>cursor-next</title><body style=\"margin:0\">\
<div style=\"position:fixed;top:0;left:0;width:100%;height:100%;cursor:wait\"></div><script>\
addEventListener('mousemove', () => fetch('/m?c=next&t=move'));</script>";

/// The local site: `/` reports keydowns (`/k`), `/plane` scroll positions (`/w`), `/tall` vertical scrolls (`/s`),
/// `/text` a fixed page for the page-text probe (and a still page for `hostrate`), `/animate` a page that changes every
/// frame for `hostrate`, `/data.json` and `/pixel.png` answer with their real content types; `/cursor` (with
/// `/cursor-next` and the beacon `/m`) the `cursor` stage's cell grid, `/slow`, `/color`, `/hop`, `/go`, `/swap` (with
/// `/armed`, `/swapped`), `/spa` (with `/fetched`), `/spa-click` and `/deep` are the `loads` stage's. Everything the
/// page reports lands in `lines`.
pub(crate) struct Site {
    server: http::Server,
    lines: Arc<Mutex<Vec<String>>>,
    /// Every request target the server has answered, in order.
    requests: Arc<Mutex<Vec<String>>>,
}

impl Site {
    pub(crate) fn start() -> io::Result<Site> {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let log = lines.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(4, 4, image::Rgb([0xd7, 0xa2, 0x4a]))
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(io::Error::other)?;
        let png = png.into_inner();
        let server = http::Server::start(Arc::new(move |request_line: &str| {
            let target = request_line.split(' ').nth(1).unwrap_or("");
            seen.lock().unwrap_or_else(PoisonError::into_inner).push(target.to_owned());
            let path = target.split_once('?').map_or(target, |(p, _)| p);
            let query = url_query(target).to_string();
            let param = |k: &str| query_param(&query, k, true).unwrap_or_default();
            let note = |line: String| log.lock().unwrap_or_else(PoisonError::into_inner).push(line);
            match path {
                "/k" => {
                    note(format!("code={} key={} kc={}", param("code"), param("key"), param("kc")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/c" => {
                    note(format!("click d={} sel={}", param("d"), param("s")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/clicks" => response("200 OK", &[], "text/html", CLICKS.as_bytes()),
                "/v" => {
                    note(if query.contains("e=") {
                        format!("frame saw {}", param("e"))
                    } else {
                        format!("typed v={}", param("v"))
                    });
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/frame" => response("200 OK", &[], "text/html", FRAME.as_bytes()),
                // The outer page of the iframe probe: `src` (another origin's `/frame`) fills the window.
                "/outer" => {
                    let html = format!(
                        "<!doctype html><title>outer</title><body style=\"margin:0\"><iframe src=\"{}\" style=\"border:0;width:100%;height:400px\"></iframe>",
                        param("src").replace('"', "")
                    );
                    response("200 OK", &[], "text/html", html.as_bytes())
                }
                "/s" => {
                    note(format!("{} y={}", param("e"), param("y")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/w" => {
                    note(format!("wheel {} {}", param("x"), param("y")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/m" => {
                    note(format!("{} {}", param("t"), param("c")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/cursor" => response("200 OK", &[], "text/html", cursor_page().as_bytes()),
                "/asks" => response(
                    "200 OK",
                    &[],
                    "text/html",
                    asks_page(&query, !matches!(query.as_str(), "2" | "plain")).as_bytes(),
                ),
                "/select" => response("200 OK", &[], "text/html", select_page(&query).as_bytes()),
                "/askframe" => response("200 OK", &[], "text/html", asks_frame_outer(&param("src")).as_bytes()),
                "/jump" => response("200 OK", &[], "text/html", jump_page(&param("to")).as_bytes()),
                "/arrive" => response("200 OK", &[], "text/html", ARRIVE.as_bytes()),
                "/frgo" => response("200 OK", &[], "text/html", frame_go(&query).as_bytes()),
                "/selouter" => response("200 OK", &[], "text/html", select_outer(&param("src")).as_bytes()),
                "/cursor-next" => response("200 OK", &[], "text/html", CURSOR_NEXT_PAGE.as_bytes()),
                "/data.json" => response("200 OK", &[], "application/json", br#"{"probe": [1, 2, 3]}"#),
                "/pixel.png" => response("200 OK", &[], "image/png", &png),
                "/plane" => response("200 OK", &[], "text/html", PLANE.as_bytes()),
                "/text" => response("200 OK", &[], "text/html", TEXT.as_bytes()),
                "/animate" => response("200 OK", &[], "text/html", ANIMATE.as_bytes()),
                "/tall" => response("200 OK", &[], "text/html", TALL.as_bytes()),
                // The loads stage's pages. `/slow` holds its headers back, so a second load lands while it is pending.
                // `s` sets the wait (default 4 s), `c` makes it a full-window colour page.
                "/slow" => {
                    sleep(Duration::from_secs(param("s").parse().unwrap_or(4)));
                    let c = param("c");
                    if c.is_empty() {
                        response("200 OK", &[], "text/html", PAGE.as_bytes())
                    } else {
                        let page = format!("<!doctype html><body style='margin:0;height:100vh;background:#{c}'>");
                        response("200 OK", &[], "text/html", page.as_bytes())
                    }
                }
                // A full-window colour, or with `w` an N CSS px square of it at the top left, on white.
                "/color" => {
                    let (c, w) = (param("c"), param("w"));
                    let page = if w.is_empty() {
                        format!("<!doctype html><body style='margin:0;height:100vh;background:#{c}'>")
                    } else {
                        format!(
                            "<!doctype html><body style='margin:0;background:#fff'>\
                             <div style='width:{w}px;height:{w}px;background:#{c}'></div>"
                        )
                    };
                    response("200 OK", &[], "text/html", page.as_bytes())
                }
                // An iframe that navigates itself a second after load.
                "/hop" => {
                    let page = "<!doctype html><body><iframe src='/color?c=00ff00'></iframe><script>\
                                setTimeout(() => { document.querySelector('iframe').contentWindow.location.href = \
                                '/color?c=ff00ff'; }, 1000)</script>";
                    response("200 OK", &[], "text/html", page.as_bytes())
                }
                // The page itself starts a slow top-level load a second after load.
                "/go" => {
                    let page =
                        "<!doctype html><body>go<script>setTimeout(() => { location.href = '/slow'; }, 1000)</script>";
                    response("200 OK", &[], "text/html", page.as_bytes())
                }
                // The page binds a new body once `/slow` has been requested, so the old document sends `HeadParsed`
                // while that load is pending (once: libservo passes on a load status only when it
                // changes).
                "/swap" => {
                    let page = "<!doctype html><body>swap<script>let done = false; \
                                const t = setInterval(async () => { \
                                if (done || await (await fetch('/armed')).text() !== '1') return; \
                                done = true; clearInterval(t); const b = document.createElement('body'); \
                                b.textContent = 'swapped'; document.documentElement.replaceChild(b, document.body); \
                                fetch('/swapped'); }, 100)</script>";
                    response("200 OK", &[], "text/html", page.as_bytes())
                }
                "/armed" => {
                    let armed = seen.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|t| t == "/slow");
                    response("200 OK", &[], "text/plain", if armed { b"1" } else { b"0" })
                }
                "/swapped" => response("204 No Content", &[], "text/plain", b""),
                // A page that, a second after load (a pushState during the load reads as a redirect), pushes an
                // entry and then fetches `/slow`, reporting the reply at `/fetched`. `/spa-click` pushes it in a click.
                "/spa" => {
                    let page = "<!doctype html><body>spa<script>onload = () => setTimeout(() => { \
                                history.pushState({}, '', '/spa2'); \
                                fetch('/slow').then(() => fetch('/fetched')); }, 1000);</script>";
                    response("200 OK", &[], "text/html", page.as_bytes())
                }
                "/spa-click" => {
                    let page =
                        "<!doctype html><body>spa<script>onclick = () => history.pushState({}, '', '/spa2');</script>";
                    response("200 OK", &[], "text/html", page.as_bytes())
                }
                "/fetched" => response("204 No Content", &[], "text/plain", b""),
                // A chain of pages, each loading the next a moment after load, whose last steps back to the first:
                // past Servo's 20 kept entries, so that entry was discarded and the Back refetches it. That refetch
                // waits 4 s. `no-store` keeps WebView2 from serving the Back from its caches.
                "/deep" => {
                    const LAST: u32 = 22;
                    let again =
                        seen.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|t| *t == target).count();
                    let n: u32 = param("n").parse().unwrap_or(1);
                    let script = if again > 1 {
                        sleep(Duration::from_secs(4));
                        String::new()
                    } else if n < LAST {
                        format!("location.href = '/deep?n={}'", n + 1)
                    } else {
                        format!("history.go(-{})", LAST - 1)
                    };
                    let page = format!(
                        "<!doctype html><body>deep {n}<script>onload = () => setTimeout(() => {{ {script} }}, 100);</script>"
                    );
                    response("200 OK", &[("Cache-Control", "no-store")], "text/html", page.as_bytes())
                }
                _ => response("200 OK", &[], "text/html", PAGE.as_bytes()),
            }
        }))?;
        Ok(Site { server, lines, requests })
    }

    /// The requests so far for `target` (path and query, as the browser sent it).
    pub(crate) fn hits(&self, target: &str) -> usize {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|t| *t == target).count()
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.base())
    }

    pub(crate) fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Waits until the page has reported at least `n` lines starting with `prefix`, or `limit` passes.
    pub(crate) fn wait_for(&self, prefix: &str, n: usize, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if self.lines().iter().filter(|l| l.starts_with(prefix)).count() >= n {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(100));
        }
    }
}

/// The view kinds this process's stage reads, once `views` has been called.
static VIEWS_READ: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// The view kinds to run: `VIEWS` (space separated), else `ENGINE`, default `webview2`.
pub(crate) fn views() -> Vec<String> {
    VIEWS_READ
        .get_or_init(|| {
            let chosen =
                std::env::var("VIEWS").or_else(|_| std::env::var("ENGINE")).unwrap_or_else(|_| "webview2".into());
            chosen.split_whitespace().map(str::to_owned).collect()
        })
        .clone()
}

/// The view kinds `views` returned, if the stage asked: its closing line names them.
pub(crate) fn views_read() -> Option<&'static [String]> {
    VIEWS_READ.get().map(Vec::as_slice)
}

/// The one engine a single-engine stage drives: the first of `views()`.
pub(crate) fn engine() -> String {
    views().into_iter().next().unwrap_or_else(|| "webview2".to_owned())
}

/// scripts' seed step: `PROFILE/settings.json` starting tabs on `view_kind`, and `PROFILE/session.mnf` built from
/// `nodes` with `--import-json`.
pub(crate) fn seed(exe: &Path, profile: &Path, view_kind: &str, nodes: &[Value]) -> io::Result<()> {
    seed_settings(profile, view_kind, "")?;
    import_session(exe, profile, nodes)
}

/// The profile's session becomes a fresh import of `nodes` (any earlier `session.mnf*` is removed first).
pub(crate) fn import_session(exe: &Path, profile: &Path, nodes: &[Value]) -> io::Result<()> {
    for entry in fs::read_dir(profile)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with("session.mnf") {
            fs::remove_file(entry.path())?;
        }
    }
    let seed = profile.join("seed.json");
    fs::write(&seed, json!({ "nodes": nodes }).to_string())?;
    let status = Command::new(exe)
        .arg("--import-json")
        .arg(&seed)
        .arg("--out")
        .arg(profile.join("session.mnf"))
        .stdout(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("--import-json exited with {status}")))
    }
}

/// The id of the Default jar card in the session file `session`, read with `exe --dump`: its stdout is header lines,
/// then the pretty JSON document, which starts at the first line beginning with `{`.
pub(crate) fn default_jar_id(exe: &Path, session: &Path) -> io::Result<String> {
    let out = Command::new(exe).arg("--dump").arg(session).stdout(Stdio::piped()).stderr(Stdio::null()).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let json = text.lines().skip_while(|l| !l.starts_with('{')).collect::<Vec<_>>().join(
        "
",
    );
    let doc: Value = serde_json::from_str(&json).map_err(io::Error::other)?;
    doc["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|n| n["type"] == JAR && n["is_default"] == true)
        .and_then(|n| n["id"].as_str().map(str::to_owned))
        .ok_or_else(|| io::Error::other(format!("no Default jar in {}", session.display())))
}

/// The Default jar card a seed carries so its id is known before the app runs (`default_jar_id`); a seed without one
/// gets a Default with an id of the app's choosing at startup.
pub(crate) fn default_jar_node() -> Value {
    json!({"id": "d", "type": JAR, "name": "Default", "is_default": true, "pos": [300.0, 0.0]})
}

pub(crate) fn tab_node(url: Option<&str>, view_kind: &str) -> Value {
    let mut node = json!({"id": "t1", "type": TAB, "view_kind": view_kind, "pos": [0.0, 0.0]});
    if let Some(url) = url {
        node["url"] = json!(url);
    }
    node
}

/// Quits the instance and counts a refusal to exit as a failure.
pub(crate) fn quit(inst: &mut Instance, label: &str) {
    if let Err(e) = inst.quit(QUIT_TIMEOUT) {
        println!("FAIL: {label}: {e}");
        note_failure();
    }
}

/// Runs `body`; an I/O error (a timeout, a dead instance) is a failure, not a crash.
pub(crate) fn guarded(label: &str, body: impl FnOnce() -> io::Result<()>) {
    if let Err(e) = body() {
        println!("FAIL: {label}: {e}");
        note_failure();
    }
}

/// The per-view probe skeleton. For each of `views()`: a section `{stage}-{view}` and a guard labelled `{view}
/// {stage}`; `prepare` (starts a site, say) gives its own state and the tabs to seed `appdata-{view}` with; an instance
/// is launched on that profile (log `{stage}-{view}.log`) and handed to `body` with the state. `body` quits it.
pub(crate) fn for_each_view<S>(
    stage: &str,
    exe: &Path,
    work: &Path,
    prepare: impl Fn(&str) -> io::Result<(S, Vec<Value>)>,
    body: impl Fn(&str, &mut Instance, &S) -> io::Result<()>,
) {
    for view in views() {
        let _t = Section::start(&format!("{stage}-{view}"));
        guarded(&format!("{view} {stage}"), || {
            let (state, nodes) = prepare(&view)?;
            let profile = work.join(format!("appdata-{view}"));
            seed(exe, &profile, &view, &nodes)?;
            let mut inst = Instance::launch(exe, &profile, work, &format!("{stage}-{view}.log"))?;
            body(&view, &mut inst, &state)
        });
    }
}

pub(crate) fn page_kind(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    let site = Site::start().map_err(|e| io::Error::other(format!("site: {e}")))?;
    // path -> the card it must become (the type; `;loaded` on a live tab).
    let cases =
        [("/data.json", "application/json"), ("/pixel.png", "image/png"), ("/", "application/vnd.manifold.tab;loaded")];
    for view in views() {
        for (path, want) in cases {
            let name = format!("{view}{}", path.replace(['/', '.'], "-"));
            let _t = Section::start(&format!("page-kind-{name}"));
            guarded(&format!("{view} {path}"), || {
                let profile = work.join(format!("appdata-{name}"));
                seed(exe, &profile, &view, &[tab_node(Some(&site.url(path)), &view)])?;
                let mut inst = Instance::launch(exe, &profile, work, &format!("{name}.log"))?;
                inst.send("WAITTABS")?;
                let labels = |s: &State| -> String {
                    s.cards()
                        .iter()
                        .filter_map(|c| c["id"].as_str())
                        .map(|id| s.label(id))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                // The detection runs when the load finishes, after the tab spawns: export until the card is what it
                // should become (the last export, if it never is, fails the check below).
                let state = inst.export_until(&format!("state-{name}"), |s| labels(s) == want)?;
                quit(&mut inst, &name);
                check_eq(&format!("{view} {path} becomes {want}"), want.to_string(), labels(&state));
                Ok(())
            });
        }
    }
    Ok(())
}

/// CSS px a wheel notch must scroll: Edge's 100, within `NOTCH_SLACK` of the distance expected.
const NOTCH_PX: i64 = 100;
const NOTCH_SLACK: f64 = 0.1;

/// The wheel probe's steps: a command, the move (CSS px right, down) it must scroll the page by, and whether that
/// distance is checked or only its direction. A pixel scroll's distance depends on the display scale.
const WHEEL_STEPS: [(&str, (i64, i64), bool); 4] = [
    ("WHEEL 300 200 -2 0", (2 * NOTCH_PX, 0), true),
    ("WHEEL 300 200 1 0", (-NOTCH_PX, 0), true),
    ("WHEEL 300 200 0 -3", (0, 3 * NOTCH_PX), true),
    ("SCROLL 300 200 0 120", (0, -1), false),
];

/// Whether `view`'s notch is Edge's 100 CSS px. WebKitGTK's is its own (101 px across, 83 down in a run of
/// 2026-11-08, which fits GTK's viewport^(2/3) per notch; PARKED "WebKitGTK wheel distance"), so it checks only
/// direction.
fn notch_is_edges(view: &str) -> bool {
    view != "webkit"
}

pub(crate) fn wheel(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    for_each_view(
        "wheel",
        exe,
        work,
        |view| {
            let site = Site::start()?;
            let nodes = vec![tab_node(Some(&site.url("/plane")), view)];
            Ok((site, nodes))
        },
        |view, inst, site| {
            inst.settle()?;
            inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the /plane page to load", || site.hits("/plane") > 0)?;
            // A wheel event sent before Tab view is drawn goes nowhere.
            inst.export_until(&format!("tabview-{view}"), State::tab_view)?;
            // CEF drops a wheel sent before the view's first frame at Tab view's size.
            inst.send("WAITIDLE")?;
            let settled = |n: usize| -> Option<(i64, i64)> {
                let line = site.lines().into_iter().filter(|l| l.starts_with("wheel ")).nth(n)?;
                let mut parts = line["wheel ".len()..].split(' ').map(|v| v.parse().ok());
                Some((parts.next()??, parts.next()??))
            };
            let mut before = (0, 0);
            for (n, (command, want, distance)) in WHEEL_STEPS.into_iter().enumerate() {
                inst.send(command)?;
                inst.barrier()?;
                // Each scroll reports once it settles; the next must not start before it has.
                site.wait_for("wheel ", n + 1, Duration::from_secs(20));
                let at = settled(n);
                let moved = at.map(|at| (at.0 - before.0, at.1 - before.1));
                let exact = distance && notch_is_edges(view);
                // Per axis: within `NOTCH_SLACK` of the move, or the same way (not at all where none is asked).
                let fits = |want: i64, got: i64| {
                    if exact {
                        (got - want).abs() as f64 <= NOTCH_SLACK * want.abs().max(NOTCH_PX) as f64
                    } else {
                        got.signum() == want.signum()
                    }
                };
                let ok = moved.is_some_and(|m| fits(want.0, m.0) && fits(want.1, m.1));
                let shown = if exact { format!("{want:?}") } else { format!("the way of {want:?}") };
                if !check(&format!("wheel {view}: {command} scrolls by {shown} (got {moved:?}, at {at:?})"), ok) {
                    for l in site.lines() {
                        println!("    page: {l}");
                    }
                    break;
                }
                before = at.unwrap_or(before);
            }
            quit(inst, view);
            Ok(())
        },
    );
    Ok(())
}

/// What the page should log for each key sent, per view kind. CEF sends no DOM `code`, and its modifier keyCode is the
/// side-specific VK_LSHIFT (160) where WebView2 sends the generic VK_SHIFT (16). Servo gets no `key` for a key that
/// types text (`key_to_servo_key` sends `Unidentified`, and the page then reads keyCode 0).
fn expected_keys(view: &str) -> Vec<&'static str> {
    match view {
        "cef" => vec![
            "key=Enter kc=13",
            "key=ArrowLeft kc=37",
            "key=Shift kc=160",
            "key=7 kc=55",
            "key=PageDown kc=34",
            "key=a kc=65",
        ],
        "servo" => vec![
            "code=Enter key=Enter kc=13",
            "code=ArrowLeft key=ArrowLeft kc=37",
            "code=ShiftLeft key=Shift kc=16",
            "code=Digit7 key=Unidentified kc=0",
            "code=PageDown key=PageDown kc=34",
            "code=KeyA key=Unidentified kc=0",
        ],
        _ => vec![
            "code=Enter key=Enter kc=13",
            "code=ArrowLeft key=ArrowLeft kc=37",
            "code=ShiftLeft key=Shift kc=16",
            "code=Digit7 key=7 kc=55",
            "code=PageDown key=PageDown kc=34",
            "code=KeyA key=a kc=65",
        ],
    }
}

pub(crate) fn key(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    for_each_view(
        "key",
        exe,
        work,
        |view| {
            let site = Site::start()?;
            let nodes = vec![tab_node(Some(&site.url("/")), view)];
            Ok((site, nodes))
        },
        |view, inst, site| {
            inst.settle()?;
            inst.step(&["GRAPHDOWN", "GRAPHOPEN"], "the page to load", || site.hits("/") > 0)?;
            // Each command draws a frame, and the view change needs one.
            inst.export_state(&format!("state-{view}"))?;
            inst.send("CLICK 300 200")?;
            inst.send("WAITIDLE")?;
            // Out to the Graph and back (the tab hidden and shown): keys still reach the page without a new click.
            inst.send("ESCAPE")?;
            inst.export_until(&format!("graph-{view}"), |s| !s.tab_view())?;
            inst.send("GRAPHOPEN")?;
            inst.export_until(&format!("tabview-{view}"), State::tab_view)?;
            inst.send("WAITIDLE")?;
            for k in ["Enter", "ArrowLeft", "ShiftLeft", "Digit7", "PageDown", "KeyA"] {
                inst.send(&format!("KEYPAGE {k}"))?;
            }
            site.wait_for("", 6, Duration::from_secs(30));
            quit(inst, view);
            // CEF sends no `code`: drop it from what the page logged.
            let got: Vec<String> =
                site.lines().into_iter().map(|l| if view == "cef" { l.replacen("code= ", "", 1) } else { l }).collect();
            let want = expected_keys(view);
            if !check(&format!("{view}: {} keys as expected", got.len()), got == want) {
                println!("  the page logged:");
                for l in &got {
                    println!("    {l}");
                }
                println!("  expected:");
                for l in &want {
                    println!("    {l}");
                }
            }
            Ok(())
        },
    );
    Ok(())
}

/// The host logs (`manifold-<tab>-<pid>.log`) the case's own TEMP holds.
pub(crate) fn host_logs(tmp: &Path) -> Vec<PathBuf> {
    fs::read_dir(tmp)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name().to_string_lossy().starts_with("manifold-") && e.path().extension().is_some_and(|x| x == "log")
        })
        .map(|e| e.path())
        .collect()
}

/// "<tab card count> <all loaded> <focused_url>" of one export.
fn tab_state(s: &State) -> (usize, bool, String) {
    let tabs: Vec<&Value> = s.cards().into_iter().filter(|c| c["type"] == TAB).collect();
    (tabs.len(), tabs.iter().all(|c| c["loaded"].as_bool() == Some(true)), s.focused_url().to_string())
}

pub(crate) fn bad_url(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    for view in views() {
        // garbage: a stored url that is not one; missing: none (the host gets VIEW_INITIAL_URL="").
        for (name, url) in [("garbage", Some("not a url")), ("missing", None)] {
            let _t = Section::start(&format!("bad-url-{view}-{name}"));
            let label = format!("{view} {name}");
            guarded(&label, || {
                let dir = work.join(format!("{view}-{name}"));
                let tmp = dir.join("tmp");
                fs::create_dir_all(&tmp)?;
                let profile = dir.join("appdata");
                seed(exe, &profile, &view, &[tab_node(url, &view)])?;
                let tmp_s = tmp.display().to_string();
                let mut inst = Instance::launch_env(exe, &profile, &dir, "log", &[("TEMP", &tmp_s), ("TMP", &tmp_s)])?;
                // Imported tabs sleep, so GRAPHDOWN (focus the first card) and GRAPHOPEN wake it, once the graph's
                // first layout is done (WAITIDLE).
                for line in ["WAITTABS", "WAITIDLE", "GRAPHDOWN", "GRAPHOPEN"] {
                    inst.send(line)?;
                }
                // Poll until the tab is loaded on about:blank, within STEP_TIMEOUT. A host that panics never gets
                // there: CRASH_LIMIT respawns it up to 3 times, then the tab fails.
                let mut got = (0, false, String::new());
                let mut exports = 0;
                let deadline = Instant::now() + STEP_TIMEOUT;
                while Instant::now() < deadline {
                    exports += 1;
                    match inst.export_state(&format!("s{exports}")) {
                        Ok(s) => got = tab_state(&s),
                        Err(e) => {
                            println!("  export {exports}: {e}");
                            break;
                        }
                    }
                    if got == (1, true, "about:blank".to_string()) {
                        break;
                    }
                    sleep(Duration::from_millis(250));
                }
                quit(&mut inst, &label);
                let paths = host_logs(&tmp);
                paths.iter().for_each(|p| register_log(p));
                let logs: Vec<String> = paths.iter().filter_map(|p| fs::read_to_string(p).ok()).collect();
                check(&format!("{label}: the host wrote a log"), !logs.is_empty());
                check(
                    &format!("{label}: the host fell back to about:blank"),
                    logs.iter().any(|l| l.contains("opening about:blank")),
                );
                check_eq(
                    &format!("{label}: the host did not panic"),
                    0,
                    logs.iter().map(|l| l.matches("panicked").count()).sum(),
                );
                check(&format!("{label}: the tab ends loaded (after {exports} exports)"), got.0 == 1 && got.1);
                check_eq(&format!("{label}: the tab ends on about:blank"), "about:blank".to_string(), got.2.clone());
                Ok(())
            });
        }
    }
    Ok(())
}

pub(crate) fn failed_spawn(ctx: &mut Ctx) -> io::Result<()> {
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    let _t = Section::start("failed-spawn");
    guarded("failed-spawn", || {
        // The failure is forced by running a copy of the exe with a view host beside it that Windows refuses to
        // start: a host beside the exe runs as it stands (`view_binary_path`), so the spawn reaches the OS and fails
        // there. The host is the real one with its PE magic zeroed (`unloadable_copy`), so it still carries this
        // build's protocol number; a file that is not a host at all carries none, and the app would refuse it before
        // spawning (Unavailable), which is another path. With no host beside the exe the app falls back to the host it
        // extracted into `engine-hosts/`, which `--profile-dir` does not redirect (it is the user's real data dir,
        // `profile::view_data_dir`) and which exists on any machine that has run the app, so the spawn succeeded and
        // the stage proved nothing.
        let bin = work.join("bin");
        fs::create_dir_all(&bin)?;
        let lone = bin.join("manifold.exe");
        fs::copy(exe, &lone)?;
        let webview2 = WEBVIEW2.file_name(Os::here());
        fs::write(bin.join(&webview2), unloadable_copy(&exe.with_file_name(&webview2))?)?;
        let profile = work.join("appdata");
        seed(&lone, &profile, "webview2", &[])?;
        let mut inst = Instance::launch(&lone, &profile, work, "log")?;
        let snap = |inst: &mut Instance, name: &str| -> io::Result<(usize, String, String)> {
            let s = inst.export_state(name)?;
            let first = s.cards().first().and_then(|c| c["id"].as_str()).map(str::to_owned);
            Ok((
                s.cards().len(),
                first.clone().unwrap_or_else(|| "-".into()),
                first.map_or("-".into(), |id| s.label(&id)),
            ))
        };
        for line in ["NEWTAB", "WAITTABS", "SLEEP 2"] {
            inst.send(line)?;
        }
        let (n1, id1, label1) = snap(&mut inst, "s1")?;
        for line in ["NEWTAB", "WAITTABS", "SLEEP 2"] {
            inst.send(line)?;
        }
        let (n2, id2, _) = snap(&mut inst, "s2")?;
        for line in ["GRAPHRIGHT", "GRAPHOPEN", "SLEEP 2"] {
            inst.send(line)?;
        }
        let (n3, id3, _) = snap(&mut inst, "s3")?;
        quit(&mut inst, "failed-spawn");
        let log = fs::read_to_string(&inst.log).unwrap_or_default();
        check(
            "the spawn reached the OS and failed there, not refused before it",
            log.contains("spawn tab failed for") && log.contains("(os error ") && !log.contains("is unavailable"),
        );
        check_eq("a failed startup Root spawn leaves one card", 1, n1);
        check_eq("it is a tab that is not loaded", TAB.to_string(), label1);
        check_eq("a New spawn failing for the same intent stays one card", 1, n2);
        check_eq("and it is the same card", id1.clone(), id2);
        check_eq("Retry keeps the card count", 1, n3);
        check_eq("Retry keeps the card id", id1, id3);
        Ok(())
    });
    Ok(())
}

/// `host`'s bytes with its PE optional header's magic zeroed (`unloadable`), or an error naming a host that is not a
/// PE image.
fn unloadable_copy(host: &Path) -> io::Result<Vec<u8>> {
    unloadable(fs::read(host)?).ok_or_else(|| io::Error::other(format!("{} is not a PE image", host.display())))
}

/// `image` with its PE optional header's magic zeroed, or `None` when it is not a PE image. Windows refuses to start
/// it ("%1 is not a valid Win32 application", os error 193; checked 2026-10-28), while the app still reads its
/// protocol number: `host_protocol` finds the section table by the optional header's size, never by its magic.
fn unloadable(mut image: Vec<u8>) -> Option<Vec<u8>> {
    let pe = usize::try_from(u32::from_le_bytes(image.get(0x3C..0x40)?.try_into().ok()?)).ok()?;
    if image.get(pe..pe.checked_add(4)?)? != b"PE\0\0".as_slice() {
        return None;
    }
    image.get_mut(pe + 24..pe + 26)?.fill(0);
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cursor page has one cell per CSS keyword, its id the keyword, plus the eight cells of the stage's other
    /// parts; the grid holds them all, and the second page answers the navigation cell.
    #[test]
    fn the_cursor_page_has_a_cell_per_keyword() {
        let page = cursor_page();
        for cursor in manifold_view_protocol::PageCursor::ALL {
            assert!(page.contains(&format!("id=\"{}\"", cursor.css_name())), "no cell for {}", cursor.css_name());
        }
        let extras = ["url-crosshair", "link", "input", "scroll", "nav", "drag", "drag-grab", "switch"];
        for id in extras {
            assert!(page.contains(&format!("id=\"{id}\"")), "no cell {id}");
        }
        let cells = cursor_cells();
        assert_eq!(cells.len(), manifold_view_protocol::PageCursor::ALL.len() + extras.len());
        assert!(cells.len() <= CURSOR_COLS * 6, "{} cells overflow the visible grid", cells.len());
        assert!(CURSOR_NEXT_PAGE.contains("cursor:wait"));
    }

    /// The copy differs from the image only in the PE optional header's magic, and a file that is not a PE image is
    /// refused, so the stage fails loudly instead of running a host that still starts.
    #[test]
    fn an_unloadable_copy_zeroes_only_the_pe_magic() {
        let mut image = vec![0u8; 0x40];
        image[..2].copy_from_slice(b"MZ");
        image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        image.extend_from_slice(b"PE\0\0");
        image.extend_from_slice(&[0x11; 20]); // the COFF header
        image.extend_from_slice(&0x20Bu16.to_le_bytes()); // the optional header's magic (PE32+)
        image.extend_from_slice(&[0x22; 30]);
        let copy = unloadable(image.clone()).expect("a PE image");
        assert_eq!(copy.len(), image.len());
        let changed: Vec<usize> = (0..image.len()).filter(|&at| copy[at] != image[at]).collect();
        assert_eq!(changed, [0x40 + 24, 0x40 + 25]);
        assert_eq!(copy[0x58..0x5A], [0, 0]);
        assert_eq!(unloadable(b"not a program".to_vec()), None);
        let mut no_signature = image.clone();
        no_signature[0x40] = b'X';
        assert_eq!(unloadable(no_signature), None, "no PE signature");
        assert_eq!(unloadable(image[..0x40 + 25].to_vec()), None, "cut inside the magic");
    }
}
