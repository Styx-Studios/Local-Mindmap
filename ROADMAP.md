# Local Mindmap roadmap

What is missing or weak, and what is planned. The README says what the app does; the release notes say what
changed in each version.

## Known gaps and deliberate limits

- **Re-parenting by dragging is not there.** A Ctrl+drag shipped in 1.0.0 and was removed in 1.1.0: it passed
  the UI tests but was not reliable in real use. "Move to…" (new parent, plus the direction when the parent is
  the root) and the `+` buttons around the root cover the same flow.
- **Only two theme palettes.** The extra named palettes of the Electron app were dropped; a preference saved
  with one of them opens in the closer of Light and Dark. Colours saved on the cards are untouched.
- **AI is remote only.** No local model ships: the suite is Rust and llama.cpp is C/C++. A local
  OpenAI-compatible server (llama.cpp, Ollama) works through a Custom connection.
- **No native Anthropic preset.** The connection presets are Google Gemini, OpenAI, Groq, OpenRouter and
  OpenCode Zen and Go, plus Custom for any OpenAI-compatible URL.
- **No hand-off to a running window.** The app has no single-instance mechanism: opening a map from the file
  manager is a new launch, not a message to a window already open.
- **One recovered map per start.** When several windows crashed together, their recovery copies are offered one
  after the other until one is recovered; the others wait for the next start (one map per window).
- **A very large map** is refused as a single PNG export (the image is capped at 64 million pixels).
- **The control channel's token file can outlive the app.** The token the app generates for `--control` is
  written to a file it removes when it closes; when the app is killed or crashes, the file stays until the next
  run on the same port replaces it. A token that cannot be set up, an option the app does not have or a second
  path stops the start with a message on stderr, which the Windows build (a GUI program) does not show.
- **An update waits for work in progress.** Unsaved changes, a question or a file dialog that is open, an answer of
  the AI and a reply to an agent (10 seconds at most) keep it from closing the app. What is typed in
  an AI window and not sent or saved (a question in the chat, a topic in Generate map, an instruction in Rewrite, the
  Connections form) does not, and is lost with the window, as when it is closed.
- **`run`, `commands` and `mcp` take only arguments that are valid text.** The window opens a file whose name is not.
- **No reload of a file changed by another program.** A save notices the change and asks before writing over
  it, but the window neither shows the change when it happens nor reloads the file.

## Planned

- A reliable drag gesture for re-parenting, keeping "Move to…" as the default.
- Reusing the running window when a second map is opened.
