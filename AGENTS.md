# AGENTS.md — Local Mindmap

Desktop app of the Local suite: **pure Rust + forked egui**, no webview/React/TS. Mind maps with
a balanced layout in all four directions, saved as `.tmind` files; the layout, the format and the exports are
pinned by the tests.

Structure and rules come from the craft standard (`docs/planos/padrao-craft.md` in dev-notes).

## How work reaches `main` (common to every Local app)

This repository is one of the Local apps. The suite-wide rules live in the maintainer's private
`dev-notes` repository (`AGENTS.md`, `MEMORY.md`, `docs/git-protocol.md`, `docs/planos/padrao-craft.md`).
**If you are an agent and that repository is not on this machine, stop and ask the maintainer before
changing anything:** the rules below are the summary, not the whole.

- **Never in the main checkout.** Work in a worktree `<root>/worktree-claude/<repo>-<topic>` on a
  branch `claude/<topic>`, created from an up-to-date `origin/main`; push the branch. The main
  checkout stays clean on `main`. Nothing is committed directly to `main`.
- **Commits:** in Portuguese, one intent per commit, no `Co-Authored-By`. Everything published in the
  repository (README, ROADMAP, docs, code comments, this file) is in English.
- **Local gate before every push:** `cargo xtask ci` (format, clippy with `-D warnings`, build, unit
  and kittest tests, the app's own checks, `cargo deny`, the `local-libs` mirror check). Never
  `cargo fmt --all`: it reformats the vendored code in `libs/`. Changed `packaging/`? The gate still
  runs: tests read the `.wxs`, `.desktop` and metainfo files.
- **Release only through `release.sh`** (`Styx-Studios-Crates/scripts/release.sh <app> <branch> <X.Y.Z>`
  in `dev-notes`): it merges the green branch, bumps the version, waits for CI on `main` and pushes
  the tag; GitHub Actions builds and publishes. Never create a tag or a release by hand. Changes that
  do not alter the binary (docs, this file, README, workflows, `deny.toml`) need no release: open a
  pull request from the `claude/<topic>` branch, wait for green CI and merge it; no version bump, no tag.
- **Delivery standard** for code and UI:
  - a clean-context review of each unit before the next one;
  - a test that fails without the change for every bug, and a test for every new function;
    `cargo test` never reads or writes the user's real settings, files or AI connections;
  - UI: a visual pass in light and dark, at the window's minimum width and at about 1100 px, using
    mouse **and** keyboard;
  - accessibility: every new or touched control has a name, the right role and works from the
    keyboard (visible focus, Tab order, Enter/Space, Esc), with an automatic kittest check on the
    AccessKit tree;
  - docs that the change made false (README, ROADMAP, this file) fixed in the same change.
- **Dependencies:** every added, removed or updated dependency needs the committed `Cargo.lock` and a
  line in the suite's dependency inventory (kept in a private repository of the organization). No git dependencies.
- **Shared code** (`craft-update`, `craft-mcp`, `craft-ai-ui`, `craft-icons`, `craft-palette` under
  `libs/craft-libs/crates/`, the fonts under `assets/craft-fonts/`, and `libs/local-ai/` where the app
  has it): these are mirrors of `Styx-Studios/local-libs` and `Styx-Studios/local-ai`. Change them at
  the source and sync; `scripts/check-mirror.sh` fails otherwise.
- **Secrets:** never read, copy or print keys, keystores, passphrases or `.env` files.

## Rules
- **No git sources:** no dependency may point to `git+` (CI checks it; this applies to the root
  `Cargo.lock` and to the one in `libs/craft-libs`). Everything comes from crates.io (pinned by the lock) or from
  `libs/` (vendored). A new dependency must also be pure Rust (no C).
- **egui/winit/craft-libs from the vendored fork**, never from crates.io; never `lab-ui`.
- **craft-update has a single source** (`Styx-Studios/local-libs`): the copy in `libs/craft-libs/crates/update`
  is a mirror — changes are made at the source and replicated with `scripts/sync.ps1 -Mode push`. **Every** change at the
  source runs `rustfmt --edition 2024` at the root of `local-libs` before the commit (the config
  `max_width=150`/`use_small_heuristics="Max"` lives there); without it CI's rustfmt reformats the whole crate
  in the wrong style and the damage spreads to every app of the suite.
- **Never-crash:** no `unwrap`/`expect`/`panic!`/`unreachable!`/`todo!` outside tests (clippy
  blocks them), `unsafe` denied (the one exception is the `remove_var` of the control token's variable near the
  top of `main`, which `#[allow]`s it there alone; a test counts them). Every input (path, file, argument) is hostile until proven
  otherwise.
- **The map belongs to the user:** no field lost in the `.tmind` round-trip, no field added that the file
  did not have (`updatedAt` aside, which an edit stamps), no non-atomic write, and no save over a file another
  program changed without asking (`Document::save_checked`; the stamp of the file is kept by the recovery copy
  too), no export over the map's own file, and no edits dropped by an Open answer that did not ask. The
  `.tmind` bytes a save writes are fixed by `crates/model/tests/file_format.rs` (`tests/saved/`). Recovery copies live in the app's folder, never next to or over the user's file; tests point
  them at a temp dir (`attach_recovery_for_test` or `LOCALMINDMAP_RECOVERY_DIR`), never at the real folder. Proprietary format? Only `.tmind`, which is open and existed before this app.
- **Disk:** on the maintainer's workstation the `target/` policy of `dev-notes` (`MEMORY.md` §4) applies; elsewhere, `cargo clean` when done.

## What a change must not break
- **The first statement of `main`** is `let opengl = craft_platform::graphics::answer_opengl_probe();`, and nothing
  goes before it: to try the OpenGL driver, the app starts a copy of itself, and that copy runs whatever comes first.
  `main_answers_the_opengl_probe_first` refuses anything else there, and `tests/opengl_probe_copy.rs` (Windows) runs
  the program as that copy.
- **The window opens through `craft_platform::graphics::Launch`** (`opening()`), never `eframe::run_native`: backends,
  second start, translated message and a non-zero exit code when nothing opens, and `graphics.log` beside the other
  logs. `creator()` owns the settings, the map to open, the recovery folder, the control channel and the roots:
  `Launch` runs it once at most, and drops it, with the channel and its token file, when no window opens.
- **Nothing makes a folder of the new name before `system::migrate_old_names()`**, which runs once per process, after
  the paths that only print or serve (`mcp`, `run`, `commands`, `--version`, `--help`: they migrate nothing). When the
  move fails, `legacy::settings_dir()` keeps this run in the old-named folder and the next start tries again: whoever
  needs the settings folder asks it, not `system::config_dir()`. `graphics.log` is not written in such a run.
- **The tests stay out of the system of whoever runs them.** The folders, the keychain, the updater and the saved AI
  connection are reached in `src/system/real.rs`, which the test program does not compile; the tests get
  `src/system/double.rs`. `src/system_tests.rs` refuses a way to the system anywhere else, and a test that starts a
  program, opens the real channel or makes a temporary folder outside `src/scratch.rs` (whose folders go with the
  test, also when it fails). A new way to the system goes into both files.
- **Command line:** `src/automation/launch.rs` (the window) and `src/automation/cli.rs` (`mcp`, `run`, `commands`).
  Arguments are `OsString`: a file name need not be text. What begins with `-` is an option until `--`; one the app
  does not have is exit code 2 and no window (a single `-` first looks for a file of that name in the current folder),
  as is a second path. An unknown option is told by `control_auth::option_name`, and a stray argument, a port, a token
  or `--params` without repeating it: it may be the control token.
- **What an update would cut** goes into `LocalApp::work_in_progress`, with a test in `src/ui_shell_tests.rs`: the
  updater closes the app without asking, so its card is drawn by `update_step` with `show_if`. Today: unsaved
  changes, text still in a card or a note, a question on the screen, a file dialog, an answer of the AI, a reply of
  the control channel (10 seconds at most).
- **Text still in a field** is asked of the editor: `is_unsaved()` (not `doc.dirty`) before closing or replacing the
  map, `settle_drafts()` before writing or exporting it and before an undo or a redo, `map_with_drafts()` for a copy
  that leaves the fields alone (it keeps the map's `updatedAt`, so the same text gives the same map). An agent's
  `file.save`, `edit.undo` and `edit.redo` settle them as well; its `file.export.*` only reads the map, and leaves out
  what is still in a field.
- **The end of a Windows session** (`before_the_session_ends`): the recovery copy is written on `Query` and again on
  `Ending`, with the text still in a field, and stays for the next start; never the `.tmind`. No dialog, no wait on a
  thread, no panic, and nothing on the screen changes, since the session may not end (`Cancelled`). Windows gives
  about 5 seconds for everything together, and the waits for a file that another program holds add up to 2 seconds at
  most: in each phase, half a second to replace the copy and, only when that fails, half a second to delete the
  temporary file. The disk's own time (`sync_all` of the copy and of the settings) comes on top, and nothing limits it.
  A choice of the settings that is still pending gets one try in the whole session end, with no wait and no message.
- **Keyboard:** what is in front has it. `LocalApp::covered` (a modal, by egui's `top_modal_layer()`, a question, the
  Settings or the About) stops the file keys, the palette's `Ctrl+K` and the dropped files; `Editor::in_front` tells the
  editor the same, and no key is the map's then. A card's field and the card menu lose their Enter and Esc only to a
  modal, a question or the palette: beside the Settings and the About, which are not modal, they keep them. A field
  whose keyboard a modal takes is neither confirmed nor given up, and gets it back when the modal goes; the repeats of
  an Enter or an Esc that is held down are not the field's. A new shortcut
  goes after the check of `covered` and into `src/ui_shell_tests.rs`.
- **`prefs.json`** is written by `prefs::Store`: only what changed in this window, over what the file has now, under
  `prefs.lock`. What this version does not know in the file (a field, a theme, a language) stays there until that
  choice is changed, and a file that is not JSON is copied to `prefs.unreadable.json` first. A failed save is told once, stays pending and is tried by the next
  one and at the end of the session.
- **A new file is on the disk before it takes the place of the old one** (`localmindmap_io::sync`, then the rename):
  the `.tmind`, the exports, `prefs.json` and the recovery copy. A power cut leaves the old file or the new one, never
  an empty one. A file system that has no sync does not stop a save or the settings.
- **A file another program holds for a moment** (an antivirus, an indexer) is waited for by `localmindmap_io::held`
  (half a second at most, Windows only): the rename of a save (and the deletion of its temporary file when that fails), the reading of `prefs.json`, and the recovery folder's
  reads, renames and deletions.

## Structure
- `apps/localmindmap` — the app: `main.rs` (args, icon, window), `app.rs` (menus, toolbar, About with
  update), `app/conflict.rs` (every save to the map's own file: compared with what the window last read or
  wrote there, and the modal "Save a copy… / Overwrite / Cancel" when another program changed it), `canvas.rs` (drawing and interaction of the map, minimap, width handle, "+" on the 4 sides of the
  root), `edit.rs` (selection, inline text, card menu, note, "Move to…" with parent/side, Help,
  keyboard and undo), `ai.rs` (the 5 actions, the chat and the status/error strip, drawn before the canvas;
  the chat and the connections form are the suite's `craft-ai-ui`, and the map goes as the panel's
  context; the chat never edits the map, and `ChatNote` is the app's own line under the last turn (the
  panel's note, never sent back to the model), "Nothing was changed" after an answer and the count after
  an insert, so the model's prose never confirms an edit; a chat with no connection offers the form), `close.rs` (save-before-close: the close state machine and the
  Save/Don't save/Cancel modal), `recovery/` (crash recovery: `store.rs` is the folder of copies, one
  session per running window told apart by an exclusive lock on `<id>.lock`, atomic writes (once its session is gone, a whole
  `<id>.<n>.tmp` a crash left takes the copy's place when it is newer, and only a cut or older one is deleted; the lock
  is made as `<id>.lock.new` and renamed once locked), unreadable copies renamed to `*.recovery.unreadable`; `mod.rs` the cadence and `default_root`, the one place that reads
  `LOCALMINDMAP_RECOVERY_DIR`; `prompt.rs` the Recover/Discard modal), `crash.rs` (the panic hook that appends to
  `logs/crash.log`; `tests/crash_log.rs` runs the debug binary with `LOCALMINDMAP_TEST_PANIC`, a switch release
  builds do not have, and checks the record), `logging.rs` (the `log::` records:
  standard error and `logs/localmindmap.log`, shared by every window, moved aside past 1 MiB like `crash.log`
  (appended to anyway when it cannot be moved, started over past 2 MiB); the home folder is written as `~` in
  both, and the settings and data folders outside it by their variable; the agent commands log to
  standard error only; `RUST_LOG` overrides the levels), `export.rs`
  (Markdown/HTML/SVG), `png.rs` (the PNG through epaint's tessellation), `theme.rs` (the 7 themes, with the
  craft light one), `doc.rs` (the open map and the file), `prefs.rs` (language, theme and the update check at start), `legacy.rs` (the
  "Local Mind" names: prefs/data/cache/portable folders and keyring keys that the migration
  brings over once, without overwriting or deleting; and the new env vars with fallback to the old ones), `i18n.rs`,
  `pickers.rs`, `fonts.rs`, `suite_entry.rs`, `build.rs`
- `crates/localmindmap-ai` — localized prompts (an action's prompt is in the language of the request's
  own text, `lang.rs`; when it cannot tell, the interface's prompts ask the model to follow the text), the tolerant JSON extractor, the 5 actions + the chat, the
  `outline` (the map as chat context, with a budget) and the `Backend` (the seam for the network; the
  unit tests use a mock, the e2e in `tests/sse_e2e.rs` starts an SSE server on `127.0.0.1` and
  `tests/real_e2e.rs` (ignored) talks to a real provider through `ai-test.env`)
- `crates/localmindmap-model` — nodes, the `parentId` tree, the edits and the history (L1,
  `Class::Standalone`: does not depend on any workspace crate)
- `crates/localmindmap-layout` — where each card goes (the balanced four-way layout, constants pinned
  by tests; L2)
- `crates/localmindmap-io` — reading/writing `.tmind`, atomic writes (L2)
- `libs/` — vendored forks: `craft-libs` (with `crates/update` mirrored from `local-libs`),
  `egui` 079906a, `winit` 3fd7ae6, `winprint.rs`, `rustls-rustcrypto`
- `assets/` — `app-icon/` (two masters: normal and small), `craft-fonts/` vendored,
  `ATTRIBUTION.md`
- `i18n/locales/` — TSV catalogues `context⇥EN source⇥translation`, embedded by `build.rs`
- `packaging/` — Windows (WiX/MSI), Linux (AppImage/deb/rpm/tar), Arch (PKGBUILD)
- `xtask/` — `ci`, `fmt`, `assets`, `layers`, `version`, `ico`
- `scripts/check-mirror.sh` — checks the crates and assets (`craft-fonts`) mirrored from `local-libs` against the source (CI and `xtask ci`)

## Build
```
cargo build --locked          # debug
cargo test --locked           # the vendored sources are always used (.cargo/config.toml), same as CI
cargo xtask ci                # the local gate: the same as CI (fmt, clippy, build, assets, layers,
                              # tests, cargo-deny, local-libs mirrors)
packaging/windows/package.ps1 # MSI + portable (Windows)
packaging/linux/package.sh    # AppImage/deb/rpm/tar (Linux)
```

## Assets
- No proprietary product assets. Only own work, public domain/CC0, CC-BY with
  attribution, OFL or permissive (MIT/Apache).
- Every asset has a line in `assets/ATTRIBUTION.md` in the same commit (`cargo xtask assets` checks it;
  `libs/` is a vendored tree and carries the attribution of its origin).
- Fonts beyond what egui embeds live in craft-fonts (`assets/craft-fonts`).

## Agent-native (MCP)
Every app command is reachable by an agent. The server is `localmindmap mcp` (stdio), on top of the
suite's `craft-mcp` (`libs/craft-libs/crates/mcp`, source `local-libs` — mirror, do not edit), with
three tools: `command_list` (the catalogue: id, label, menu, `appOnly` and the parameter schema),
`command_run` (one id with `params`) and `command_batch` (steps in order, with `"$N.path"` pulling the
result of an earlier step). Without an MCP client: `localmindmap commands [--search TEXT]` prints the
catalogue and `localmindmap run --script job.json` runs the same steps. The catalogue is
`src/automation/catalogue.rs`: the palette commands (`src/app/commands.rs`) plus `doc.inspect`, the
read side of the same map (the nodes and the ids that the edit commands take). No new actions.

The map is the document: the headless mode opens, edits, saves and exports **through the app's own editor**
(`src/automation/session.rs` runs on `Editor`, with undo history and atomic writes of the
`.tmind`), and the window uses the same functions in `src/live.rs`. What needs the window (viewport,
dialogs, AI panel, updater, quit) says `appOnly` and the headless mode refuses it, pointing to live mode.

Live mode: `localmindmap --control PORT` (1 to 65535) opens the JSON channel on `127.0.0.1` and
`localmindmap mcp --connect PORT` connects MCP to it (bare port = loopback; a host that is not loopback is
refused before connecting). The channel is authenticated with the suite's `craft_mcp::control_auth`
(`src/automation/control.rs`; the rules are the README of `libs/craft-libs/crates/mcp`):

- **Handshake.** The first line of every connection must be `{"id":…,"method":"auth","params":{"token":"…"}}`.
  A wrong or missing token, or no line within 10 s, is answered `authentication required` and closed before any
  line it sent runs. Two refusals say `busy` instead: a connection still waiting when the gate needs its place
  (16 waiting at once; the oldest gives way), and a ninth authenticated connection (8 are served at once).
- **The token.** `--control-token TOKEN` (at least 16 bytes of UTF-8), else `LOCALMINDMAP_CONTROL_TOKEN`, else a
  random one written to `control-PORT.token` for the port the listener really has, in
  `%USERPROFILE%\.localmindmap` on Windows (the profile's ACL: the user, the administrators and `SYSTEM` can read
  it) or `$XDG_RUNTIME_DIR/localmindmap` / `~/.cache/localmindmap` elsewhere (0600 in a 0700 folder). The channel
  name is `localmindmap` (`control::CHANNEL`). When no token can be set up (an invalid variable, no user folder, a
  folder that is a link) the app does not start, as with a taken port; the reason goes to stderr.
- **The variable never reaches a child.** `main` takes `LOCALMINDMAP_CONTROL_TOKEN` out of its own environment right
  after the OpenGL probe, in every mode (`var_os` and `remove_var`, before any thread exists; the crate denies
  `unsafe` and allows it on that block alone), and hands the value over: to the window's channel
  (`ServerToken::establish_with_variable`) and to `mcp` (`reach_app_with_variable`). The app starts no process
  of its own (`std::process::Command` is not used outside tests); the system's opener behind a link
  (`ctx.open_url`), the updater's helper and the file picker never inherit the variable. An invalid value is an
  error only where the suite's lib says so: with `--control` and no `--control-token`, and in `mcp` when it looks
  for an app and no token flag was given (`--headless`, the root flags and the token flags never read it). On Linux the
  process's initial environment stays readable in `/proc/PID/environ` by the same user.
- **The file's life.** The `Control` (in `LocalApp::control`) owns the `ServerToken` and the gate's `AcceptLoop`;
  the main thread drops it when the window closes, which removes the file and then closes the port (in that order,
  so another start on the port cannot lose the file it has just written). When no window opens, `Launch` drops what
  would have made the app, and the file goes too. Nothing removes it when the process is killed, the session ends under it, or a panic does not unwind to the app's state: the
  file then stays until the next run on the same port replaces it (or, with a chosen token, removes it). The
  window's argument mistakes (exit code 2) are checked before the channel opens, and nothing calls
  `std::process::exit` after it; an exit path added there must drop the `Control` first.
- **Idle connections.** An authenticated connection that sends nothing for 600 s is closed by the app without a
  word; `Remote` (the `mcp` bridge) notices and reconnects, with the token, at its next call.
- **The client.** `mcp --connect PORT` sends `--control-token TOKEN`, else the token in `--control-token-file FILE`,
  else `LOCALMINDMAP_CONTROL_TOKEN`, else the file the app generated for that port, so an agent of the same user
  needs no flag when the app's token was generated (a token chosen with the flag or the variable writes no file:
  the client then needs it too). The token flags need `--connect`. `mcp` without `--connect` drives the app at
  127.0.0.1:7979 only when this app's generated file for that port is there, sending only that file's token.
  Otherwise it runs headless, with the reason on stderr (`localmindmap: headless (…)`): no such file, nothing
  listening there, or something there that is not this app's channel. It is an error instead when the variable
  is not a token, the file cannot be read, or the app is busy (or takes the token and closes without a word).
  Every `mcp` error goes to stderr: stdout is the client's JSON-RPC channel. "start the app with
  `--control PORT`" is said only when nothing listens at a port given with `--connect`.
- **Gate events** (`on_event`) run on the gate's threads, the accepting one included: the callback only
  `try_send`s the two worth saying (a failing listener, no thread for a connection) to a bounded channel, and a
  `control-log` thread writes them, so a full stderr pipe never blocks the accept loop (nor the window's close,
  which waits for it). After the channel opens, every message uses `let _ = writeln!(stderr)`, never
  `eprintln!`, which panics on a failed write. No profile sets `panic = "abort"`, but a panic that does not
  unwind to the app's state would leave the token file.
- **Tests** never touch the real profile, variable or port 7979: `craft_mcp::control_auth::testing::TestTokenDir`
  (dev-dependency feature `testing`) for the server's token, the client's lookup, `mcp`'s decision
  (`TestTokenDir::reach_app`, with a free port as the default one) and the isolated child in
  `tests/agent_native.rs`, whose `binary()` is always isolated; the gate's limits are short in tests. The window's
  own binary is started with `--control` only on the two paths that end before the window (an invalid variable;
  a port the test holds, where the app stops before any token is set up and prints nothing of the variable),
  each under a deadline that kills it if it goes on. Those runs pass through the folder migration, the log file
  and the crash hook first, which is why `binary()` has every settings, data, AI and recovery folder inside the
  test's folder. A test never starts it with a file or an option it does not have: the parser is tested as a
  function. A channel that opens leads to the window, so the binary's open channel is left to the pass in a window.

`--automation-read-root DIR`/`--automation-write-root DIR`
(repeatable, `--flag=DIR`) confine the files the commands open, save and export; a kind
without a root grants none of that access and, with no flag at all, there is no confinement. With an app
running, the flags go to the app (`localmindmap --control PORT --automation-read-root DIR …`). All three paths
have tests in `tests/agent_native.rs`. On Windows the release binary is a GUI-subsystem binary: `commands`/`run`
must have their output redirected or come from an MCP client, which already pipes them; the same goes for the
control channel's messages on stderr (a token that cannot be set up is not shown in a window).

## Upstream and the `C:\Dev\storytold` folder

Mentions of `storytold/*` in code, comments, docs and attributions are historical reference and
a license obligation. **Nothing** is read from `C:\Dev\storytold` in build, test or release.
