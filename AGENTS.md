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
  blocks them), `unsafe` forbidden. Every input (path, file, argument) is hostile until proven
  otherwise.
- **The map belongs to the user:** no field lost in the `.tmind` round-trip, no field added that the file
  did not have (`updatedAt` aside, which an edit stamps), no non-atomic write, and no save over a file another
  program changed without asking (`Document::save_checked`; the stamp of the file is kept by the recovery copy
  too), no export over the map's own file, and no edits dropped by an Open answer that did not ask. The
  `.tmind` bytes a save writes are fixed by `crates/model/tests/file_format.rs` (`tests/saved/`). Recovery copies live in the app's folder, never next to or over the user's file; tests point
  them at a temp dir (`attach_recovery_for_test` or `LOCALMINDMAP_RECOVERY_DIR`), never at the real folder. Proprietary format? Only `.tmind`, which is open and existed before this app.
- **Disk:** on the maintainer's workstation the `target/` policy of `dev-notes` (`MEMORY.md` §4) applies; elsewhere, `cargo clean` when done.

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
  craft light one), `doc.rs` (the open map and the file), `prefs.rs` (language and theme), `legacy.rs` (the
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

Live mode: `localmindmap --control PORT` opens the JSON channel on `127.0.0.1` and
`localmindmap mcp --connect PORT` connects MCP to it (bare port = loopback; a host that is not loopback is
refused before connecting). `--automation-read-root DIR`/`--automation-write-root DIR`
(repeatable, `--flag=DIR`) confine the files the commands open, save and export; a kind
without a root grants none of that access and, with no flag at all, there is no confinement. With an app
running, the flags go to the app. All three paths have tests in `tests/agent_native.rs`.

## Upstream and the `C:\Dev\storytold` folder

Mentions of `storytold/*` in code, comments, docs and attributions are historical reference and
a license obligation. **Nothing** is read from `C:\Dev\storytold` in build, test or release.
