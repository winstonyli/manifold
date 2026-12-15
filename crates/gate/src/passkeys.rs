//! `gate passkeys`: a page's passkeys end to end, on the engine in `VIEWS` (default `webview2`; `VIEWS=cef` for CEF),
//! with no OS dialog ever (spec docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md, plan
//! docs/superpowers/plans/2026-12-11-jar-passkeys.md, Task 6). The tab opens `a.localhost` on the stage's own server
//! (`passkeys/server.rs`), whose page (`passkeys_page.html`) runs the named cases the stage queues and carries the
//! relying party's verifier (CBOR, authData, WebCrypto ES256), so a passkey the app signs is checked as a server would.
//! The stage drives the app only through debug commands, never real input: `MOUSEMOVE` and `CLICK` are the app's own
//! pointer events, `ESCAPE`, `ENTER` and `SPACEKEY` its own keys, `KEYPAGE` a key sent to the page's host.
//!
//! The steps, each its own `guarded` run on one instance (the jar's passkeys persist across them): `basics`, `create`
//! (create and get), `lies` (an rp the page may not name, frames, a sandboxed document, a post that is not the
//! wrapper's, hostile built-ins), `ending` (what ends an ask), `malformed` (WebView2: the wrapper is the same bytes
//! on both engines), `signals`, `restart` (restart, and on CEF the swap to WebView2); then `native`, a second launch
//! with the wrapper switched off (`NO_PASSKEY_SCRIPT_ENV`), so the blocker (an empty authenticator) stands alone.
//!
//! Windows Hello never runs: the gate is headless, so `owner_hwnd` is `None` and `hello::verify` reports false at once.
//! A `preferred` ask answers with UV 0 after a brief "Waiting for Windows Hello", a `required` one is cancelled with a
//! toast (f1, 2026-12-13). The guard (`page_asks/passkey.rs`) is timed on frame time, which headless frames move only
//! when asked, so every wait for it is a few `SLEEP 0.2` (`rest`).
//!
//! Throughout, a poll of `procs::snapshot()` every 300 ms during each case that reaches a native call (the `native`
//! step, and the cases the wrapper refuses before any ask): a new `CredentialUIBroker.exe` fails the stage, naming
//! its pid and creation time. The poll is the only test of the blocker: its positive control (the plan's Task 6 Step 0,
//! run `2026-12-14-m2-step0-broker` on Windows 25H2 build 26200.10253) ran one native top-frame `create` on WebView2
//! with `block` a no-op, and `credentialuibroker.exe` appeared 1.275 s after the case was queued, while the call still
//! read pending then `AbortError`, as it does with the blocker on. A call staying pending proves nothing alone. Rerun
//! the control after a Windows feature update. On CEF the same control has nothing to catch: with `block` sending two
//! no-op calls instead, the native `create` rejected `NotAllowedError` in about 20 ms with no broker, and so again
//! with the page focused (`document.hasFocus()` true after a `CLICK`; runs `2026-12-14-s2-step0-cef-broker-2`,
//! `-focus`, CEF 152). So CEF's own WebAuthn never reaches Windows here, and its blocker is a guard against a CEF
//! that would; that this holds for a windowed CEF too (the gate's is headless, but every CEF tab renders offscreen)
//! is an inference.

mod server;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, sleep, JoinHandle};
use std::time::{Duration, Instant};

use manifold_view_protocol::NO_PASSKEY_SCRIPT_ENV;
use serde_json::{json, Value};

use crate::asks::{bring_up, cleared, kind_of, launch_seeded, shown};
use crate::check::{check, Section};
use crate::instance::{poll, Instance, STEP_TIMEOUT};
use crate::probes::{default_jar_id, default_jar_node, guarded, quit, views};
use crate::procs::{self, Proc};
use crate::state::{State, CHROME_HEIGHT};
use crate::windows_main::Ctx;
use server::Page;

/// A point off the dialog, a pane corner clear of the centred ask: the pointer rests here while an ask appears, so its
/// first frames see it off every button.
const OFF_DIALOG: (f64, f64) = (20.0, CHROME_HEIGHT + 20.0);
/// The relying party every case names: the top page's own host.
const RP: &str = "a.localhost";
/// `user.id` the cases use, `[1, 2, 3, 4]` as unpadded base64url.
const USER: &str = "AQIDBA";
/// How long a case may take to report.
const REPORT: Duration = Duration::from_secs(60);
const IMAGE: &str = "credentialuibroker.exe";

/// Moves the app's frame clock by `secs`: a `SLEEP 0.2` and a `WAITIDLE` per 0.2 s, so each frame moves it about 0.22
/// s, under the guard's frame gap (`FRAME_GAP_MAX`; one longer `SLEEP` is a gap frame that restarts the guard, and
/// back-to-back `SLEEP`s add into one frame).
fn rest(inst: &mut Instance, secs: f64) -> io::Result<()> {
    for _ in 0..(secs / 0.2).ceil() as usize {
        inst.send("SLEEP 0.2")?;
        inst.send("WAITIDLE")?;
    }
    Ok(())
}

/// The labels of the shown ask's choices, `Cancel` left out.
fn items(s: &State) -> Vec<String> {
    s.page_ask()
        .and_then(|a| a["items"].as_array())
        .map_or(vec![], |a| a.iter().filter_map(|i| i.as_str().map(str::to_owned)).collect())
}

fn err_of(r: &Value) -> &str {
    r["err"].as_str().unwrap_or("")
}

/// The `credentialuibroker.exe` processes now alive.
fn brokers() -> Vec<Proc> {
    procs::snapshot().into_iter().filter(|p| p.name == IMAGE).collect()
}

/// A thread that polls for a new broker every 300 ms until `finish` (or, on an error path that never reaches it, the
/// drop).
struct Watch {
    stop: Arc<AtomicBool>,
    found: Arc<Mutex<Vec<Proc>>>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    fn start(baseline: &[Proc]) -> Watch {
        let (stop, found) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
        let (stop2, found2, known) = (stop.clone(), found.clone(), baseline.to_vec());
        let thread = thread::spawn(move || loop {
            let last = stop2.load(Ordering::SeqCst);
            for p in brokers().into_iter().filter(|p| !known.contains(p)) {
                let mut found = found2.lock().unwrap_or_else(PoisonError::into_inner);
                if !found.contains(&p) {
                    found.push(p);
                }
            }
            if last {
                return;
            }
            sleep(Duration::from_millis(300));
        });
        Watch { stop, found, thread: Some(thread) }
    }

