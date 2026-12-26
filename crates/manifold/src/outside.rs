//! The app's one way out to another program: a file or link handed to whatever the system has for it. Every other
//! module asks `App::open_outside` and never opens a program itself (`gate`'s `limits.rs` checks that
//! `ShellExecute` appears here alone; `reveal.rs` still opens folders).

use super::*;
use manifold_view_protocol::outside_scheme;
use std::path::PathBuf;

/// What is handed to another program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A PDF file, opened by its program for paper. The path must end in `.pdf`, since Windows picks the program by
    /// extension.
    Pdf(PathBuf),
    /// A link that belongs to another program (`mailto:`, `zoommtg:`): opened by whatever the system has for its
    /// scheme. A scheme `refused_scheme` names is never opened, whoever asks.
    Link(String),
}

impl Target {
    /// What `EXPORTSTATE`'s `opened` lists for it.
    fn record(&self) -> String {
        match self {
            Target::Pdf(path) => format!("pdf:{}", path.display()),
            Target::Link(link) => format!("link:{link}"),
        }
    }

    /// The toast for a target that is not opened.
    fn failure(&self) -> &'static str {
        match self {
            Target::Pdf(_) => "Couldn't open this file",
            Target::Link(_) => "Couldn't open this link",
        }
    }

    /// Whether the system will pick the right program for it, and there is something to open: a file that is gone
    /// would get Windows' own error box.
    fn openable(&self) -> bool {
        match self {
            Target::Pdf(path) => path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) && path.is_file(),
            Target::Link(link) => {
                outside_scheme(link).is_some_and(|scheme| !crate::page_asks::launch::refused_scheme(&scheme))
            }
        }
    }
}

impl App {
    /// The only way out to another program. A target that wouldn't open as intended is toasted and dropped. Under
    /// `cfg(test)` or `--headless` it records the target instead (`HeadlessDebug::opened`): no test or gate run opens
    /// a real program.
    pub(crate) fn open_outside(&mut self, target: Target) {
        // `openable` judges the parsed link (`outside_scheme`), so that is the text recorded and handed over.
        let target = match target {
            Target::Link(link) => Target::Link(url::Url::parse(&link).map_or(link, String::from)),
            target => target,
        };
        if !target.openable() {
            self.queue_toast_once(target.failure().to_string());
        } else if cfg!(test) || self.headless {
            self.debug.opened.push(target.record());
        } else {
            launch(&target);
        }
    }

    /// The program that opens `scheme:` links; `None` when none is set up. In a test or with `--headless` every
    /// scheme has `Test Program` but `nothing-handles-this`, so what a run shows does not depend on the machine.
    pub(crate) fn outside_program(&self, scheme: &str) -> Option<String> {
        if cfg!(test) || self.headless {
            return (scheme != "nothing-handles-this").then(|| "Test Program".to_owned());
        }
        program_for(scheme)
    }
}

/// Quotes, spaces and control characters as %XX; everything else unchanged. What a program is handed must be one
/// token that no quote can end early.
fn escaped(link: &str) -> String {
    let mut out = String::with_capacity(link.len());
    for c in link.chars() {
        if c == '"' || c == ' ' || c.is_control() {
            let mut buf = [0u8; 4];
            c.encode_utf8(&mut buf).bytes().for_each(|b| out.push_str(&format!("%{b:02X}")));
        } else {
            out.push(c);
        }
    }
    out
}

/// The name of the program the system opens `scheme:` links with, `None` when it has none.
#[cfg(windows)]
fn program_for(scheme: &str) -> Option<String> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME};

    let mut name = [0u16; 260];
    let mut len = name.len() as u32;
    // SAFETY: `name` and `len` outlive the call and `len` is its length in characters.
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_FRIENDLYAPPNAME,
            &HSTRING::from(scheme),
            None,
            Some(PWSTR(name.as_mut_ptr())),
            &mut len,
        )
    };
    if result.is_err() {
        return None;
    }
    let name = String::from_utf16_lossy(&name[..(len as usize).saturating_sub(1).min(name.len())]);
    (!name.is_empty()).then_some(name)
}

/// No registry of programs here: the scheme's own name stands for what `xdg-open` picks.
#[cfg(not(windows))]
fn program_for(scheme: &str) -> Option<String> {
    Some(scheme.to_owned())
}

/// Hands `target` to the system on a short-lived thread, so a slow program start never blocks the event loop. A
/// failure is logged by kind and error code, never by path.
fn launch(target: &Target) {
    let (what, file): (&str, std::ffi::OsString) = match target {
        Target::Pdf(path) => ("a pdf", path.clone().into_os_string()),
        Target::Link(link) => ("a link", escaped(link).into()),
    };
    std::thread::spawn(move || {
        if let Err(code) = shell_open(&file) {
            eprintln!("couldn't open {what}: error {code}");
        }
    });
}

