<p align="center">
  <img src="assets/app-icon/hicolor/128x128/apps/com.localmind.app.png" width="96" height="96" alt="Local Mindmap icon">
</p>

<h1 align="center">Local Mindmap</h1>

<p align="center">
  Mind maps with a balanced layout on all four sides of the central idea, for Windows and Linux. Your map is one file that you keep; no account, no cloud.<br>
  <a href="https://github.com/Styx-Studios/Local-Mindmap/releases/latest">Download</a> ·
  <a href="#network-and-privacy">Network and privacy</a> ·
  <a href="#where-it-comes-from">Where it comes from</a> ·
  <a href="#how-it-is-made">How it is made</a>
</p>

<!-- screenshot: a real map open, root in the centre with branches on all four sides, minimap in the corner; dark and light -->

Local Mindmap was called Local Mind until version 1.3.0; the map files did not change with the name.

## How it works

A map is one `.tmind` file, wherever you put it. It is plain JSON: the map's `id`, `title`, `createdAt` and
`updatedAt` (milliseconds) and a flat list of `nodes`. Every node names its `parentId`, and the root is the
first node without one. A file without `id`, `title`, `createdAt` or `updatedAt` opens too, and a save does not
add the ones it lacked, except `updatedAt`, which every edit stamps. A file that repeats a key of the map
(two `nodes`, two `title`s) is refused, with the line and column of the problem. A node may also carry `collapsed`, `color` (`#rrggbb`), `note`, `width`, `fontSize`
and, on the root's direct children, a `side` (`left`, `right`, `up` or `down`).

A save writes a sibling file and renames it over the target, so an interrupted save leaves the previous file
intact, and fields this build does not know are written back untouched. The dialogs also accept `.json`.

Before a save writes over the map's own file, it checks that the file still holds what the app last read or
wrote there (by content, not by date). If another program changed it meanwhile (a sync client, another editor,
another window), nothing is written and the app asks: "Save a copy…" (Save As; the other version stays as it
is and the window goes on with the copy), "Overwrite", or "Cancel". The same check runs before the save that a
close, a New map or an Open asks for, and an agent's `file.save` to the map's own file (however the path is
written: letter case on Windows, a relative path) is refused unless it says `overwrite`; an agent's export to the
map's own file is refused. A map recovered from a
copy that did not keep what its file held asks the same question, saying that the app cannot tell whether the
file changed. A file that was deleted or moved away is written again, and the app says so. Text typed in a card
or a note and not confirmed yet is part of what a save writes (an agent's `file.save` too, but not its
`file.export.*`, which writes the map without that text), and counts as an unsaved change when the map is
closed or replaced. A map picked in the Open dialog after the map was
edited asks about those edits first, as a dropped file does. The app does not watch the file while
the map is open: a change made by another program shows up only when you save, and there is no reload.

## What it does

- Edit in place: double-click a card or press `F2` to type in it, `Tab` for a child, `Enter` for a sibling,
  `Delete` for the card and its branch (the root cannot be deleted), `Space` to collapse or expand. Arrows
  move the selection; `Alt` plus an arrow reorders, indents or outdents the selected card. `Ctrl+Z` and
  `Ctrl+Y` undo and redo. Help → Keyboard and mouse lists the main shortcuts.
- The card menu (right click) has edit text, new child and sibling, collapse, note, "Move to…", the side
  of a root child, the text size, the colour, the AI actions, colour branches and delete. Dragging the handle
  of the selected card changes its width.
- "Move to…" (card menu or Edit menu) picks a new parent from a list and, when that parent is the root, the
  direction in the same step. The `+` buttons around the root create a branch already on that side.
- A note per card, shown as a dot on the card and written by the Markdown and HTML exports.
- A balanced layout: the root in the centre, its branches fanning left, right, up and down; a child without
  an explicit side goes to the lighter of left and right.
- A minimap in the bottom-right corner; click or drag it to move the view. Drag the canvas to pan, scroll or
  pinch to zoom at the pointer, and View → Fit to window frames the whole map.
- Export to Markdown (a nested outline), HTML (one self-contained page), SVG and PNG (the drawing, rendered
  off-screen at 2×).