    /// Ends the thread after its last look, and waits for it.
    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// The new brokers seen, with one last look after the case.
    fn finish(mut self) -> Vec<Proc> {
        self.halt();
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner).clone();
        found
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.halt();
    }
}

fn describe(found: &[Proc]) -> String {
    found.iter().map(|p| format!("pid {} created {}", p.pid, p.created)).collect::<Vec<_>>().join(", ")
}

/// How an ask is answered.
enum Answer<'a> {
    /// Hover the button with this label until the guard rests on it, then click it.
    Press(&'a str),
    Escape,
}

/// A passkey the stage made: its id and the public key the page's verifier extracted.
#[derive(Clone)]
struct Cred {
    id: String,
    key: Value,
}

struct Drive<'a> {
    exe: &'a Path,
    work: &'a Path,
    view: &'a str,
    page: &'a Page,
    baseline: Vec<Proc>,
    inst: Instance,
    profile: PathBuf,
    jar: PathBuf,
    cred: Option<Cred>,
}

impl Drive<'_> {
    fn label(&self, what: &str) -> String {
        format!("passkeys {}: {what}", self.view)
    }

    fn wrapper_only(&self) -> bool {
        self.view == "webview2"
    }

    /// Queues `case`, with the pointer parked off the dialog, and waits until its ask shows and is armed (500 ms of
    /// frame time since it showed).
    fn ask(&mut self, case: &str, args: Value) -> io::Result<(String, State)> {
        self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;
        self.inst.send("WAITIDLE")?;
        let id = self.page.push(case, args);
        let s = shown(&mut self.inst, "pk-ask", "passkey")?;
        if kind_of(&s) != "passkey" {
            return Err(io::Error::other(format!("no passkey ask for case {case} (the ask is {})", kind_of(&s))));
        }
        rest(&mut self.inst, 0.6)?;
        let s = self.inst.export_until("pk-armed", |s| s.page_ask().is_some_and(|a| a["armed"] == true))?;
        Ok((id, s))
    }

    /// Hovers the button `label`, waits until the ask says the pointer has rested on it, then clicks it.
    fn press(&mut self, label: &str) -> io::Result<()> {
        self.inst.hover_control(label)?;
        rest(&mut self.inst, 0.6)?;
        let s = self.inst.export_until("pk-rested", |s| s.page_ask().is_some_and(|a| a["rested"] == label))?;
        if s.page_ask().is_none_or(|a| a["rested"] != label) {
            return Err(io::Error::other(format!("the guard never rested on {label:?} (ask {:?})", s.page_ask())));
        }
        self.inst.click_control(label)
    }

    /// Escape on an armed ask (it counts after 500 ms; a key since it showed restarted that, so rest first).
    fn escape(&mut self) -> io::Result<()> {
        rest(&mut self.inst, 0.6)?;
        self.inst.export_until("pk-armed", |s| s.page_ask().is_some_and(|a| a["armed"] == true))?;
        self.inst.send("ESCAPE")
    }

    fn answer(&mut self, how: &Answer) -> io::Result<()> {
        match how {
            Answer::Press(label) => self.press(label),
            Answer::Escape => self.escape(),
        }
    }

    fn done(&self, id: &str) -> io::Result<Value> {
        self.page.wait(id, REPORT)
    }

    /// A case with no ask: queued, reported.
    fn plain(&mut self, case: &str, args: Value) -> io::Result<Value> {
        let id = self.page.push(case, args);
        self.done(&id)
    }

    /// `plain` for the cases that reach a native call or that the wrapper refuses before any ask: no new broker.
    fn watched(&mut self, what: &str, case: &str, args: Value) -> io::Result<Value> {
        let watch = Watch::start(&self.baseline);
        let report = self.plain(case, args);
        let found = watch.finish();
        check(&self.label(&format!("{what}: no new CredentialUIBroker.exe ({})", describe(&found))), found.is_empty());
        report
    }

    /// Whether no ask shows once the app is idle.
    fn no_ask(&mut self) -> io::Result<bool> {
        self.inst.send("WAITIDLE")?;
        let s = self.inst.export_state("pk-none")?;
        Ok(s.page_ask().is_none())
    }

    /// An ask raised, its choices checked, answered: the case's report. `op` and `want` (the items, when given) are
    /// checked against what the app draws.
    fn asked(
        &mut self,
        what: &str,
        case: &str,
        args: Value,
        op: &str,
        want: Option<&[&str]>,
        how: Answer,
    ) -> io::Result<Value> {
        let (id, s) = self.ask(case, args)?;
        let shown = s.page_ask().cloned().unwrap_or(Value::Null);
        check(&self.label(&format!("{what}: the ask is a passkey {op} (got {shown})")), shown["op"] == op);
        if let Some(want) = want {
            check(&self.label(&format!("{what}: its choices are {want:?} (got {:?})", items(&s))), items(&s) == want);
        }
        self.answer(&how)?;
        self.done(&id)
    }

    /// What a `get` for `RP` offers now: its choices, then cancelled.
    fn peek(&mut self) -> io::Result<Vec<String>> {
        let (id, s) = self.ask("get", json!({"rp": RP}))?;
        let found = items(&s);
        self.escape()?;
        self.done(&id)?;
        Ok(found)
    }

    /// A report that verified: the verifier's own errors on a failure.
    fn verified(&self, what: &str, r: &Value) -> bool {
        let ok = &r["ok"];
        check(&self.label(&format!("{what}: the page's verifier passes (got {r})")), ok["verified"] == true)
    }

    /// Navigates the top page to `to` and waits until the new page runs cases.
    fn go(&mut self, to: &str) -> io::Result<Value> {
        let before = self.page.loads();
        self.page.push("go", json!({"to": to}));
        poll("the new page to load", STEP_TIMEOUT, || self.page.loads() > before)?;
        self.plain("ping", json!({}))
    }

    /// Types `to` into the address bar, as a user does, and waits until the new page runs cases. A page's own
    /// navigation soon after it loads replaces its trail entry (a redirect), so only a typed one gives Back a page.
    fn go_typed(&mut self, to: &str) -> io::Result<Value> {
        let before = self.page.loads();
        self.inst.send(&format!("ADDRESSBAR {to}"))?;
        self.inst.send("WAITIDLE")?;
        self.inst.send("ENTER")?;
        poll("the new page to load", STEP_TIMEOUT, || self.page.loads() > before)?;
        self.plain("ping", json!({}))
    }

    /// A `ping` answered by a page on `host`: a history move is not done when the command returns, and the page being
    /// left may take a ping before it goes.
    fn ping_at(&mut self, host: &str) -> io::Result<Value> {
        let want = format!("//{host}:");
        let deadline = Instant::now() + STEP_TIMEOUT;
        loop {
            let id = self.page.push("ping", json!({}));
            if let Ok(r) = self.page.wait(&id, Duration::from_secs(5)) {
                if r["ok"]["href"].as_str().is_some_and(|h| h.contains(&want)) || Instant::now() >= deadline {
                    return Ok(r);
                }
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(format!("no page on {host} answered a ping")));
            }
            sleep(Duration::from_millis(250));
        }
    }

    /// The tab back on `a.localhost`, with no ask open (a failed step may leave one).
    fn clean(&mut self) -> io::Result<()> {
        let s = self.inst.export_state("pk-clean")?;
        if s.page_ask().is_some() {
            self.escape()?;
            self.inst.send("WAITIDLE")?;
        }
        let home = self.page.url(RP, "/");
        if !s.focused_url().starts_with(&home) {
            self.go(&home)?;
        }
        Ok(())
    }

    fn jar_bytes(&self) -> Option<Vec<u8>> {
        fs::read(&self.jar).ok()
    }

    /// Step 1: what the page sees before anything is asked, and (WebView2) the capabilities.
    fn basics(&mut self) -> io::Result<()> {
        let r = self.plain("ping", json!({}))?;
        check(
            &self.label(&format!("the page's first script reads __manifoldPost as undefined (got {r})")),
            r["ok"]["early"] == "undefined",
        );
        check(&self.label(&format!("the wrapper is installed (got {r})")), r["ok"]["wrapper"] == "function");
        if self.wrapper_only() {
            let r = self.plain("caps", json!({}))?;
            let ok = &r["ok"];
            check(&self.label(&format!("isConditionalMediationAvailable() is false (got {r})")), ok["cond"] == false);
            check(&self.label("isUserVerifyingPlatformAuthenticatorAvailable() is true"), ok["uvpa"] == true);
            let want = [
                "passkeyPlatformAuthenticator",
                "userVerifyingPlatformAuthenticator",
                "extension:credProps",
                "signalAllAcceptedCredentials",
                "signalCurrentUserDetails",
                "signalUnknownCredential",
            ];
            let caps = ok["caps"].as_object();
            let exact =
                caps.is_some_and(|c| c.len() == want.len() && want.iter().all(|k| c.get(*k) == Some(&json!(true))));
            check(&self.label(&format!("getClientCapabilities() is exactly the six keys (got {r})")), exact);
        }
        Ok(())
    }

    /// Step 2: create and get.
    fn create(&mut self) -> io::Result<()> {
        let (id, _) = self.ask("create", json!({"rp": RP}))?;
        // No Enter default: the key since the ask showed restarts its guard, and the ask stays.
        self.inst.send("ENTER")?;
        self.inst.send("WAITIDLE")?;
        let s = self.inst.export_state("pk-enter")?;
        check(
            &self.label(&format!("Enter does not answer the ask (got {:?})", s.page_ask())),
            kind_of(&s) == "passkey",
        );
        check(&self.label(&format!("a create offers Save (got {:?})", items(&s))), items(&s) == ["Save"]);
        self.press("Save")?;
        let r = self.done(&id)?;
        if self.verified("Save answers the create", &r) {
            let ok = &r["ok"];
            check(
                &self.label("the credential is a PublicKeyCredential with an attestation response"),
                ok["inst"] == true && ok["inst2"] == true,
            );
            check(&self.label("credProps reports rk: true"), ok["ext"]["credProps"]["rk"] == true);
            check(&self.label("UV is not set (no Windows Hello ran)"), ok["uv"] == false);
            self.cred = Some(Cred { id: ok["id"].as_str().unwrap_or_default().to_owned(), key: ok["key"].clone() });
        }
        let Some(first) = self.cred.clone() else { return Ok(()) };

        let r = self.asked(
            "the same create again",
            "create",
            json!({"rp": RP}),
            "create",
            Some(&["Replace"]),
            Answer::Press("Replace"),
        )?;
        if self.verified("Replace answers it", &r) {
            let ok = &r["ok"];
            check(
                &self.label("the replacing passkey has a new id"),
                ok["id"].as_str().is_some_and(|id| id != first.id),
            );
            self.cred = Some(Cred { id: ok["id"].as_str().unwrap_or_default().to_owned(), key: ok["key"].clone() });
        }
        let cred = self.cred.clone().unwrap_or(first);

        let args = json!({"rp": RP, "key": cred.key, "credId": cred.id});
        let r = self.asked("a get", "get", args, "get", Some(&["Use \"u\""]), Answer::Press("Use \"u\""))?;
        if self.verified("picking the item signs", &r) {
            check(&self.label(&format!("the assertion carries the user handle (got {r})")), r["ok"]["uh"] == USER);
        }

        let other = json!({"rp": RP, "allow": [{"id": "AAAAAAAAAAAAAAAAAAAAAA"}]});
        let r = self.asked("a get naming another id", "get", other, "get", Some(&[]), Answer::Escape)?;
        check(&self.label(&format!("its Escape ends NotAllowedError (got {r})")), err_of(&r) == "NotAllowedError");

        let r = self.asked("a get, Cancel", "get", json!({"rp": RP}), "get", None, Answer::Press("Cancel"))?;
        check(&self.label(&format!("Cancel ends NotAllowedError (got {r})")), err_of(&r) == "NotAllowedError");

        // `required` with no Windows Hello: cancelled after the press, with a toast.
        let r = self.asked(
            "a required create",
            "create",
            json!({"rp": RP, "uv": "required"}),
            "create",
            Some(&["Replace"]),
            Answer::Press("Replace"),
        )?;
        check(
            &self.label(&format!("a required create with no Windows Hello ends NotAllowedError (got {r})")),
            err_of(&r) == "NotAllowedError",
        );
        let toasted = self.inst.export_until("pk-toast", |s| s.toast().is_some_and(|t| t.contains("Windows Hello")))?;
        check(
            &self.label(&format!("and says so in a toast (got {:?})", toasted.toast())),
            toasted.toast().is_some_and(|t| t.contains("Windows Hello")),
        );
        self.inst.send("CLEARTOASTS")?;
        Ok(())
    }

    /// The wrapped `get` from a dynamic about:blank iframe, a srcdoc iframe and a cross-site frame, or (no wrapper) the
    /// native one: a refusal in under 500 ms, or pending after 2.5 s and then the page's own abort; with no ask.
    fn frames(&mut self, where_: &str, mode: &str) -> io::Result<()> {
        let watch = Watch::start(&self.baseline);
        let id = self.page.push("frames", json!({"mode": mode}));
        let top = self.done(&id);
        let cross = self.done(&format!("{id}.cross"));
        let found = watch.finish();
        let (top, cross) = (top?, cross?);
        let parts = [
            ("about:blank iframe", &top["ok"]["blank"]),
            ("srcdoc iframe", &top["ok"]["srcdoc"]),
            ("cross-site frame", &cross["ok"]),
        ];
        for (name, part) in parts {
            let good = match mode {
                "wrapped" => part["early"] == "NotAllowedError" && part["ms"].as_f64().is_some_and(|ms| ms < 500.0),
                _ => part["pending"] == true && part["then"] == "AbortError",
            };
            let want = if mode == "wrapped" {
                "rejects NotAllowedError in under 500 ms"
            } else {
                "is pending, then AbortError"
            };
            check(&self.label(&format!("{where_}: a {mode} get from the {name} {want} (got {part})")), good);
        }
        check(
            &self.label(&format!("{where_}: and no new CredentialUIBroker.exe ({})", describe(&found))),
            found.is_empty(),
        );
        check(&self.label(&format!("{where_}: and no ask")), self.no_ask()?);
        Ok(())
    }

    /// `frames` on the top document, after navigating it to `frame.localhost` (a new renderer), and after Back and
    /// Forward.
    fn frame_rounds(&mut self, mode: &str) -> io::Result<()> {
        self.frames("the top document", mode)?;
        let r = self.go_typed(&self.page.url("frame.localhost", "/"))?;
        check(
            &self.label(&format!("the top document is on frame.localhost (got {r})")),
            r["ok"]["href"].as_str().is_some_and(|h| h.contains("//frame.localhost:")),
        );
        self.frames("on frame.localhost", mode)?;
        self.inst.send("GOBACK")?;
        let r = self.ping_at("a.localhost")?;
        check(
            &self.label(&format!("Back is on a.localhost (got {r})")),
            r["ok"]["href"].as_str().is_some_and(|h| h.contains("//a.localhost:")),
        );
        self.frames("after Back", mode)?;
        self.inst.send("GOFORWARD")?;
        let r = self.ping_at("frame.localhost")?;
        check(
            &self.label(&format!("Forward is on frame.localhost (got {r})")),
            r["ok"]["href"].as_str().is_some_and(|h| h.contains("//frame.localhost:")),
        );
        self.frames("after Forward", mode)
    }

    /// A sandboxed top document (`Content-Security-Policy: sandbox allow-scripts`) runs `case`, then returns to the
    /// top page. Returns its report, whether an ask showed at any poll while the case was in flight (the case sets no
    /// timeout, so a raised ask stays up until the page's own 20 s watchdog), and the new brokers.
    fn sandboxed(&mut self, case: &str, query: &str) -> io::Result<(Value, bool, Vec<Proc>)> {
        let watch = Watch::start(&self.baseline);
        let (id, before) = (self.page.fresh_id(), self.page.loads());
        let url = self.page.url(RP, &format!("/sandboxed?case={case}&id={id}{query}"));
        self.inst.send(&format!("ADDRESSBAR {url}"))?;
        self.inst.send("WAITIDLE")?;
        self.inst.send("ENTER")?;
        let (page, mut asked) = (self.page, false);
        let inst = &mut self.inst;
        let waited = poll("the sandboxed document's report", REPORT, || {
            if let Ok(s) = inst.export_state("pk-sandbox") {
                if kind_of(&s) == "passkey" && !asked {
                    println!("passkeys: an ask showed for the sandboxed document: {:?}", s.page_ask());
                    asked = true;
                }
            }
            page.report(&id).is_some()
        });
        let report = self.done(&id);
        println!("passkeys {}: sandboxed {case}: report {report:?}", self.view);
        let found = watch.finish();
        poll("the top page to come back", STEP_TIMEOUT, || self.page.loads() > before)?;
        self.plain("ping", json!({}))?;
        waited?;
        Ok((report?, asked, found))
    }

    /// Step 3: what a page may not do. The native calls are `native`'s, on a second launch.
    fn lies(&mut self) -> io::Result<()> {
        let Some(cred) = self.cred.clone() else { return Err(io::Error::other("no passkey to lie about")) };
        let r = self.asked(
            "a create excluding the passkey",
            "create",
            json!({"rp": RP, "exclude": [{"id": cred.id}]}),
            "create",
            Some(&["Save"]),
            Answer::Press("Save"),
        )?;
        check(
            &self.label(&format!(
                "it ends InvalidStateError, the plain Save ask having hidden what the jar holds (got {r})"
            )),
            err_of(&r) == "InvalidStateError",
        );
        if self.wrapper_only() {
            self.frame_rounds("wrapped")?;
            self.clean()?;
        }

        self.go(&self.page.url("x.a.localhost", "/"))?;
        let r = self.asked(
            "a create from x.a.localhost naming a.localhost",
            "create",
            json!({"rp": RP}),
            "create",
            None,
            Answer::Escape,
        )?;
        check(
            &self.label(&format!(
                "a parent domain that is not a public suffix is allowed: its ask came and Escape ended it (got {r})"
            )),
            err_of(&r) == "NotAllowedError",
        );
        let r = self.plain("create", json!({"rp": "localhost"}))?;
        check(&self.label(&format!("rp localhost is a SecurityError (got {r})")), err_of(&r) == "SecurityError");
        check(&self.label("and raised no ask"), self.no_ask()?);

        // The same-site hop in the tick after a get: the ask must not outlive the page that raised it.
        let before = self.page.loads();
        self.page.push("hop", json!({"rp": RP, "to": self.page.url("y.a.localhost", "/")}));
        poll("the hop to y.a.localhost", STEP_TIMEOUT, || self.page.loads() > before)?;
        let r = self.plain("ping", json!({}))?;
        check(
            &self.label(&format!("the page is on y.a.localhost (got {r})")),
            r["ok"]["href"].as_str().is_some_and(|h| h.contains("//y.a.localhost:")),
        );
        check(&self.label("no ask names y.a.localhost after a get and a same-site hop"), self.no_ask()?);
        self.clean()?;

        let (r, asked, found) = self.sandboxed("create", &format!("&rp={RP}"))?;
        println!("passkeys {}: the sandboxed document has navigator.credentials {:?}", self.view, r["typeof"]);
        check(
            &self.label(&format!(
                "a create from a sandboxed top document is refused NotAllowedError, SecurityError or TypeError (got {r})"
            )),
            matches!(r["err"].as_str(), Some("NotAllowedError" | "SecurityError" | "TypeError")),
        );
        check(&self.label("and no ask showed while it was in flight"), !asked);
        check(&self.label(&format!("and no new CredentialUIBroker.exe ({})", describe(&found))), found.is_empty());

        if self.wrapper_only() {
            // The direct post of a valid line, as the page could make it: no secret, so no ask.
            let before = self.peek()?;
            let r = self.plain("forgepost", json!({"rp": RP, "cred": cred.id}))?;
            println!(
                "passkeys {}: direct post from the top document: chrome.webview present {:?}",
                self.view, r["ok"]["channel"]
            );
            check(
                &self.label(&format!("the direct post really had chrome.webview to post through (got {r})")),
                r["ok"]["channel"] == true,
            );
            check(&self.label("a direct passkey post from the top document raises no ask"), self.no_ask()?);
            let (r, asked, _) = self.sandboxed("forgepost", &format!("&rp={RP}&cred={}", cred.id))?;
            println!("passkeys {}: direct post from the sandboxed document: {:?}", self.view, r["ok"]);
            check(&self.label("and neither does one from a sandboxed document"), !asked);
            check(&self.label("and the jar's passkeys are the same"), self.peek()? == before);
        }
        self.clean()?;
        self.hostile(&cred)
    }

    /// A page that replaced the built-ins the wrapper might lean on, ran a create, and posted lines built from what it
    /// captured through what it captured: no ask, no jar change. The create's own ask is the only one allowed, and
    /// only before the page reports (`<id>.s1`) that the create ended; any ask after that is a forged line's.
    /// Expected per engine: both end the create NotAllowedError after the stage's Escape. The channels differ: WebView2
    /// has `chrome.webview`, so the forge must really post lines (`tried > 0`) and the secret must reject them; CEF's
    /// post lives only in the wrapper's closure, so the forge must find no channel at all (`channels == 0`).
    fn hostile(&mut self, cred: &Cred) -> io::Result<()> {
        let items_before = self.peek()?;
        let jar_before = self.jar_bytes();
        self.inst.send(&format!("MOUSEMOVE {:.0} {:.0}", OFF_DIALOG.0, OFF_DIALOG.1))?;
        let id = self.page.push("forge", json!({"rp": RP, "cred": cred.id}));
        let ended = format!("{id}.s1");
        let (mut own, mut late) = (0, 0);
        let deadline = Instant::now() + REPORT;
        while self.page.report(&id).is_none() && Instant::now() < deadline {
            // Read the cut first: an ask exported after the create ended cannot be the create's.
            let create_ended = self.page.report(&ended).is_some();
            let s = self.inst.export_state("pk-forge")?;
            if kind_of(&s) == "passkey" {
                if create_ended {
                    late += 1;
                } else {
                    own += 1;
                }
                self.escape()?;
            }
            sleep(Duration::from_millis(200));
        }
        if self.page.report(&id).is_none() {
            println!(
                "passkeys {}: hostile case never reported; its stages: {:?}",
                self.view,
                self.page.reports_like(&id)
            );
        }
        let r = self.done(&id)?;
        println!("passkeys {}: hostile built-ins: {r} ({own} ask(s) before the create ended, {late} after)", self.view);
        let ok = &r["ok"];
        check(
            &self.label(&format!("its create ended NotAllowedError after {own} ask(s) of its own (got {r})")),
            ok["created"] == "NotAllowedError" && own == 1,
        );
        let tried = ok["tried"].as_u64().unwrap_or(0);
        let channels = ok["channels"].as_u64();
        // The positive control: the page passed a marker through each hooked family, and each must have been captured.
        let control = &ok["control"];
        let missed: Vec<&str> = ["slice", "call", "apply", "reflect", "set", "encode", "blob"]
            .into_iter()
            .filter(|k| control[*k] != true)
            .collect();
        check(
            &self.label(&format!("the hooks really captured what passed through them (missed {missed:?}, {control})")),
            missed.is_empty() && control["error"].is_null() && ok["captured"].as_u64().unwrap_or(0) > 0,
        );
        if self.view == "cef" {
            check(
                &self.label(&format!("and the forge found no post channel (channels {channels:?})")),
                channels == Some(0),
            );
        } else {
            check(
                &self.label(&format!("and the forge really posted lines ({tried} tries, channels {channels:?})")),
                tried > 0,
            );
        }
        check(&self.label(&format!("no ask came after the create ended ({late} seen)")), late == 0);
        check(&self.label("no ask is showing now"), self.no_ask()?);
        check(&self.label("and the jar offers the same passkeys"), self.peek()? == items_before);
        check(&self.label("and the jar file is unchanged"), self.jar_bytes() == jar_before);
        Ok(())
    }

    /// Step 4: what ends an ask.
    fn ending(&mut self) -> io::Result<()> {
        let get = json!({"rp": RP});
        // A press of the wrong kind is no answer: Space with nothing focused leaves the ask open.
        let (id, _) = self.ask("get", get.clone())?;
        self.inst.send("SPACEKEY")?;
        self.inst.send("WAITIDLE")?;
        let s = self.inst.export_state("pk-space")?;
        check(
            &self.label(&format!("Space with no button focused leaves the ask open (got {:?})", s.page_ask())),
            kind_of(&s) == "passkey",
        );
        self.escape()?;
        self.done(&id)?;

        let (id, _) = self.ask("get", json!({"rp": RP, "signal": true}))?;
        self.page.push("abort", json!({}));
        let s = cleared(&mut self.inst, "pk-aborted")?;
        let r = self.done(&id)?;
        check(
            &self.label(&format!("the page's abort clears the ask (got {:?})", s.page_ask())),
            s.page_ask().is_none(),
        );
        check(&self.label(&format!("and the get rejects AbortError (got {r})")), err_of(&r) == "AbortError");

        if self.wrapper_only() {
            let (id, _) = self.ask("get", json!({"rp": RP, "timeout": 10000}))?;
            let s = cleared(&mut self.inst, "pk-timeout")?;
            let r = self.done(&id)?;
            check(
                &self.label(&format!("a 10 s timeout clears the ask (got {:?})", s.page_ask())),
                s.page_ask().is_none(),
            );
            check(
                &self.label(&format!("and the get rejects NotAllowedError (got {r})")),
                err_of(&r) == "NotAllowedError",
            );
        }

        // The page goes to another origin while its ask shows.
        let (id, _) = self.ask("get", get.clone())?;
        let before = self.page.loads();
        self.page.push("go", json!({"to": self.page.url("x.a.localhost", "/")}));
        let s = cleared(&mut self.inst, "pk-moved")?;
        check(
            &self.label(&format!("a navigation to x.a.localhost clears the ask (got {:?})", s.page_ask())),
            s.page_ask().is_none(),
        );
        poll("x.a.localhost to load", STEP_TIMEOUT, || self.page.loads() > before)?;
        self.plain("ping", json!({}))?;
        // The withdrawal at the navigation runs the no-reply in the old document (CEF's `on_before_browse`), so the
        // old get may report NotAllowedError if that document lives long enough to send it; it must never see more.
        let old = self.page.report(&id);
        check(
            &self.label(&format!("and the old get got no answer: never reported, or NotAllowedError (got {old:?})")),
            old.as_ref().is_none_or(|r| err_of(r) == "NotAllowedError"),
        );
        let r = self.asked("the new page's own get", "get", get.clone(), "get", None, Answer::Escape)?;
        check(
            &self.label(&format!("is a fresh ask that Escape ends NotAllowedError (got {r})")),
            err_of(&r) == "NotAllowedError",
        );
        self.go(&self.page.url(RP, "/"))?;

        // A download starts while an ask shows.
        let (id, _) = self.ask("get", get.clone())?;
        self.page.push("dl", json!({}));
        let s = cleared(&mut self.inst, "pk-download")?;
        let r = self.done(&id)?;
        check(&self.label(&format!("a download clears the ask (got {:?})", s.page_ask())), s.page_ask().is_none());
        check(&self.label(&format!("and the get rejects NotAllowedError (got {r})")), err_of(&r) == "NotAllowedError");
        let r = self.asked("the next get after the download", "get", get.clone(), "get", None, Answer::Escape)?;
        check(&self.label(&format!("raises a fresh ask (Escape ended it: {r})")), err_of(&r) == "NotAllowedError");

        let r = self.asked(
            "a get after location.hash is set",
            "get",
            json!({"rp": RP, "hash": "h"}),
            "get",
            None,
            Answer::Escape,
        )?;
        check(&self.label(&format!("asks (got {r})")), err_of(&r) == "NotAllowedError");

        if self.wrapper_only() {
            let (id, _) = self.ask("get", get.clone())?;
            let r2 = self.plain("get", get.clone())?;
            check(
                &self.label(&format!("a second get while one is open rejects OperationError (got {r2})")),
                err_of(&r2) == "OperationError",
            );
            self.escape()?;
            self.done(&id)?;

            let cond = self.page.push("get", json!({"rp": RP, "mediation": "conditional"}));
            sleep(Duration::from_secs(3));
            check(&self.label("a conditional get is still pending after 3 s"), self.page.report(&cond).is_none());
            check(&self.label("with no ask"), self.no_ask()?);
            let (id, s) = self.ask("get", get.clone())?;
            check(
                &self.label(&format!("a modal get then shows its ask (got {:?})", s.page_ask())),
                kind_of(&s) == "passkey",
            );
            let rc = self.done(&cond)?;
            check(
                &self.label(&format!("and the conditional one rejects NotAllowedError (got {rc})")),
                err_of(&rc) == "NotAllowedError",
            );
            self.escape()?;
            self.done(&id)?;

            let r = self.plain("create", json!({"rp": RP, "mediation": "conditional"}))?;
            check(
                &self.label(&format!("a conditional create rejects NotAllowedError (got {r})")),
                err_of(&r) == "NotAllowedError",
            );
        }
        Ok(())
    }

    /// Step 5 (WebView2): requests the wrapper refuses, or reads as the spec does.
    fn malformed(&mut self) -> io::Result<()> {
        let Some(cred) = self.cred.clone() else { return Err(io::Error::other("no passkey to name")) };
        let r = self.watched("a 65-byte user.id", "create", json!({"rp": RP, "userLen": 65}))?;
        check(&self.label(&format!("a 65-byte user.id is a TypeError (got {r})")), err_of(&r) == "TypeError");
        let r = self.asked(
            "residentKey and userVerification 'future'",
            "create",
            json!({"rp": RP, "rk": "future", "uv": "future"}),
            "create",
            Some(&["Replace"]),
            Answer::Escape,
        )?;
        check(
            &self.label(&format!("the ask shows as if they were absent (ended by Escape: {r})")),
            err_of(&r) == "NotAllowedError",
        );
        let r = self.asked(
            "an excludeCredentials entry of type x naming the id",
            "create",
            json!({"rp": RP, "exclude": [{"type": "x", "id": cred.id}]}),
            "create",
            Some(&["Replace"]),
            Answer::Escape,
        )?;
        check(&self.label(&format!("still asks (ended by Escape: {r})")), err_of(&r) == "NotAllowedError");
        let r = self.watched("calls refused before any ask", "bad", json!({"rp": RP, "id": cred.id}))?;
        let ok = &r["ok"];
        check(
            &self.label(&format!("pubKeyCredParams of -257 is NotSupportedError (got {r})")),
            ok["alg"] == "NotSupportedError",
        );
        check(&self.label("an allowCredentials entry of type x is NotAllowedError"), ok["allow"] == "NotAllowedError");
        check(&self.label("a cross-platform attachment is NotAllowedError"), ok["attach"] == "NotAllowedError");
        check(&self.label("signalUnknownCredential with AAAAA is a TypeError"), ok["signal"] == "TypeError");
        let r = self.asked(
            "a challenge that is a Uint8Array view at offset 8",
            "create",
            json!({"rp": RP, "view": true}),
            "create",
            Some(&["Replace"]),
            Answer::Press("Replace"),
        )?;
        if self.verified("it is the challenge the page signed", &r) {
            self.cred =
                Some(Cred { id: r["ok"]["id"].as_str().unwrap_or_default().to_owned(), key: r["ok"]["key"].clone() });
        }
        Ok(())
    }

    /// Step 6: exactly four signals (the burst), each once, each read back through the next `get`.
    fn signals(&mut self) -> io::Result<()> {
        let Some(cred) = self.cred.clone() else { return Err(io::Error::other("no passkey to signal")) };
        let base = json!({"rp": RP, "userId": USER});
        let signal = |extra: Value| {
            let mut args = base.clone();
            args.as_object_mut().into_iter().for_each(|a| a.extend(extra.as_object().cloned().unwrap_or_default()));
            args
        };
        self.plain("signal", signal(json!({"kind": "details", "name": "new name"})))?;
        let seen = self.peek()?;
        check(
            &self.label(&format!("signalCurrentUserDetails renames the passkey in the next get (got {seen:?})")),
            seen == ["Use \"new name\""],
        );
        self.plain("signal", signal(json!({"kind": "accepted", "ids": ["AAAA"]})))?;
        let seen = self.peek()?;
        check(
            &self.label(&format!("signalAllAcceptedCredentials without the id hides it (got {seen:?})")),
            seen.is_empty(),
        );
        self.plain("signal", signal(json!({"kind": "accepted", "ids": [cred.id]})))?;
        let seen = self.peek()?;
        check(&self.label(&format!("with the id it is back (got {seen:?})")), seen == ["Use \"new name\""]);
        self.plain("signal", json!({"kind": "unknown", "rp": RP, "id": cred.id}))?;
        let seen = self.peek()?;
        check(&self.label(&format!("signalUnknownCredential removes it (got {seen:?})")), seen.is_empty());
        Ok(())
    }

    /// Step 7: a new passkey survives a restart of the app and signs with the same id; on CEF it survives the swap to
    /// WebView2 too. The removed one is gone.
    fn restart(&mut self) -> io::Result<()> {
        let r = self.asked(
            "a create after the removal",
            "create",
            json!({"rp": RP}),
            "create",
            Some(&["Save"]),
            Answer::Press("Save"),
        )?;
        if !self.verified("Save answers it", &r) {
            return Ok(());
        }
        let cred = Cred { id: r["ok"]["id"].as_str().unwrap_or_default().to_owned(), key: r["ok"]["key"].clone() };
        self.clean()?;
        quit(&mut self.inst, &format!("passkeys {} before the restart", self.view));
        let before = self.page.loads();
        self.inst =
            Instance::launch(self.exe, &self.profile, self.work, &format!("passkeys-restart-{}.log", self.view))?;
        let page = self.page;
        bring_up(&mut self.inst, || page.loads() > before)?;
        let args = json!({"rp": RP, "key": cred.key, "credId": cred.id});
        let r = self.asked(
            "a get after the restart",
            "get",
            args.clone(),
            "get",
            Some(&["Use \"u\""]),
            Answer::Press("Use \"u\""),
        )?;
        if self.verified("the new passkey signs with the same id", &r) {
            check(
                &self.label("and the removed one is gone: the get offered only the new one"),
                r["ok"]["id"] == cred.id.as_str(),
            );
        }
        if self.view == "cef" {
            let tab = self.inst.export_state("pk-tab")?.focused_id().to_owned();
            let before = self.page.loads();
            self.inst.send(&format!("SWAPTO {tab} webview2"))?;
            self.inst.send("WAITTABS")?;
            poll("the page to load in WebView2", STEP_TIMEOUT, || self.page.loads() > before)?;
            self.plain("ping", json!({}))?;
            let r = self.asked(
                "a get after the swap to WebView2",
                "get",
                args,
                "get",
                Some(&["Use \"u\""]),
                Answer::Press("Use \"u\""),
            )?;
            if self.verified("the passkey signs after the swap", &r) {
                check(&self.label("with the same id"), r["ok"]["id"] == cred.id.as_str());
            }
        }
        Ok(())
    }

    /// The second launch, with no wrapper (`NO_PASSKEY_SCRIPT_ENV`): every call is native, so only the blocker stands
    /// between a page and the Windows dialog. Each call must stay pending (then end with the page's abort), with no new
    /// broker.
    fn native(&mut self) -> io::Result<()> {
        let r = self.plain("ping", json!({}))?;
        check(
            &self.label(&format!("the wrapper is not installed in this launch (got {r})")),
            r["ok"]["wrapper"] == "undefined",
        );
        let calls = [
            (
                "a top-frame create with authenticatorAttachment cross-platform",
                json!({"op": "create", "rp": RP, "attach": "cross-platform"}),
            ),
            (
                "a top-frame get with hints hybrid and security-key",
                json!({"op": "get", "rp": RP, "hints": ["hybrid", "security-key"]}),
            ),
        ];
        for (what, args) in calls {
            let r = self.watched(what, "native", args)?;
            check(
                &self.label(&format!("{what} stays pending, then ends AbortError (got {r})")),
                r["ok"]["pending"] == true && r["ok"]["then"] == "AbortError",
            );
        }

        // A conditional get with a focused webauthn input, driven by page keys: pending or rejected, never a dialog.
        let watch = Watch::start(&self.baseline);
        let id = self
            .page
            .push("native", json!({"op": "get", "rp": RP, "mediation": "conditional", "input": true, "wait": 3000}));
        self.page.wait(&format!("{id}.started"), REPORT)?;
        self.inst.send("KEYPAGE ArrowDown")?;
        self.inst.send("KEYPAGE Enter")?;
        let r = self.done(&id);
        let found = watch.finish();
        let r = r?;
        println!("passkeys {}: a native conditional get with a focused input and ArrowDown, Enter: {r}", self.view);
        let keys: Vec<&str> =
            r["ok"]["keys"].as_array().map_or(vec![], |k| k.iter().filter_map(Value::as_str).collect());
        check(
            &self.label(&format!("the page's input saw ArrowDown and Enter (keydowns {keys:?})")),
            keys.contains(&"ArrowDown") && keys.contains(&"Enter"),
        );
        check(
            &self.label("a native conditional get is pending or rejected, and OperationError is not why"),
            r["ok"]["pending"] == true || r["ok"]["early"].is_string() && r["ok"]["early"] != "OperationError",
        );
        check(&self.label(&format!("and opened no CredentialUIBroker.exe ({})", describe(&found))), found.is_empty());
        let r = self.watched(
            "a native get with mediation immediate",
            "native",
            json!({"op": "get", "rp": RP, "mediation": "immediate"}),
        )?;
        println!("passkeys {}: a native get with mediation immediate: {r}", self.view);
        check(
            &self.label("it stays pending or rejects, and OperationError is not why"),
            r["ok"]["pending"] == true || r["ok"]["early"].is_string() && r["ok"]["early"] != "OperationError",
        );

        self.frame_rounds("native")
    }
}

