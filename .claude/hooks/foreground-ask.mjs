// PreToolUse hook (Bash, PowerShell): a command that runs a foreground test asks the user first, in every
// permission mode, auto included. These runs take the screen, the keyboard and the mouse while they run (on a
// desktop switched to the screen, `gate::desktop::switched`, or on the user's own), so the user must be told before
// each one, not once per session.
//
// Foreground runs: `gate native` and `gate focus-loss` (the stages marked `on_input_desktop` in
// crates/gate/src/main.rs), `gate switched -- CMD`, and the scripts keylat.ps1, lift.ps1, foreground.ps1 and
// foreground-watch.ps1 when run (reading or grepping them is not a run). Check: node .claude/hooks/foreground-ask-check.mjs

import { readFileSync } from "node:fs";

// The gate binary followed by the stage, with the binary in command position: the start, after a chain operator or
// `(`, or as a path's last part (`target\debug\gate.exe`). Not text that names a stage: a commit message, a grep
// pattern, or cargo's `-p gate` followed by a test filter.
const STAGES = /(?:^|[;&|(]\s*|[\\/])gate(?:\.exe)?["']?\s+(?:--\s+)?(native|focus-loss|switched)\b/;
const CARGO_RUN = /\bcargo\s+run\b[^\n]*-p\s+gate\b[^\n]*\s(native|focus-loss|switched)\b/;
// A script runs when it is the command itself, follows `-File`, `&` or a pipe/chain operator, never as an argument.
const SCRIPTS = /(?:^|[;|&(]\s*|-File\s+|&\s*)["']?[^\s"';|&]*?\b(keylat|lift|foreground|foreground-watch)\.ps1\b/m;

export function foregroundRun(command) {
  const m = STAGES.exec(command) || CARGO_RUN.exec(command) || SCRIPTS.exec(command);
  return m ? m[1] : null;
}

if (import.meta.main) {
  const input = JSON.parse(readFileSync(0, "utf8"));
  const what = foregroundRun(input.tool_input?.command ?? "");
  if (what) {
    console.log(JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "ask",
        permissionDecisionReason: `Foreground run (${what}): it takes the screen, keyboard and mouse while it runs. Approve only if you are ready to keep your hands off.`,
      },
    }));
  }
}
