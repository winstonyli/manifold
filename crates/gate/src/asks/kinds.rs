//! The page-asks kinds' shared site and drive helpers (spec docs/superpowers/specs/2026-12-04-page-asks-files-
//! permissions-signin-design.md, "Gate"; plan docs/superpowers/plans/2026-12-17-page-asks-phase3.md, Task 10). One
//! server answers on two sites, `localhost` and the IP it listens on, so a navigation from one to the other changes
//! process on a site-isolating engine. Its pages (`/file`, `/perm`, `/capture`, `/plain`, and `/auth`, which answers
//! 401 with `WWW-Authenticate: Basic realm="gate"` until `Authorization` is `u:p`) beacon what the page saw to `/m`,
//! each line ending ` @<hostname>`: `load` as the head runs, and `ready` once the loaded page has drawn two frames, the
//! first moment a click reaches it (CEF drops input to a new page that hasn't drawn yet); the sign-in answers are
//! logged as `auth valid=<bool>`, read from the request head (`http::Server::start_head`). The `file`, `permission` and
//! `signin` modules drive them.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use manifold_view_protocol::host_env::ENV_FAKE_MEDIA;

use crate::http::{self, response};
use crate::instance::{poll, Instance};
use crate::probes::default_jar_node;
use crate::state::{State, CHROME_HEIGHT};
use crate::suggest::query_param;

use super::{bring_up, launch_seeded, Run};

/// `Authorization` for `u:p`, the one the site accepts.
const AUTH_OK: &str = "Basic dTpw";
/// The sign-in the gate types.
pub(super) const USER: &str = "u";
pub(super) const PASSWORD: &str = "p";

/// The toasts the hosts' refusals show (`Refusal::Picker`, `Refusal::ScreenShare`).
pub(super) const PICKER_TOAST: &str = "This kind of file picker isn't supported in this engine yet";
pub(super) const SCREEN_TOAST: &str = "Screen sharing isn't supported yet";

/// A point off the dialog, a pane corner clear of the centred ask: the pointer rests here while an ask appears, so the
/// guard's first frames see it off every button.
pub(super) const OFF_DIALOG: (f64, f64) = (20.0, CHROME_HEIGHT + 20.0);

