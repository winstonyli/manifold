//! `gate shots-aa`: `chrome-shots` twice, compared.

use std::fs;
use std::io;
use std::path::PathBuf;

use super::default_out;
use crate::check::{check, note_failure};
use crate::overlap;
use crate::windows_main::Ctx;

/// `chrome-shots` twice at the same time, into `OUT/a` and `OUT/b` (default `target/shots-aa`, emptied first), then
/// `shots-diff` of the two. Fails unless every shot matches pixel for pixel: a shot that depends on more than the
/// commit (a settle's path, how long a step took, a port) shows up here before it confuses a comparison across
/// commits. Running at the same time, it can't see a shot that shows the time of day (none does, 2026-12-23).
pub(crate) fn shots_aa(ctx: &mut Ctx) -> io::Result<()> {
    let out = std::env::var_os("OUT").map_or_else(|| default_out(&ctx.exe, "shots-aa"), PathBuf::from);
    let mut passes = Vec::new();
    for leaf in ["a", "b"] {
        let _ = fs::remove_dir_all(out.join(leaf));
        let mut pass = overlap::part("chrome-shots", &ctx.work)?;
        pass.env("OUT", out.join(leaf));
        passes.push((leaf.to_owned(), pass));
    }
    overlap::run(&ctx.work, passes)?;
    match crate::shots_img::diff_trees(&out.join("a"), &out.join("b")) {
        Ok((lines, same)) => {
            lines.iter().for_each(|l| println!("{l}"));
            check("the two runs' shots match pixel for pixel", same);
        }
        Err(e) => {
            println!("FAIL: shots-diff: {e}");
            note_failure();
        }
    }
    Ok(())
}
