//! The three agent-native paths of the real binary: the MCP server on stdio, the headless script
//! (`run --script`, with `"$N"` references) and `mcp --connect PORT` bridged to a running app
//! through its authenticated control channel.
//!
//! Nothing here reads the user's profile, `LOCALMINDMAP_CONTROL_TOKEN` or port 7979: every child
//! runs with its user folders inside a `TestTokenDir`, which is removed when the test ends, also
//! when an assertion fails.

use std::io::{BufRead, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use craft_mcp::control_auth::testing::TestTokenDir;
use craft_mcp::control_auth::{AcceptLoop, AuthLimits, ChannelName, Gate, GateEvent, HandshakeOutcome, Token};
use serde_json::{Value, json};

/// The app's own binary, run as a user whose folders are all inside `tmp` (the token's, the
/// settings', the AI's, the recovery's and the updater's), with updates off and without
/// `LOCALMINDMAP_CONTROL_TOKEN`: no test runs it with the user's real profile or variable. The window's
/// own path (`--control`), which goes through the folder migration, the log file and the crash hook
/// before it opens the channel, stays inside `tmp` too.
fn binary(tmp: &TestTokenDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_localmindmap"));
    tmp.isolate(&mut cmd, &channel());
    let user = tmp.path().join("user");
    for (variable, folder) in [
        ("APPDATA", "config"),
        ("LOCALAPPDATA", "local"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("LOCAL_AI_TEST_DIR", "ai"),
        ("LOCALMINDMAP_RECOVERY_DIR", "recovery"),
        // The updater refuses to update and keeps its folders here. (On Windows they come from the
        // system, not from the environment.)
        ("CRAFT_UPDATE_TEST_DIR", "updater"),
    ] {
        let folder = user.join(folder);
        std::fs::create_dir_all(&folder).expect("the folders of the test's user");
        cmd.env(variable, folder);
    }
    cmd.env_remove("LOCALMINDMAP_TEST_PANIC").env_remove("RUST_LOG");
    cmd
}

fn channel() -> ChannelName {
    ChannelName::new("localmindmap").expect("the channel name")
}

/// The agent commands keep standard output for their protocol: the logger writes to standard error
/// only, whatever `RUST_LOG` asks for.
#[test]
fn the_logger_leaves_standard_output_to_the_commands() {
    let tmp = TestTokenDir::new("logger").expect("temp folder");
    let output = binary(&tmp).args(["commands", "--search", "file.new"]).env("RUST_LOG", "trace").output().expect("the app starts");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let catalogue: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("stdout is the catalogue only ({e}): {stdout}"));
    assert!(catalogue.to_string().contains("file.new"), "{stdout}");
}

/// The MCP server on stdio: one JSON-RPC line in, one reply line out.
#[test]
fn the_stdio_server_lists_the_tools_and_builds_a_map() {
    let tmp = TestTokenDir::new("stdio").expect("temp folder");
    let mut child = binary(&tmp).args(["mcp", "--headless"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("the app starts");
    let mut stdin = child.stdin.take().expect("stdin");
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).expect("write");
    writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).expect("write");
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{{}}}}"#).expect("write");
    let made = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
        "name": "command_run",
        "arguments": {"id": "file.new", "params": {"title": "Plano", "root": "Central"}},
    }});
    writeln!(stdin, "{made}").expect("write");
    stdin.flush().expect("flush");
    drop(stdin);
    let output = child.wait_with_output().expect("the server exits at end of input");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let lines: Vec<Value> = String::from_utf8_lossy(&output.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    assert_eq!(lines.len(), 3, "a notification gets no reply: {}", String::from_utf8_lossy(&output.stdout));
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "localmindmap");
    assert_eq!(lines[1]["result"]["tools"][0]["name"], "command_list");
    let text = lines[2]["result"]["content"][0]["text"].as_str().unwrap_or_default();
    let state: Value = serde_json::from_str(text).expect("the tool answers JSON");
    assert_eq!(state["state"]["title"], "Plano");
    assert_eq!(state["state"]["count"], 1);
}

