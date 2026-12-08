# manifold

## Branches

`kind: app` (see VERSIONING.md). Version field: workspace `Cargo.toml`; changelog: `CHANGELOG.md`; format versions: `PROTOCOL_VERSION`, `RENDER_PROTOCOL_VERSION`, the store `FORMAT_VERSION`s.

Work on `main`. A release is a version bump commit plus an annotated `vX.Y.Z` tag on `main`, and only when the user asks for one. New branches and worktrees start from `main` and merge back into it. A hotfix for an old release branches from its tag as `release/x.y` and is deleted after. See README "Branches".

## Formatting and lints

Run `cargo fmt --all` before each commit. `cargo fmt --all --check` and `cargo lint -j 8 -- -D warnings` must pass (`lint`, `unit` and `unit-linux` are aliases in `.cargo/config.toml`, the one list of crate sets; CEF is left out of `lint` and `unit` because its build script needs the CEF download, WebKit builds only on Linux, and Servo does build on Windows but takes about 33 minutes, see README "Building Servo on its own"); `.githooks/pre-commit` checks both when Rust files are staged (enable once per clone: `git config core.hooksPath .githooks`). Never bypass it with `--no-verify`. Don't silence a lint to pass: fix it, or `#[allow(..., reason = "...")]` it saying why (the workspace lint `allow_attributes_without_reason` enforces the reason). The style is `rustfmt.toml` (width 120, `use_small_heuristics = "Max"`, comments wrapped at 120 too: `wrap_comments` needs the pinned nightly rustfmt). A trailing comment too long for its line goes on the line above, since rustfmt wraps it into a ragged column. Mark an item `#[rustfmt::skip]` only where hand layout carries meaning, such as an enum of one-line struct variants (a doc comment on any variant makes rustfmt expand them all). The workspace-wide reformats are listed in `.git-blame-ignore-revs`; run `git config blame.ignoreRevsFile .git-blame-ignore-revs` once per clone.

## Layout limits

`crates/gate/src/limits.rs` (run by `cargo unit`) fails on a production file over 1,200 lines, an inline `mod tests {` block of 250 or more, or more than the capped number of direct `App` fields. Existing offenders sit in its allowlists at their current size, and an entry that no longer matches its file fails too, so the lists only shrink: split by responsibility (`foo.rs` + `foo/`, tests to `foo/tests.rs`) rather than raising a ceiling. Lower `APP_FIELDS_MAX` when fields move into groups.

## Tests and the user's profile

No test may read or write the real `%APPDATA%\manifold`. Every path into it starts from `profile::dir()` (or `profile::view_data_dir()`, the `etcetera` directory inside it), both `None` under `cfg(test)`, and `App::default()` reads no file (the startup path `App::load()` does), so a test that uses it gets defaults. A test that needs files uses `store::testutil::temp_dir` and passes the path in. `profile::tests` fails if any other source file mentions `"APPDATA"` or `etcetera`.

## Tagging

Tag only with `target/debug/gate.exe release-tag vX.Y.Z` (after `cargo build -p gate`) on the bump commit, once the pre-tag gate below has passed on it; never build the tag message by hand. Then push on request. See README "Releases".

## Gate

Before merging or tagging, run `target/debug/gate.exe all LOG full` (sync, store, mirror, session or engine changes), `light` (UI code that writes the store or reaches an engine, scripts) or `ui` (drawing, input and view-state modules, docs; `target/debug/gate.exe tier` advises) after `cargo build -j 8 -p manifold -p manifold-view-webview2 -p manifold-view-pdfium -p gate` (`-p manifold` alone leaves the WebView2 host and PDF view old, and the stages run `target/debug/gate`; after rebuilding the CEF host, run `target/debug/gate.exe sync-runtime-deps`, else every stage fails with "cef-runtime/manifold-view-cef.exe is older than the built one"), detached at BelowNormal; see README "Headless mode". Report CPU load and Defender state with the result. Launch it through `~/.claude/runs/run.ps1` (RUNS.md), which records both: `-Kind gate -Command 'cargo build ... && target\debug\gate.exe all "%RUN_DIR%\gate-log.txt" full'` (from bash; quote the log path with plain `"`, it has a space, and a `\"` reaches the gate literally and splits the path: "mode must be full, light or ui"), with `-Detach`; then set the row's headline from the log's last lines.