- AI with your own provider: generate a map from a topic or from a text, with a depth and a breadth; expand a
  card, expand it deep, explain it, or rewrite it with an instruction (four presets or your own); and a chat
  that reads the map as context and inserts an answer as a node or as a branch. The chat itself never
  edits the map: under each answer the app says "Nothing was changed", and the insert buttons say how many
  cards they added; an action that ends up changing nothing (its card was deleted meanwhile) says so too.
  `Ctrl+Enter` expands the selected card. Each action is one undo step. The content comes back in the language you wrote the topic
  (or the map) in; when the app cannot tell, the model is asked to follow the text, with the interface
  language as the tie-break.
- A command palette (`Ctrl+K`) with every menu command, the same commands on the command line
  (`localmindmap commands`, `localmindmap run --script job.json`), and an MCP server (`localmindmap mcp`) so
  an AI agent can drive the app, headless or through a live channel to the window (`--control PORT`). The live
  channel listens on loopback only and runs nothing for a connection that does not first send its token. When
  the app generated its token (no `--control-token`, no `LOCALMINDMAP_CONTROL_TOKEN`),
  `localmindmap mcp --connect PORT` reads it from the file the app wrote for that port, so the same user on the
  same machine passes nothing by hand. A connection left idle for 10 minutes is closed; the bridge reconnects at
  its next call ([AGENTS.md](AGENTS.md)).
- Three theme modes (Automatic, Light, Dark) and an interface in English, Portuguese (Brazil), Spanish and
  Japanese; the language follows the system unless you pick one.
- Opening a map by the file association, a path on the command line or a file dropped on the window; closing a
  window with unsaved changes asks to save first. `localmindmap --help` lists the options; one it does not have,
  or a second path, is an error, and no window opens. A file whose name begins with a `-`, or is that of a command
  (`mcp`, `run`, `commands`), needs `--` or `./` before it: `localmindmap -- run`.
- Crash recovery: while a map has unsaved changes, the app keeps a copy of it in its own folder
  (`%APPDATA%\Local Mindmap\recovery` on Windows, `~/.config/Local Mindmap/recovery` on Linux), never next to
  your file or over it. The first change is copied at once, later ones at most every 30 seconds. If the app
  closes unexpectedly, the next start offers the map back (Recover opens it unsaved, with its original file, so
  `Ctrl+S` saves where it was; Discard deletes the copy; `Esc` asks again at the next start). Saving, "Don't
  save" and a normal close remove the copy. The copies of another window that is still running are left alone.
  When Windows signs out, shuts down or restarts, the copy is brought up to date at once, with what is still being
  typed in a card or a note, and the next start offers it; your file is not written.
  A copy that cannot be read is reported and kept beside the others as `*.recovery.unreadable` (with a number
  after it when an earlier one holds that name), never deleted or replaced.
- A crash leaves a record (time, version, the error and a backtrace) in `crash.log`, in the `logs` folder next to
  `recovery`. `localmindmap.log`, in the same folder, keeps the warnings and errors (a recovery copy that could
  not be written, preferences that could not be read) and the app's and the updater's informational lines, and
  `graphics.log` how the last start found something to draw the window with. No
  text of your maps goes into any of them. In folder paths your home folder is written as `~`, and the
  settings and data folders, when they live elsewhere, by their variable (`%APPDATA%`, `%LOCALAPPDATA%`); a
  path outside those, such as a map on another drive, may appear in full. Only the usual spelling of these
  folders is shortened: Windows' abbreviated form of a long name (such as `RUNNER~1`) appears as it is. They stay on your computer; attach them to an issue if you report a problem.

### Keyboard only and screen readers

`Tab` and `Shift+Tab` walk every control of each screen and dialog, and `Space` or `Enter` activates the focused
one; a test walks them on every change, so a control that Tab cannot reach fails the build. The one place where
`Tab` means something else is the map itself: while the canvas holds the keyboard it creates a child card, and the
arrow keys move the selection. Controls announce a name and a role to screen readers through AccessKit (UI
Automation on Windows, AT-SPI on Linux); the cards are painted on the canvas and are not announced one by one. We
have not yet run the app end to end with NVDA, Narrator or Orca: if something reads wrong or cannot be reached,
please open an issue.

What is weak or missing is in the [roadmap](ROADMAP.md).

## Network and privacy