const HEAD: &str = r#"<!doctype html><title>kinds</title><style>html,body{margin:0;overflow:hidden}
.b{position:absolute;left:10px;width:120px;height:30px;border:1px solid #888;font:12px monospace}
input{position:absolute;left:10px;width:200px;height:30px}</style>
<script>document.documentElement.style.zoom = 1 / devicePixelRatio;
const m=(t,c)=>fetch('/m?t='+encodeURIComponent(t)+'&c='+encodeURIComponent(c+' @'+location.hostname)).catch(()=>{});
const on=(id,f)=>document.getElementById(id).addEventListener('click',f);
const err=e=>e.name+': '+e.message;
addEventListener('error',e=>m('jserr',e.message));
m('load',location.host);
addEventListener('load',()=>requestAnimationFrame(()=>requestAnimationFrame(()=>m('ready',location.host))));</script>"#;

/// Two file inputs (`f1`: images, `f3`: a folder), each beaconing `click` (so a missed ask tells a lost click from a
/// refused chooser), `change` (its files as `name:size`) and `cancel`.
const FILE_BODY: &str = r#"<input type=file accept="image/*" id=f1 style="top:10px">
<input type=file webkitdirectory id=f3 style="top:50px">
<script>for (const i of document.querySelectorAll('input')) {
  i.addEventListener('click', ()=>m('click', i.id));
  i.addEventListener('change', ()=>m('change', i.id+' '+[...i.files].map(f=>f.name+':'+f.size).join(',')));
  i.addEventListener('cancel', ()=>m('cancel', i.id));
}</script>"#;

const PERM_BODY: &str = r#"<div id=notif class=b style="top:10px">notif</div>
<div id=display class=b style="top:50px">display</div>
<script>
on('notif',()=>Notification.requestPermission().then(r=>m('notif',r),e=>m('notif','err '+err(e))));
on('display',()=>navigator.mediaDevices.getDisplayMedia({video:true}).then(s=>m('display','ok'),e=>m('display','err '+e.name)));
</script>"#;

/// `getUserMedia({video:true})`, once more when the first call aborts, so a return of CEF's first-call cancel (fixed by
/// `manifold-view-cef` `media_grant`, devlog "CEF's first getUserMedia cancel") shows in the outcome: its beacon
/// carries the first call's error (`gum ok, first call: ...`), since a separate retry beacon is its own request and can
/// arrive after the outcome's. `mic` takes the microphone and beacons when its track ends (a revoke). `both` asks for
/// the camera and the microphone in one call.
const CAPTURE_BODY: &str = r#"<div id=gum class=b style="top:10px">gum</div>
<div id=stop class=b style="top:50px">stop</div>
<div id=mic class=b style="top:90px">mic</div>
<div id=both class=b style="top:130px">both</div>
<script>
let T=0,F='';
const gum=(retry)=>navigator.mediaDevices.getUserMedia({video:true}).then(s=>{window.S=s;m('gum','ok'+F)},
  e=>{if(retry&&e.name==='AbortError'){F=', first call: '+err(e)+' after '+Math.round(performance.now()-T)+' ms';gum(false)}
    else m('gum','err '+err(e)+F)});
on('gum',()=>{T=performance.now();gum(true)});
on('stop',()=>{for(const t of window.S?window.S.getTracks():[])t.stop();m('stop','stopped')});
on('mic',()=>navigator.mediaDevices.getUserMedia({audio:true}).then(s=>{window.A=s;
  s.getAudioTracks()[0].onended=()=>m('mic','ended');m('mic','ok')},e=>m('mic','err '+err(e))));
on('both',()=>navigator.mediaDevices.getUserMedia({video:true,audio:true}).then(s=>m('both','ok'),e=>m('both','err '+err(e))));
</script>"#;

/// Four links, each a box on the page: a `mailto:`, the same in a new tab (`target=_blank`), `ms-msdt:`, which no page
/// may open, and a scheme no program is set up for (the app's headless run says so of `nothing-handles-this`).
const LAUNCH_BODY: &str = r#"<a id=mail class=b href="mailto:gate@example.test" style="top:10px">mail</a>
<a id=blank class=b href="mailto:blank@example.test" target=_blank style="top:50px">blank</a>
<a id=msdt class=b href="ms-msdt:gate" style="top:90px">msdt</a>
<a id=none class=b href="nothing-handles-this://gate" style="top:130px">none</a>
<a id=redir class=b href="/redir" style="top:170px">redir</a>"#;

/// The page menu's pages. `/menu`: a link at the top, a text box far enough right that a menu opened on the link does
/// not cover it, which beacons its selection (`sel 0-9`) when a command selects its text; every right-click beacons
/// the id it landed on. `/menu-cancel`: a box whose `contextmenu` is cancelled, above a link that is not. `/menu-go`:
/// a link whose right-click starts the page polling `/menu-flag`, and it moves to `/menu` once that says `1` (the gate
/// raises it after it has seen the menu, `Kinds::release`), so the engine holds the menu however slow the machine is.
/// `/menu-img`: an image served by this server (`IMAGE_PNG`), a box wide, for the image rows, and a link to a text file
/// (`SAVED_TEXT`) for Save Link.
/// `/menu-at`: a blank page that beacons its `devicePixelRatio` (the display scale times the page zoom) at load and on
/// each resize.
const MENU_BODY: &str = r#"<a id=link class=b href="https://example.test/linked" style="top:10px">link</a>
<input id=box value="gate text" style="top:50px;left:400px">
<script>addEventListener('contextmenu',e=>m('ctx',e.target.id));
let last='';setInterval(()=>{const s=box.selectionStart+'-'+box.selectionEnd;
  if(box.selectionStart!==box.selectionEnd&&s!==last){last=s;m('sel',s)}},100);</script>"#;

const MENU_IMG_BODY: &str = r#"<img id=pic class=b src="/img.png" style="top:10px;height:30px">
<a id=file class=b href="/saved.txt" style="top:50px">file</a>"#;

/// What `/saved.txt` serves.
pub(super) const SAVED_TEXT: &[u8] = b"saved by the page menu
";

/// A 1x1 red PNG.
pub(super) const IMAGE_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d,
    0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const MENU_CANCEL_BODY: &str = r#"<div id=cancelled class=b style="top:10px">cancelled</div>
<a id=link class=b href="https://example.test/linked" style="top:50px">link</a>
<script>addEventListener('contextmenu',e=>{m('ctx',e.target.id);if(e.target.id==='cancelled')e.preventDefault()});</script>"#;

const MENU_GO_BODY: &str = r#"<a id=link class=b href="https://example.test/linked" style="top:10px">link</a>
<script>addEventListener('contextmenu',()=>{const poll=()=>fetch('/menu-flag').then(r=>r.text()).then(t=>t==='1'?location.href='/menu':setTimeout(poll,100));poll()});</script>"#;

const MENU_AT_BODY: &str = "<script>const r=()=>m('dpr',devicePixelRatio);addEventListener('resize',r);r()</script>";

/// A page of its own `mailto:` link with a frame of another site (the IP, the page is on `localhost`) in it, whose page
/// is `INNER_BODY`: the frame sends the whole page, or a new tab, to a `mailto:` link.
/// A sandboxed `srcdoc` frame (an opaque origin, as a mail reader shows an untrusted mail): its own, `target=_top` and
/// `target=_blank` mail links, at inner tops 10, 50 and 90.
const SRCDOC_BODY: &str = r#"<iframe sandbox="allow-scripts allow-popups allow-top-navigation" style="position:absolute;left:200px;top:10px;width:300px;height:200px;border:0" srcdoc='<body style="margin:0"><a href="mailto:s1@example.test" style="position:absolute;left:10px;top:10px;width:120px;height:30px;border:1px solid">own</a><a href="mailto:s2@example.test" target=_top style="position:absolute;left:10px;top:50px;width:120px;height:30px;border:1px solid">top</a><a href="mailto:s3@example.test" target=_blank style="position:absolute;left:10px;top:90px;width:120px;height:30px;border:1px solid">blank</a>'></iframe>"#;

const OUTER_BODY: &str = r#"<a id=own class=b href="mailto:own@example.test" style="top:10px">own</a>
<iframe id=f style="position:absolute;left:200px;top:10px;width:300px;height:200px;border:0"></iframe>
<script>f.src=location.protocol+'//127.0.0.1:'+location.port+'/launch-inner'</script>"#;

/// The frame's links: to `mailto:` with `target=_top`, from a script setting `top.location`, with `target=_blank`.
const INNER_BODY: &str = r#"<a id=top class=b href="mailto:top@example.test" target=_top style="top:10px">top</a>
<div id=js class=b style="top:50px">js</div>
<a id=blank class=b href="mailto:blank@example.test" target=_blank style="top:90px">blank</a>
<script>on('js',()=>{top.location='mailto:js@example.test'})</script>"#;

/// A page that sends itself to a `mailto:` link as it loads, with no one having clicked it.
const LAUNCH_LOAD_BODY: &str = "<script>m('launch','load');location.href='mailto:load@example.test'</script>";

/// A page that does so three seconds after it loaded, long enough for its tab to be switched away from.
const LAUNCH_LATER_BODY: &str = "<script>m('later','loaded');setTimeout(()=>{m('later','fired');location.href='mailto:later@example.test'},3000)</script>";

/// The print paths beside `window.print()` (`print_edges`): `document.execCommand('print')` in the page (`/print-ec`)
/// and in a frame (`/print-ecframe`), and fresh same-origin frames (`about:blank`, then `srcdoc`) whose
/// `contentWindow.print()` is called in the turn they were appended (`/print-fresh`). Each reports whether `print` is
/// the engine's (`native`) or ours, and the page counts how often a 50 ms timer ran in 2.5 s (`beats`; a page the
/// engine's print holds ran far fewer, or none).
const PRINT_JS: &str = r##"
const nat=f=>/native code/.test(Function.prototype.toString.call(f))?'native':'ours';
let beats=0;setInterval(()=>beats++,50);
addEventListener('beforeprint',()=>m('ev','beforeprint'));
addEventListener('afterprint',()=>m('ev','afterprint'));
setTimeout(()=>m('beats',beats),2500);
"##;
const PRINT_EC_BODY: &str = r##"<body><script>
const ec=(d,c)=>{try{return String(d.execCommand(c))}catch(e){return 'throw '+e.name}};
m('ec','top '+ec(document,'print')+' '+ec(document,'PRINT')+' print='+nat(window.print));
</script>"##;
const PRINT_ECFRAME_BODY: &str = r##"<body><script>
window.fromFrame=(k,v)=>m(k,v);
const f=document.createElement('iframe');
f.srcdoc='<script>parent.fromFrame("ec","frame "+(()=>{try{return String(document.execCommand("print"))}catch(e){return "throw "+e.name}})()+" print="+(/native code/.test(Function.prototype.toString.call(window.print))?"native":"ours"))<\/script>';
document.body.append(f);
</script>"##;
const PRINT_FRESH_BODY: &str = r##"<body><script>
const g=document.createElement('iframe');document.body.append(g);
const gn=nat(g.contentWindow.print);m('fresh','about:blank '+gn);g.contentWindow.print();m('fresh','about:blank after');
const h=document.createElement('iframe');h.srcdoc='<p>x</p>';document.body.append(h);
const hn=nat(h.contentWindow.print);m('fresh','srcdoc '+hn);h.contentWindow.print();m('fresh','srcdoc after');
</script>"##;

/// The 401 body: its script beacons, so the page shows it was displayed (the app stores no text for an error page).
const DENIED: &str = "denied<script>fetch('/m?t=denied&c=shown')</script>";

const AUTH_BODY: &str = "<script>m('authpage','loaded');</script>";

pub(super) struct Kinds {
    server: http::Server,
    lines: Arc<Mutex<Vec<String>>>,
    /// Raised by `release`: the `/menu-go` page may move on.
    go: Arc<AtomicBool>,
}

impl Kinds {
    pub(super) fn start() -> io::Result<Kinds> {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let log = lines.clone();
        let go = Arc::new(AtomicBool::new(false));
        let flag = go.clone();
        let server = http::Server::start_head(Arc::new(move |line: &str, head: &str| {
            let target = line.split(' ').nth(1).unwrap_or("");
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            let note = |l: String| log.lock().unwrap_or_else(PoisonError::into_inner).push(l);
            let page = |body: &str| response("200 OK", &[], "text/html", format!("{HEAD}{body}").as_bytes());
            match path {
                "/m" => {
                    let param = |k: &str| query_param(query, k, true).unwrap_or_default();
                    note(format!("{} {}", param("t"), param("c")));
                    response("204 No Content", &[], "text/plain", b"")
                }
                "/file" => page(FILE_BODY),
                "/perm" => page(PERM_BODY),
                "/capture" => page(CAPTURE_BODY),
                "/plain" => page(""),
                "/print-ec" => page(&format!("<script>{PRINT_JS}</script>{PRINT_EC_BODY}")),
                "/print-ecframe" => page(&format!("<script>{PRINT_JS}</script>{PRINT_ECFRAME_BODY}")),
                "/print-fresh" => page(&format!("<script>{PRINT_JS}</script>{PRINT_FRESH_BODY}")),
                "/launch" => page(LAUNCH_BODY),
                "/menu" => page(MENU_BODY),
                "/menu-cancel" => page(MENU_CANCEL_BODY),
                "/menu-go" => page(MENU_GO_BODY),
                "/menu-at" => page(MENU_AT_BODY),
                "/menu-img" => page(MENU_IMG_BODY),
                "/img.png" => response("200 OK", &[], "image/png", &IMAGE_PNG),
                "/saved.txt" => response("200 OK", &[], "text/plain", SAVED_TEXT),
                "/menu-flag" => {
                    response("200 OK", &[], "text/plain", if flag.load(Ordering::SeqCst) { b"1" } else { b"0" })
                }
                // A server sending the page on to a mail link.
                "/redir" => response("302 Found", &[("Location", "mailto:redir@example.test")], "text/plain", b""),
                "/launch-srcdoc" => page(SRCDOC_BODY),
                "/launch-outer" => page(OUTER_BODY),
                "/launch-inner" => page(INNER_BODY),
                "/launch-load" => page(LAUNCH_LOAD_BODY),
                "/launch-later" => page(LAUNCH_LATER_BODY),
                // Moves itself to `first` at once, then to `to` after `ms`: two navigations the page starts, the second
                // while the first is still pending (Chromium lets a page's move without a gesture replace only a
                // pending move the page started, not one the app did).
                "/leave" => {
                    let first = query_param(query, "first", true).unwrap_or_default();
                    let to = query_param(query, "to", true).unwrap_or_default();
                    let ms: u32 = query_param(query, "ms", true).and_then(|m| m.parse().ok()).unwrap_or(0);
                    page(&format!(
                        "<script>setTimeout(()=>{{location.href={first:?}}},300);\
                         setTimeout(()=>{{m('leave','moving');setTimeout(()=>{{location.href={to:?}}},300)}},{ms})</script>"
                    ))
                }
                "/auth" => {
                    let auth = head
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                        .map(|l| l["authorization:".len()..].trim().to_owned());
                    let valid = auth.as_deref() == Some(AUTH_OK);
                    note(format!("auth valid={valid} present={}", auth.is_some()));
                    if valid {
                        page(AUTH_BODY)
                    } else {
                        response(
                            "401 Unauthorized",
                            &[("WWW-Authenticate", "Basic realm=\"gate\"")],
                            "text/html",
                            DENIED.as_bytes(),
                        )
                    }
                }
                _ => response("404 Not Found", &[], "text/plain", b""),
            }
        }))?;
        Ok(Kinds { server, lines, go })
    }

    /// Lets the `/menu-go` page move on.
    pub(super) fn release(&self) {
        self.go.store(true, Ordering::SeqCst);
    }

    /// The page at `path` on the `localhost` site.
    pub(super) fn url(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.server.port())
    }

    /// The page at `path` on the IP site: another site than `url`'s, so a move between them changes process.
    pub(super) fn ip_url(&self, path: &str) -> String {
        format!("{}{path}", self.server.base())
    }

    pub(super) fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// How many lines start with `prefix`.
    pub(super) fn count(&self, prefix: &str) -> usize {
        self.lines().iter().filter(|l| l.starts_with(prefix)).count()
    }

    /// Whether the page logs `line` (in full) within `secs`.
    pub(super) fn wait_line(&self, line: &str, secs: u64) -> bool {
        poll(line, std::time::Duration::from_secs(secs), || self.lines().iter().any(|l| l == line)).is_ok()
    }

    /// Whether at least `n` lines start with `prefix` within `secs`.
    pub(super) fn wait_count(&self, prefix: &str, n: usize, secs: u64) -> bool {
        poll(prefix, std::time::Duration::from_secs(secs), || self.count(prefix) >= n).is_ok()
    }
}