/// The steps, in the order they run.
const STEPS: [&str; 8] = ["basics", "create", "lies", "ending", "malformed", "signals", "restart", "native"];

/// Why `STEPS` (a space-separated subset of `STEPS`; unset runs all) cannot be run: it names a step that does not
/// exist, or none at all, which would run nothing and print ok.
fn steps_error(var: Option<&str>) -> Option<String> {
    let only = var?;
    let unknown: Vec<&str> = only.split_whitespace().filter(|s| !STEPS.contains(s)).collect();
    match (only.split_whitespace().next(), unknown.is_empty()) {
        (None, _) => Some(format!("STEPS={only:?} selects no step (known: {STEPS:?})")),
        (_, false) => Some(format!("STEPS names unknown step(s) {unknown:?} (known: {STEPS:?})")),
        _ => None,
    }
}

/// Whether step `name` runs: all do unless `STEPS="create lies"` names some (the later ones need `create`'s passkey).
fn wanted(name: &str) -> bool {
    std::env::var("STEPS").map_or(true, |only| only.split_whitespace().any(|s| s == name))
}

/// Runs `f` as the step `name`, then brings the tab back to a clean `a.localhost` for the next.
fn step(d: &mut Drive, name: &str, f: impl FnOnce(&mut Drive) -> io::Result<()>) {
    if !wanted(name) {
        return;
    }
    guarded(&format!("{} passkeys {name}", d.view), || f(d));
    guarded(&format!("{} passkeys {name} (clean up)", d.view), || d.clean());
}