/// `ShellExecuteExW` with a null verb (the default one) and no parameters. It runs with `SEE_MASK_NOASYNC`, which
/// the docs ask of a call from a thread that ends soon after, on a thread that initialises COM as apartment-threaded.
#[cfg(windows)]
fn shell_open(path: &std::ffi::OsStr) -> Result<(), i32> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};

    /// `SW_SHOWNORMAL`, which lives in a `windows` feature this crate has no other use for.
    const SHOW_NORMAL: i32 = 1;
    let file: Vec<u16> = path.encode_wide().chain(Some(0)).collect();
    // SAFETY: `file` is NUL-terminated and outlives the call; the struct is plain data whose unused fields stay zero.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            // No SEE_MASK_FLAG_NO_UI, by decision: with no PDF program set up, Windows' own "how do you want to open
            // this" box is the useful answer.
            fMask: SEE_MASK_NOASYNC,
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SHOW_NORMAL,
            ..Default::default()
        };
        let result = ShellExecuteExW(&mut info);
        if com {
            CoUninitialize();
        }
        result.map_err(|e| e.code().0)
    }
}

/// `xdg-open` with the one argument.
#[cfg(not(windows))]
fn shell_open(path: &std::ffi::OsStr) -> Result<(), i32> {
    let status =
        std::process::Command::new("xdg-open").arg(path).status().map_err(|e| e.raw_os_error().unwrap_or(-1))?;
    if status.success() {
        Ok(())
    } else {
        Err(status.code().unwrap_or(-1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn toasts(app: &App) -> Vec<String> {
        app.toasts.save_toast_queue.iter().cloned().collect()
    }

    /// A real file named `name`, in a fresh temp folder.
    fn file(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"x").unwrap();
        path
    }

    #[test]
    fn a_link_is_escaped() {
        assert_eq!(escaped("mailto:a b\"c\n"), "mailto:a%20b%22c%0A");
        assert_eq!(escaped("https://a.test/%20x?q=é&r=1"), "https://a.test/%20x?q=é&r=1");
        assert_eq!(escaped("a\u{85}\u{7f}b"), "a%C2%85%7Fb", "a control character past ASCII, as its bytes");
    }

    #[test]
    fn a_link_opens_only_on_a_scheme_a_program_owns() {
        let mut app = App::default();
        for ok in ["mailto:a@b.c", "zoommtg://x", "tel:+1"] {
            app.open_outside(Target::Link(ok.into()));
        }
        for bad in ["https://a.test/", "javascript:alert(1)", "ms-msdt:x", "file:///c:/x", "not a url", "c:\\x.exe"] {
            app.open_outside(Target::Link(bad.into()));
        }
        assert_eq!(app.debug.opened, ["link:mailto:a@b.c", "link:zoommtg://x", "link:tel:+1"]);
        assert_eq!(toasts(&app), ["Couldn't open this link"]);
    }

    #[test]
    fn what_is_judged_is_what_is_opened() {
        let mut app = App::default();
        // `outside_scheme` judges the parsed link: blanks around it, tabs and newlines inside it and the scheme's
        // case are the URL parser's to settle, so the recorded (and handed-over) text is what it made.
        app.open_outside(Target::Link(
            "  MAILTO:a@b.c
"
            .into(),
        ));
        app.open_outside(Target::Link("zoommtg://x/jo	in?a b".into()));
        assert_eq!(app.debug.opened, ["link:mailto:a@b.c", "link:zoommtg://x/join?a%20b"]);
    }

    #[test]
    fn a_test_has_a_program_for_every_scheme_but_one() {
        let app = App::default();
        assert_eq!(app.outside_program("zoommtg").as_deref(), Some("Test Program"));
        assert_eq!(app.outside_program("nothing-handles-this"), None);
    }

    #[test]
    fn opening_in_a_test_records_it() {
        let dir = crate::store::testutil::temp_dir("outside-records");
        let path = file(&dir, "a.pdf");
        let mut app = App::default();
        app.open_outside(Target::Pdf(path.clone()));
        assert_eq!(app.debug.opened, [format!("pdf:{}", path.display())]);
        assert!(toasts(&app).is_empty());
    }

    #[test]
    fn only_a_pdf_path_is_opened_as_paper() {
        let dir = crate::store::testutil::temp_dir("outside-paper");
        let mut app = App::default();
        for bad in ["x.exe", "x", "x.pdf.exe"] {
            app.open_outside(Target::Pdf(file(&dir, bad)));
        }
        assert!(app.debug.opened.is_empty());
        // One toast for the three: the same cause shows once.
        assert_eq!(toasts(&app), ["Couldn't open this file"]);
        let upper = file(&dir, "x.PDF");
        app.open_outside(Target::Pdf(upper.clone()));
        assert_eq!(app.debug.opened, [format!("pdf:{}", upper.display())]);
    }

    #[test]
    fn a_missing_pdf_is_not_opened() {
        let dir = crate::store::testutil::temp_dir("outside-missing");
        let mut app = App::default();
        app.open_outside(Target::Pdf(dir.join("gone.pdf")));
        // A folder named like a PDF is no file either.
        std::fs::create_dir(dir.join("dir.pdf")).unwrap();
        app.open_outside(Target::Pdf(dir.join("dir.pdf")));
        assert!(app.debug.opened.is_empty());
        assert_eq!(toasts(&app), ["Couldn't open this file"]);
    }
}