/// The window point of the middle of the button or input whose box starts `top` down the page (`x` is its middle).
pub(super) fn page_at(x: f64, top: f64) -> (f64, f64) {
    (x, CHROME_HEIGHT + top + 15.0)
}

/// The labels of the shown ask's rows or buttons (`page_ask`'s `items`).
pub(super) fn items(s: &State) -> Vec<String> {
    s.page_ask()
        .and_then(|a| a["items"].as_array())
        .map_or(vec![], |a| a.iter().filter_map(|i| i.as_str().map(str::to_owned)).collect())
}

/// The shown ask's title, else empty.
pub(super) fn title(s: &State) -> String {
    s.page_ask().and_then(|a| a["title"].as_str()).unwrap_or_default().to_owned()
}

/// Where the control named `name` is, `"x y"`, once a frame has drawn it. No `WAITIDLE` (`Instance::control_at`'s):
/// a tab waiting on a sign-in is still loading (CEF), and that wait would run out its 60 s.
pub(super) fn control_when(inst: &mut Instance, name: &str) -> io::Result<String> {
    let s = inst.export_until("kinds-control", |s| s.control(name).is_some())?;
    s.control(name).ok_or_else(|| io::Error::other(format!("no control {name:?} on screen")))
}

/// Moves the app's frame clock by `secs`: a `SLEEP 0.2` and a frame (an export) per 0.2 s, so each frame moves it
/// about 0.22 s, under the guard's frame gap (`passkeys.rs` `rest`, which waits on `WAITIDLE` instead; see
/// `control_when`).
pub(super) fn rest(inst: &mut Instance, secs: f64) -> io::Result<()> {
    for _ in 0..(secs / 0.2).ceil() as usize {
        inst.send("SLEEP 0.2")?;
        inst.barrier()?;
    }
    Ok(())
}