/// `run --script`: a JSON array of steps, one result per line, `"$N"` taken from a step.
#[test]
fn a_script_builds_a_map_and_saves_it() {
    let tmp = TestTokenDir::new("script").expect("temp folder");
    let dir = tmp.path();
    let map = dir.join("mapa.tmind");
    let script = dir.join("job.json");
    let steps = json!([
        {"command": "file.new", "params": {"title": "Mapa", "root": "Raiz"}},
        {"id": "edit.child", "params": {"parent": "$0.state.root", "text": "Ramo"}},
        {"id": "edit.note", "params": {"id": "$1.id", "note": "uma nota"}},
        {"id": "file.save_as", "params": {"path": map.to_string_lossy()}},
        {"id": "doc.inspect", "params": {}},
    ]);
    std::fs::write(&script, steps.to_string()).expect("the script");
    let output = binary(&tmp).args(["run", "--script", script.to_string_lossy().as_ref()]).output().expect("the app runs");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let lines: Vec<Value> = String::from_utf8_lossy(&output.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    assert_eq!(lines.len(), 5, "one line per step: {}", String::from_utf8_lossy(&output.stdout));
    assert_eq!(lines[2]["result"]["note"], "uma nota");
    assert_eq!(lines[3]["result"]["state"]["dirty"], false);
    assert_eq!(lines[4]["result"]["count"], 2);
    assert!(map.is_file());
    // A step that fails stops the script, named by its index.
    std::fs::write(&script, json!([{"id": "edit.delete", "params": {"id": "nope"}}]).to_string()).expect("the script");
    let failed = binary(&tmp).args(["run", "--script", script.to_string_lossy().as_ref()]).output().expect("the app runs");
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stdout).contains("localmindmap: step 0 (edit.delete)"), "{}", String::from_utf8_lossy(&failed.stdout));
}

/// What the stand-in app saw: how each handshake ended, and the methods asked after one passed.
#[derive(Debug, Default)]
struct Seen {
    handshakes: Vec<HandshakeOutcome>,
    methods: Vec<String>,
}

/// A stand-in app behind the suite's gate, as the window uses it: it answers every authenticated
/// request with the same body, stamped with its own method.
struct StandIn {
    port: u16,
    seen: Arc<Mutex<Seen>>,
    _accepting: AcceptLoop,
}

impl StandIn {
    /// Serve `listener` with `token`, short limits (a test never waits 10 s for a handshake).
    fn start(listener: TcpListener, token: Token) -> Self {
        let port = listener.local_addr().expect("local addr").port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let limits = AuthLimits { timeout: Duration::from_secs(2), refused_grace: Duration::from_millis(50), ..AuthLimits::default() };
        let events = Arc::clone(&seen);
        let gate = Gate::with_limits(token, limits).on_event(move |event| {
            if let GateEvent::Handshake(outcome) = event {
                events.lock().unwrap_or_else(PoisonError::into_inner).handshakes.push(outcome);
            }
        });
        let methods = Arc::clone(&seen);
        let accepting = gate
            .spawn(listener, move |mut reader, mut writer| {
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let Ok(request) = serde_json::from_str::<Value>(line.trim()) else { return };
                    methods.lock().unwrap_or_else(PoisonError::into_inner).methods.push(request["method"].as_str().unwrap_or_default().to_string());
                    let reply = json!({"id": request["id"], "ok": true, "result": {"reached": request["method"]}});
                    if writeln!(writer, "{reply}").and_then(|()| writer.flush()).is_err() {
                        return;
                    }
                }
            })
            .expect("the accept loop");
        Self { port, seen, _accepting: accepting }
    }

    /// The handshakes and methods seen, once `want` holds or after 2 s.
    fn seen(&self, want: impl Fn(&Seen) -> bool) -> (Vec<HandshakeOutcome>, Vec<String>) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            {
                let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
                if want(&seen) || Instant::now() >= deadline {
                    return (seen.handshakes.clone(), seen.methods.clone());
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn loopback() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").expect("a free port")
}

/// Run `mcp` with `args` as a user whose folders are inside `tmp`, send one `command_run` of
/// `edit.undo`, and return its stdout and stderr.
fn bridge(tmp: &TestTokenDir, args: &[&str]) -> (String, String) {
    bridge_as(binary(tmp), args)
}

/// [`bridge`] with the program of `cmd`, whose environment the test chose.
fn bridge_as(mut cmd: Command, args: &[&str]) -> (String, String) {
    cmd.arg("mcp").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("the app starts");
    let mut stdin = child.stdin.take().expect("stdin");
    // The bridge may refuse before it reads anything: a closed pipe is then not this test's error.
    let _ = writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"command_run","arguments":{{"id":"edit.undo"}}}}}}"#);
    let _ = stdin.flush();
    drop(stdin);
    let output = child.wait_with_output().expect("the bridge ends");
    (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
}

