// Check for foreground-ask.mjs: which commands count as foreground runs. Run: node .claude/hooks/foreground-ask-check.mjs
import { foregroundRun } from "./foreground-ask.mjs";

const runs = [
  "target/debug/gate.exe native",
  "target\\debug\\gate.exe focus-loss C:\\tmp",
  `powershell -NoProfile -File run.ps1 -Kind gate -Command 'target\\debug\\gate.exe native'`,
  "cargo run -p gate -- native",
  "powershell -NoProfile -File scripts/keylat.ps1 -Runs 5",
  "& .\\scripts\\lift.ps1",
  "scripts/foreground-watch.ps1 -Seconds 8",
  "cd x && ./scripts/foreground.ps1 -ProcessId 4",
  "target/debug/gate.exe switched -- powershell -NoProfile -File scripts/keylat.ps1",
  `"target/debug/gate.exe" native`,
  `for /L %i in (1,1,12) do @(set "CASES=ctrl-l-type"&& target\\debug\\gate.exe native)`,
  "gate native",
];
const not = [
  "head -20 scripts/keylat.ps1",
  "grep -n native crates/gate/src/main.rs",
  "git diff scripts/lift.ps1",
  "target/debug/gate.exe all LOG full",
  "cargo test -p gate native",
  "target/debug/gate.exe tier",
  "target/debug/gate.exe desktop-watchdog 4 60",
  "cargo test -p gate switched",
  "git commit -q -F - <<'EOF'\nfix: gate native's ctrl-l-type lost keys\nEOF",
  "grep -n 'gate native' PARKED.md",
  "git log --grep='gate focus-loss'",
  `git commit -m "PARKED: gate switched holds the screen"`,
];
let bad = 0;
for (const c of runs) if (!foregroundRun(c)) (bad++, console.log(`MISSED: ${c}`));
for (const c of not) if (foregroundRun(c)) (bad++, console.log(`FALSE ASK: ${c}`));
console.log(bad ? `FAIL ${bad}` : `PASS ${runs.length + not.length}`);
process.exit(bad ? 1 : 0);