pub(crate) fn passkeys(ctx: &mut Ctx) -> io::Result<()> {
    if let Some(error) = steps_error(std::env::var("STEPS").ok().as_deref()) {
        check(&format!("passkeys: {error}"), false);
        return Ok(());
    }
    let (exe, work) = (ctx.exe.as_path(), ctx.work.as_path());
    for view in views() {
        let _t = Section::start(&format!("passkeys-{view}"));
        guarded(&format!("{view} passkeys"), || run(exe, work, &view));
        guarded(&format!("{view} passkeys native"), || run_native(exe, work, &view));
    }
    Ok(())
}

/// A launch of the app on a fresh profile with one tab on the top page, on `envs`.
fn launch<'a>(
    exe: &'a Path,
    work: &'a Path,
    view: &'a str,
    page: &'a Page,
    name: &str,
    envs: &[(&str, &str)],
) -> io::Result<Drive<'a>> {
    let tabs = [(page.url(RP, "/"), None)];
    let (mut inst, profile) = launch_seeded(exe, work, view, name, &tabs, &[default_jar_node()], envs)?;
    bring_up(&mut inst, || page.loads() > 0)?;
    let id = default_jar_id(exe, &profile.join("session.mnf"))?;
    let jar = profile.join("jars").join(format!("{id}.json"));
    Ok(Drive { exe, work, view, page, baseline: brokers(), inst, profile, jar, cred: None })
}