- Your maps never leave the computer.
- On start the app asks GitHub whether a newer version exists, and installs it only if you accept (Help →
  Check for Updates asks again); Settings → "Check for updates at startup" turns the start-up check off. An
  update does not close the app over your work: with unsaved changes, a question or a file dialog
  open, or an answer of the AI or to an agent on its way, it asks you to finish first. What you typed in an AI window
  and did not send or save does not hold it, and goes with the window, as when you close the app: a question in the
  chat, the topic of Generate map, the instruction of Rewrite, the Connections form.
- AI does nothing until you add a connection: a provider preset (Google Gemini, OpenAI, Groq, OpenRouter,
  OpenCode Zen or Go) with your key, which the operating system's keychain holds, or any OpenAI-compatible
  base URL, which is how a local server such as Ollama or llama.cpp fits in (a base URL on this computer needs
  no key). Only what you send goes to that provider. No model ships with the app.
- No account, analytics or crash reporting: the logs and the recovery copies stay on your computer.

## Download

Windows: `.msi` installer or portable `.zip`. It needs Windows 10 version 1709 or later, 64-bit. Without a
graphics card that DirectX 12 or OpenGL can use, the window is drawn by the CPU; when nothing can draw it, a
message says what was tried and where the details are (`graphics.log`, in `%APPDATA%\Local Mindmap\logs`).
Linux (x86_64): `.AppImage`, `.deb`, `.rpm`, Arch `.pkg.tar.zst` or `.tar.gz`. All in
[Releases](https://github.com/Styx-Studios/Local-Mindmap/releases/latest). macOS is not published.

Each release has a `SHA256SUMS.txt` with the SHA-256 of every file. To check a download, compare
its hash with the file's line there (`sha256sum <file>` on Linux, `Get-FileHash <file>` in
PowerShell). The in-app updater makes the same check and refuses a file that doesn't match.

## Where it comes from

Local Mindmap is our own app, written in Rust. The balanced four-way layout, the `.tmind` format and the
text of the exports are fixed by its tests, so a map saved by one version opens the same in the next. There is
no AI engine inside the app: AI goes through a provider you connect, because this suite is Rust only.

There is no upstream project to fork: the app itself is ours. What comes from elsewhere is the shared
foundation, vendored in `libs/`: the suite's forks of storytold's egui (commit `079906a`) and winit
(`3fd7ae6`), the suite's craft-libs with its updater, and
[craft-fonts](https://github.com/storytold/craft-fonts), whose CJK faces release builds embed. Other vendored
pieces are credited in [NOTICE](NOTICE) and [assets/ATTRIBUTION.md](assets/ATTRIBUTION.md). Nothing from
`storytold/` is read at build, test or release.

## How the app is built

| Part | What it holds |
|---|---|
| `crates/model` | nodes, the tree their `parentId` links form, the edits and the undo history |
| `crates/layout` | where every card sits: the balanced four-way layout |
| `crates/io` | reading and writing `.tmind`, atomic saves, unknown fields kept |
| `crates/ai` | the prompts, the tolerant JSON extractor and the AI actions |
| `apps/localmindmap` | the egui app: canvas, editing, menus, exports, the command line and the MCP server |

Nothing below the app crate knows about egui; `cargo xtask layers` enforces the direction. The app and its
four crates contain no `unsafe` code (the workspace denies it) but one line: at start the app takes the control
channel's token variable out of its own environment, while it has a single thread; the layers below, such as the window system
and the GPU, do, as in any desktop app. TLS for the update check and the AI calls is rustls with RustCrypto;
`cargo-deny` bans `ring` and `aws-lc` and OpenSSL is not in the lock file. No dependency comes from a git URL.

## Build from source

Rust 1.95 or newer.

```sh
git clone https://github.com/Styx-Studios/Local-Mindmap
cd Local-Mindmap
cargo run --release -p localmindmap
cargo xtask ci           # all local checks
```

## How it is made

Local Mindmap follows the same rules as every Local app: local files and no account, Rust only (including
the UI and the cryptography), one self-contained repository per app, governed dependencies and releases
built from a tag. Most of the code is written by AI coding agents from
written plans, reviewed by the maintainer and held to the same checks and CI. The reasons for each decision:
[How we make the Local apps](https://github.com/Styx-Studios/.github/blob/main/profile/README.md#how-we-make-the-local-apps).

## License

MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). Release
builds embed the craft-fonts faces (SIL Open Font License 1.1), and the Windows installer ships their licence
texts.
Other Local apps: [the full list](https://github.com/Styx-Studios).