/// `mcp --connect PORT`: the MCP server bridged to the app behind its authenticated loopback
/// channel. With no token given, the bridge reads the file the app generated for that port in the
/// user's folder (here the child's own), so the usual case needs nothing by hand.
#[test]
fn connect_bridges_the_mcp_server_to_a_running_app() {
    let tmp = TestTokenDir::new("connect").expect("temp folder");
    let listener = loopback();
    let token = Token::generate().expect("a token");
    tmp.child_tokens(&channel()).write_for(&listener, &token).expect("the app's token file");
    let app = StandIn::start(listener, token);
    let (stdout, stderr) = bridge(&tmp, &["--connect", &app.port.to_string()]);
    let reply: Value = serde_json::from_str(stdout.lines().next().unwrap_or_default()).expect("a reply");
    assert_eq!(reply["result"]["isError"], false, "{reply} {stderr}");
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("command.execute"), "the call reached the app: {text}");
    let (handshakes, methods) = app.seen(|s| !s.methods.is_empty());
    assert_eq!(handshakes, [HandshakeOutcome::Authenticated]);
    assert_eq!(methods, ["command.execute"]);
}

/// `--control-token` and `--control-token-file` name the token by hand (an app started with
/// `--control-token`, or whose file is elsewhere).
#[test]
fn connect_takes_the_token_from_the_flag_or_a_named_file() {
    let tmp = TestTokenDir::new("flag").expect("temp folder");
    let chosen = "a-token-the-user-chose-0123456789";
    let app = StandIn::start(loopback(), Token::parse(chosen).expect("a token"));
    let (stdout, stderr) = bridge(&tmp, &["--connect", &app.port.to_string(), "--control-token", chosen]);
    assert!(stdout.contains(r#""isError":false"#), "{stdout} {stderr}");
    assert_eq!(app.seen(|s| !s.methods.is_empty()).1, ["command.execute"]);

    let listener = loopback();
    let token = Token::generate().expect("a token");
    let file = tmp.tokens().write_for(&listener, &token).expect("a token file elsewhere");
    let app = StandIn::start(listener, token);
    let (stdout, stderr) = bridge(&tmp, &["--connect", &app.port.to_string(), "--control-token-file", file.to_string_lossy().as_ref()]);
    assert!(stdout.contains(r#""isError":false"#), "{stdout} {stderr}");
    assert_eq!(app.seen(|s| !s.methods.is_empty()).1, ["command.execute"]);
}

/// The value of `LOCALMINDMAP_CONTROL_TOKEN` is the token `mcp --connect` sends when no flag gives one:
/// `main` takes the variable out of the environment and hands its value over. No token file exists
/// here, so nothing else could have opened the channel.
#[test]
fn connect_takes_the_token_from_the_variable() {
    let tmp = TestTokenDir::new("variable").expect("temp folder");
    let chosen = "a-token-the-user-chose-0123456789";
    let app = StandIn::start(loopback(), Token::parse(chosen).expect("a token"));
    let mut cmd = binary(&tmp);
    cmd.env("LOCALMINDMAP_CONTROL_TOKEN", chosen);
    let (stdout, stderr) = bridge_as(cmd, &["--connect", &app.port.to_string()]);
    assert!(stdout.contains(r#""isError":false"#), "{stdout} {stderr}");
    assert!(!stdout.contains(chosen) && !stderr.contains(chosen), "the token is never printed");
    let (handshakes, methods) = app.seen(|s| !s.methods.is_empty());
    assert_eq!(handshakes, [HandshakeOutcome::Authenticated]);
    assert_eq!(methods, ["command.execute"]);
}

/// `--help` and `--version` print and end: exit 0, no window.
#[test]
fn the_help_and_the_version_print_and_end() {
    let tmp = TestTokenDir::new("help").expect("temp folder");
    for (flag, said) in [("--help", "USAGE:"), ("--version", concat!("localmindmap ", env!("CARGO_PKG_VERSION")))] {
        let output = exits_before_the_window(binary(&tmp).arg(flag), Duration::from_secs(20));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{flag}");
        assert!(stdout.contains(said), "{flag}: {stdout}");
    }
}

/// An option a command does not know is refused by its name alone, with exit code 2: what comes after its `=` may be a
/// token, given to a command that takes none or behind a mistyped flag.
#[test]
fn an_unknown_option_is_named_without_its_value() {
    let tmp = TestTokenDir::new("unknown-option").expect("temp folder");
    let value = "a-token-the-test-chose-0123456789";
    for (command, option) in [("run", "--control-token"), ("commands", "--control-token"), ("mcp", "--control-tokn")] {
        let output = exits_before_the_window(binary(&tmp).args([command, &format!("{option}={value}")]), Duration::from_secs(20));
        let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.status.code(), Some(2), "{command}: {stdout} {stderr}");
        assert!(stdout.contains(option) || stderr.contains(option), "{command}: {stdout} {stderr}");
        assert!(!stdout.contains(value) && !stderr.contains(value), "{command}: {stdout} {stderr}");
    }
}

/// A wrong token is refused by the app and nothing the bridge would send runs; the bridge says
/// so and never repeats the token.
#[test]
fn connect_with_a_wrong_token_runs_nothing() {
    let tmp = TestTokenDir::new("wrong").expect("temp folder");
    let app = StandIn::start(loopback(), Token::generate().expect("a token"));
    let wrong = "not-the-token-of-this-app-0123456789";
    let (stdout, stderr) = bridge(&tmp, &["--connect", &app.port.to_string(), "--control-token", wrong]);
    assert!(stderr.contains("refused the control token") && stdout.is_empty(), "errors go to stderr, never the JSON-RPC stdout: {stdout} {stderr}");
    assert!(!stdout.contains(wrong) && !stderr.contains(wrong), "the token is never printed: {stdout} {stderr}");
    let (handshakes, methods) = app.seen(|s| !s.handshakes.is_empty());
    assert_eq!(handshakes, [HandshakeOutcome::Refused]);
    assert_eq!(methods, Vec::<String>::new());
}

/// With no token anywhere (no flag, no variable, no file for the port) the bridge never connects:
/// it names where it looked.
#[test]
fn connect_without_a_token_never_connects() {
    let tmp = TestTokenDir::new("none").expect("temp folder");
    let app = StandIn::start(loopback(), Token::generate().expect("a token"));
    let (stdout, stderr) = bridge(&tmp, &["--connect", &app.port.to_string()]);
    assert!(stderr.contains("LOCALMINDMAP_CONTROL_TOKEN") && stderr.contains(&format!("control-{}.token", app.port)), "{stdout} {stderr}");
    assert!(stdout.is_empty(), "nothing but JSON-RPC on stdout: {stdout}");
    // Had it dialed, the gate would have ended a handshake (at least `Closed`) by now.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(app.seen(|_| true), (vec![], vec![]));
}

/// The token flags are checked: an invalid token is refused without being repeated, and the flags
/// belong to `--connect` (a headless server has no channel; without `--connect` a chosen token
/// would go to the default port, which is every app's).
#[test]
fn the_token_flags_are_checked() {
    let tmp = TestTokenDir::new("flags").expect("temp folder");
    let short = "short-token";
    let (stdout, stderr) = bridge(&tmp, &["--connect", "1", "--control-token", short]);
    assert!(stderr.contains("--control-token") && stderr.contains("at least 16 bytes") && !stderr.contains(short), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    let chosen = "a-token-the-user-chose-0123456789";
    let (stdout, stderr) = bridge(&tmp, &["--headless", "--control-token", chosen]);
    assert!(stderr.contains("--connect") && !stderr.contains(chosen) && stdout.is_empty(), "{stdout} {stderr}");
    let (stdout, stderr) = bridge(&tmp, &["--control-token", chosen]);
    assert!(stderr.contains("need --connect PORT") && !stderr.contains(chosen) && stdout.is_empty(), "{stdout} {stderr}");
}

/// A host that isn't loopback never gets a connection; the error goes to stderr, and stdout (the
/// MCP client's JSON-RPC channel) stays empty.
#[test]
fn connect_refuses_a_host_that_is_not_loopback() {
    let tmp = TestTokenDir::new("not-loopback").expect("temp folder");
    let output = binary(&tmp).args(["mcp", "--connect", "192.168.1.5:7979"]).stdin(Stdio::null()).output().expect("the app runs");
    assert!(!output.status.success());
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(stderr.contains("the control channel is loopback only") && stdout.is_empty(), "{stdout} {stderr}");
}

/// Run the window's binary on a path that must end before any window opens, and kill it if it
/// is still running after `within` (a regression that reached the window fails here, and the
/// window does not stay open).
fn exits_before_the_window(cmd: &mut Command, within: Duration) -> std::process::Output {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("the app starts");
    let deadline = Instant::now() + within;
    loop {
        if child.try_wait().expect("the app's status").is_some() {
            return child.wait_with_output().expect("the app's output");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the app was still running after {within:?}: it went on towards the window");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A free port now (the listener is let go).
fn free_port() -> u16 {
    loopback().local_addr().expect("local addr").port()
}

/// An invalid `LOCALMINDMAP_CONTROL_TOKEN` with `--control` stops the app before the window: exit 1,
/// the variable named, its value never repeated.
#[test]
fn an_invalid_token_variable_stops_the_control_channel_before_the_window() {
    let tmp = TestTokenDir::new("bad-variable").expect("temp folder");
    let bad = "short-value";
    // Another program may take a port between the moment it is known free and the app's start; the app
    // then stops at the port, and the test tries another one.
    let output = (0..5)
        .map(|_| {
            let port = free_port().to_string();
            exits_before_the_window(binary(&tmp).env("LOCALMINDMAP_CONTROL_TOKEN", bad).args(["--control", &port]), Duration::from_secs(20))
        })
        .find(|output| !String::from_utf8_lossy(&output.stderr).contains("cannot listen on"))
        .expect("a port that stays free");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("LOCALMINDMAP_CONTROL_TOKEN") && !stderr.contains(bad), "{stderr}");
    assert!(stderr.contains("control token") && stderr.contains("stays closed"), "{stderr}");
}

/// On a port the test holds, the app stops at the port (`cannot listen`) before any token is set
/// up, so an invalid variable is neither named nor printed. That the flag wins over the variable
/// is the lib's own test (`the_flag_wins_over_the_variable`); this one does not show it.
#[test]
fn a_taken_port_stops_the_app_before_the_token_and_the_variable_is_not_printed() {
    let tmp = TestTokenDir::new("flag-wins").expect("temp folder");
    let held = loopback();
    let port = held.local_addr().expect("local addr").port().to_string();
    let output = exits_before_the_window(
        binary(&tmp).env("LOCALMINDMAP_CONTROL_TOKEN", "short-value").args([
            "--control",
            &port,
            "--control-token",
            "a-token-the-test-chose-0123456789",
        ]),
        Duration::from_secs(20),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("cannot listen on 127.0.0.1") && !stderr.contains("LOCALMINDMAP_CONTROL_TOKEN"), "{stderr}");
    assert!(!stderr.contains("a-token-the-test-chose") && !stderr.contains("short-value"), "{stderr}");
    drop(held);
}