fn run(exe: &Path, work: &Path, view: &str) -> io::Result<()> {
    let page = Page::start()?;
    let mut d = launch(exe, work, view, &page, "passkeys", &[])?;
    println!("passkeys {view}: {} CredentialUIBroker.exe running at the start", d.baseline.len());
    step(&mut d, "basics", |d| d.basics());
    step(&mut d, "create", |d| d.create());
    step(&mut d, "lies", |d| d.lies());
    step(&mut d, "ending", |d| d.ending());
    if d.wrapper_only() {
        step(&mut d, "malformed", |d| d.malformed());
    }
    step(&mut d, "signals", |d| d.signals());
    step(&mut d, "restart", |d| d.restart());
    quit(&mut d.inst, &format!("passkeys {view}"));
    Ok(())
}

fn run_native(exe: &Path, work: &Path, view: &str) -> io::Result<()> {
    if !wanted("native") {
        return Ok(());
    }
    let page = Page::start()?;
    let mut d = launch(exe, work, view, &page, "passkeys-native", &[(NO_PASSKEY_SCRIPT_ENV, "1")])?;
    step(&mut d, "native", |d| d.native());
    quit(&mut d.inst, &format!("passkeys {view} native"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::steps_error;

    #[test]
    fn steps_must_name_known_steps_and_at_least_one() {
        assert_eq!(steps_error(None), None);
        assert_eq!(steps_error(Some("create lies")), None);
        assert_eq!(steps_error(Some("  native ")), None);
        assert!(steps_error(Some("")).unwrap().contains("no step"));
        assert!(steps_error(Some("   ")).unwrap().contains("no step"));
        let typo = steps_error(Some("create lise")).unwrap();
        assert!(typo.contains("lise") && typo.contains("unknown"), "{typo}");
    }
}