/// Presses the shown guarded ask's button `label` as a user would: the pointer rests on it past the guard's 500 ms, the
/// export says so, then it clicks.
pub(super) fn press(inst: &mut Instance, label: &str) -> io::Result<()> {
    let at = control_when(inst, label)?;
    inst.send(&format!("MOUSEMOVE {at}"))?;
    rest(inst, 0.6)?;
    let s = inst.export_until("kinds-rested", |s| s.page_ask().is_some_and(|a| a["rested"] == label))?;
    if s.page_ask().is_none_or(|a| a["rested"] != label) {
        return Err(io::Error::other(format!("the guard never rested on {label:?} (ask {:?})", s.page_ask())));
    }
    inst.send(&format!("CLICK {at}"))
}

/// Clicks the control named `name` (`control_when`).
pub(super) fn click_named(inst: &mut Instance, name: &str) -> io::Result<()> {
    let at = control_when(inst, name)?;
    inst.send(&format!("CLICK {at}"))
}

/// The address bar goes to `url`: typed, seen in the bar (`ADDRESSBAR` and `ENTER` in one frame would put the Enter
/// first), then entered.
pub(super) fn navigate(inst: &mut Instance, url: &str) -> io::Result<()> {
    inst.send(&format!("ADDRESSBAR {url}"))?;
    let s = inst.export_until("kinds-typed", |s| s.0["address_bar_text"] == url)?;
    if s.0["address_bar_text"] != url {
        return Err(io::Error::other(format!("the address bar shows {}, not {url}", s.0["address_bar_text"])));
    }
    inst.send("ENTER")
}

