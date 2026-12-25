//! The app's one way out to another program: a file or link handed to whatever the system has for it. Every other
//! module asks `App::open_outside` and never opens a program itself (`gate`'s `limits.rs` checks that
//! `ShellExecute` appears here alone; `reveal.rs` still opens folders).

use super::*;
use std::path::{Path, PathBuf};

/// What is handed to another program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A PDF file, opened by its program for paper. The path must end in `.pdf`, since Windows picks the program by
    /// extension.
    Pdf(PathBuf),
}

impl Target {
    /// What `EXPORTSTATE`'s `opened` lists for it.
    fn record(&self) -> String {
        match self {
            Target::Pdf(path) => format!("pdf:{}", path.display()),
        }
    }

    /// Whether the system will pick the right program for it, and there is something to open: a file that is gone
    /// would get Windows' own error box.
    fn openable(&self) -> bool {
        match self {
            Target::Pdf(path) => path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) && path.is_file(),
        }
    }
}

impl App {
    /// The only way out to another program. A target that wouldn't open as intended is toasted and dropped. Under
    /// `cfg(test)` or `--headless` it records the target instead (`HeadlessDebug::opened`): no test or gate run opens
    /// a real program.
    pub(crate) fn open_outside(&mut self, target: Target) {
        if !target.openable() {
            self.queue_toast_once("Couldn't open this file".to_string());
        } else if cfg!(test) || self.headless {
            self.debug.opened.push(target.record());
        } else {
            launch(&target);
        }
    }
}

/// Hands `target` to the system on a short-lived thread, so a slow program start never blocks the event loop. A
/// failure is logged by kind and error code, never by path.
fn launch(target: &Target) {
    let Target::Pdf(path) = target;
    let path: PathBuf = path.clone();
    std::thread::spawn(move || {
        if let Err(code) = shell_open(&path) {
            eprintln!("couldn't open a pdf: error {code}");
        }
    });
}

/// `ShellExecuteExW` with a null verb (the default one) and no parameters. It runs with `SEE_MASK_NOASYNC`, which
/// the docs ask of a call from a thread that ends soon after, on a thread that initialises COM as apartment-threaded.
#[cfg(windows)]
fn shell_open(path: &Path) -> Result<(), i32> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};

    /// `SW_SHOWNORMAL`, which lives in a `windows` feature this crate has no other use for.
    const SHOW_NORMAL: i32 = 1;
    let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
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
fn shell_open(path: &Path) -> Result<(), i32> {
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
