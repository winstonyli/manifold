//! Parts of one stage run at the same time, each as a `gate` process of its own: `shots-aa`'s two passes and the window
//! sizes of `layout` and `chrome-shots-sizes`, which mostly wait for the app. A process and not a thread, so each part
//! keeps its own failure count, work dir and output: a part's output goes to a file and is printed whole once it ends,
//! never mixed with another's.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::check::{check, skip};
use crate::instance::job;

/// `gate <stage>`, this exe, with its work dir under `work`.
pub(crate) fn part(stage: &str, work: &Path) -> io::Result<Command> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(stage).arg(work);
    Ok(c)
}

/// Starts every part, then prints each one's output in the order given and checks its exit code (3: it skipped a case,
/// `check::skip`). A part that failed has printed why; the parts are in the instances' job, so none outlives this
/// process.
pub(crate) fn run(work: &Path, parts: Vec<(String, Command)>) -> io::Result<()> {
    let mut running = Vec::new();
    for (name, mut c) in parts {
        let log = work.join(format!("{name}.part.log"));
        let out = File::create(&log)?;
        let child = c.stdin(Stdio::null()).stderr(out.try_clone()?).stdout(out).spawn()?;
        job::assign(&child);
        running.push((name, log, child));
    }
    for (name, log, mut child) in running {
        let status = child.wait()?;
        println!("== {name}");
        io::stdout().write_all(&fs::read(&log)?)?;
        if status.code() == Some(3) {
            skip(&format!("{name}: a case could not run"));
        } else {
            check(&format!("{name}: the part ends with 0 ({status})"), status.success());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{failures, skips};

    fn cmd(script: &str) -> Command {
        let mut c = Command::new("cmd");
        c.args(["/c", script]);
        c
    }

    /// Each of the first two parts waits for a file the other writes: run one after the other, the first would give up.
    /// The counts are the process's, which other tests raise, so this reads the files and not a count that stayed.
    #[test]
    fn parts_run_at_the_same_time_and_a_bad_one_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let meet = |mine: &str, theirs: &str| {
            let wait = format!("for /l %i in (1,1,30) do @if exist {theirs} (echo x>{mine}-met& exit 0) else (ping -n 2 127.0.0.1 >nul)");
            let mut c = cmd(&format!("echo x>{mine}& {wait}"));
            c.current_dir(tmp.path());
            c
        };
        let (failed, skipped) = (failures(), skips());
        let parts = [("a", meet("a", "b")), ("b", meet("b", "a")), ("bad", cmd("exit 1")), ("odd", cmd("exit 3"))];
        run(tmp.path(), parts.map(|(name, c)| (name.to_owned(), c)).into()).unwrap();
        assert!(tmp.path().join("a-met").exists() && tmp.path().join("b-met").exists());
        assert!(failures() > failed && skips() > skipped);
    }
}