/// Exports until the focused tab's url starts with `prefix`.
pub(super) fn arrived(inst: &mut Instance, name: &str, prefix: &str) -> io::Result<State> {
    inst.export_until(name, |s| s.focused_url().starts_with(prefix))
}

/// Closes the focused tab (`CLOSETAB`) and exports until its card is gone: a tab closed under an ask goes at once.
pub(super) fn closed(inst: &mut Instance, name: &str) -> io::Result<bool> {
    let id = inst.export_state(&format!("{name}-id"))?.focused_id().to_owned();
    inst.send("CLOSETAB")?;
    Ok(inst.export_until(name, |s| s.card(&id).is_none())?.card(&id).is_none())
}

impl Run<'_> {
    /// An instance with one tab on `kinds`' `path`, in Tab view at the stage's window size and the page loaded. `jar`
    /// puts the tab on the Default jar (a persistent one, so a grant is kept); the host gets a fake camera (CEF and
    /// WebView2 read it).
    pub(super) fn open(&self, name: &str, kinds: &Kinds, path: &str, jar: bool) -> io::Result<Instance> {
        let tabs = [(kinds.url(path), jar.then_some("d"))];
        let nodes = if jar { vec![default_jar_node()] } else { vec![] };
        let envs = [(ENV_FAKE_MEDIA, "1")];
        let (mut inst, _) =
            launch_seeded(self.exe, self.work, self.view, &format!("asks-{name}"), &tabs, &nodes, &envs)?;
        bring_up(&mut inst, || kinds.count("load") > 0)?;
        Ok(inst)
    }
}
