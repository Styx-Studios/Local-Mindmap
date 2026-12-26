//! Local Mindmap - mind maps (Rust + egui, no account, no telemetry, no third-party servers).
//!
//! Usage: `localmindmap [--version] [--help] [--] [<map>]`. A map path opens at start, which is what the
//! file association and "Open with" pass.
//!
//! On Windows, release builds are GUI-subsystem programs: launching the app opens no console
//! window. Their `--help` / `--version` output then has no console to go to; use a debug build or
//! a terminal that captures the child's output.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
// `unsafe` is denied for the whole crate (the workspace's `unsafe_code = "deny"`); the one
// exception is the `remove_var` at the top of `main`, allowed there alone. Not `forbid`: that would
// not let even that one through.
#![deny(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod ai;
mod app;
mod automation;
mod canvas;
mod close;
mod crash;
mod doc;
mod edit;
mod export;
mod fonts;
mod i18n;
mod legacy;
mod live;
mod logging;
mod pickers;
mod png;
mod prefs;
mod recovery;
#[cfg(test)]
mod scratch;
mod suite_entry;
mod system;
mod theme;

#[cfg(test)]
mod ui_conflict_tests;
#[cfg(test)]
mod ui_guards;
#[cfg(test)]
mod ui_pointer_tests;
#[cfg(test)]
mod ui_recovery_tests;
#[cfg(test)]
mod ui_replace_tests;
#[cfg(test)]
mod ui_shell_tests;
#[cfg(test)]
mod ui_tests;

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use app::LocalApp;
use automation::cli::asks;
use automation::control::Control;
use craft_platform::graphics::{FailureText, Launch, OpenGlProbe};
use prefs::{Prefs, Store};
use suite_entry::APP;

/// Reverse-DNS app id: the Wayland app id, the `.desktop` file and the hicolor icon name. It must
/// match `packaging/linux/com.localmind.app.desktop` and the MSI's icon/registry names.
const APP_ID: &str = "com.localmind.app";

/// The window, taskbar and Dock icon, committed by `packaging/icons.sh`. The 256 px hicolor entry
/// is the runtime icon; the ICO built from the same SVG is the executable's (see `build.rs`).
fn app_icon() -> egui::IconData {
    let png: &[u8] = include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/com.localmind.app.png");
    eframe::icon_data::from_png_bytes(png).unwrap_or_default()
}

const HELP: &str = "\
localmindmap - mind maps of the Local suite

USAGE: localmindmap [OPTIONS] [--] [FILE]

OPTIONS:
  -h, --help       print this help and exit
      --version    print the version and exit

FILE is a .tmind map to open; the same format the original LocalMind (Electron) wrote, so the maps
you already have open as they are. After -- everything is a file, also a name that begins with a -
or is that of a command. An option it does not know, or a second FILE, is an error (exit code 2),
and no window opens.

The interface language follows the system's; the About window (Help menu) lets you pick another
one and checks for updates. Updates install from the GitHub releases of Styx-Studios/Local-Mindmap.

SCRIPTS AND AI AGENTS:
  localmindmap commands [--search TEXT]     every command as JSON (the palette's ids)
  localmindmap mcp [--connect PORT] [--headless]   the MCP server on stdio; --connect drives a running
                                         app (`localmindmap --control PORT [--control-token TOKEN]`),
                                         whose channel answers only connections that send its token
                                         (`localmindmap mcp --help` says where it comes from)
  localmindmap run --script job.json        headless steps, one JSON result per line
";

/// Debug builds only: with `LOCALMINDMAP_TEST_PANIC` set the app panics right after the panic hook and
/// the log file are in place, before any window, so `tests/crash_log.rs` checks both on the real
/// binary. A release build has no such switch.
#[cfg(debug_assertions)]
#[allow(clippy::panic, reason = "a debug-only switch for the end-to-end test of the panic hook")]
fn panic_if_asked() {
    if std::env::var_os("LOCALMINDMAP_TEST_PANIC").is_some() {
        log::warn!("LOCALMINDMAP_TEST_PANIC is set: panicking on purpose");
        panic!("panic requested by LOCALMINDMAP_TEST_PANIC (the hook leaves out `map text` quoted like this)");
    }
}

fn main() -> ExitCode {
    // First of all. Windows: `Launch` may start a copy of this program just to see whether the OpenGL
    // driver loads; in that copy this ends the process. Whatever came before would run in the copy too.
    let opengl = craft_platform::graphics::answer_opengl_probe();

    // The control token's variable leaves the environment before anything else, in every mode, so no
    // process the app starts (the system's opener behind a link, the updater's helper, the file
    // picker) inherits it; its value goes on by hand: to the window's channel and to `mcp --connect`.
    let token_variable = match automation::control::channel_name() {
        Ok(name) => {
            let value = std::env::var_os(name.env_var());
            // SAFETY: this is the only thread of the process, so no other reads or writes the
            // environment. No static of this program starts one, and the only thing before this, the
            // probe, starts one only in the copy, where it ends the process and never returns.
            #[allow(unsafe_code, reason = "the one environment write of the app, before any thread exists")]
            unsafe {
                std::env::remove_var(name.env_var());
            }
            value
        }
        // A constant name: never refused (the channel would then refuse to open, saying why).
        Err(_) => None,
    };
    // As the system gave them: a file name need not be valid text.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // The logger first, so nothing logged at start is lost (see the log file below).
    let logger = logging::install();
    if automation::cli::is_command(&args) {
        // The agent commands speak their protocol on standard output: their records go to standard
        // error only, and they keep no log file.
        if let Some(logger) = logger {
            logger.stderr_only();
        }
    }
    // `mcp`, `run` and `commands` leave before the window.
    if let Some(code) = automation::cli::run(&args, token_variable.clone()) {
        return ExitCode::from(code);
    }
    // Printing and leaving reads nothing and writes nothing: `packaging/linux/package.sh` runs
    // `--version` at the end of every release build, and migrating there would move the folders of
    // whoever is packaging. This has to come before `system::migrate_old_names()`.
    // (Not `print!`, which panics when the write fails.)
    if asks(&args, &["-h", "--help"]) {
        let _ = write!(std::io::stdout(), "{HELP}");
        return ExitCode::SUCCESS;
    }
    if asks(&args, &["--version"]) {
        let _ = writeln!(std::io::stdout(), "{} {}", APP.id, env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    // The product was renamed (Local Mind -> Local Mindmap): move the old-named folders over once
    // and copy the keychain keys, before anything reads or writes them.
    //
    // The place is the point. After the headless dispatch and the print-and-exit flags: `mcp`,
    // `run`, `commands`, `--version` and `--help` touch none of these folders, and the tests and
    // packaging scripts run them, so neither a test run nor a release build moves a real user's
    // folders. Before the update helper: its failure path creates `<data>/logs`, and a folder that
    // already exists at the new name leaves the old updater folder with nowhere to move — it would
    // never be migrated. Before the logs, the settings and the record of the graphics, for the same
    // reason. It runs once per process: a window that starts twice ([`Launch`]) comes long after.
    //
    // The migration's own warnings are kept by the logger and reach the log file once it is attached
    // below.
    system::migrate_old_names();

    // From here on a panic leaves a record in `<config>/Local Mindmap/logs/crash.log`, and `log::`
    // records go to `localmindmap.log` beside it (after the migration, so that folder is never created
    // under the new name before the old one moves). The unsaved map itself is kept by the recovery
    // copy (`recovery.rs`).
    let logs = crash::log_dir();
    if let Some(logger) = logger
        && let Err(e) = logger.attach_dir(logs.as_deref())
    {
        log::warn!("no log file this run: {e}");
    }
    crash::install(logs);
    #[cfg(debug_assertions)]
    panic_if_asked();

    // Windows: the update helper is a copy of this program started with `--finish-update`. Nothing
    // else runs in that mode, and nothing at all happens off Windows.
    if let Some(result) = craft_update::self_update::finish(&APP, &args) {
        return ExitCode::from(u8::from(result.is_err()));
    }

    let asked = automation::launch::parse(&args).and_then(|launch| automation::launch::roots(&launch.roots).map(|roots| (launch, roots)));
    let (launch, roots) = match asked {
        Ok(asked) => asked,
        Err(e) => return refuse(&e, 2),
    };
    // The control channel (agents, scripts). It listens on loopback before the window, so a taken
    // port or a token that cannot be set up fails here and not in the middle of use; after the
    // arguments, whose mistakes must leave before a token file exists. The token: `--control-token`,
    // else the variable taken above, else a generated one written for the port. The `Control` goes
    // with `creator` to the app's state; its drop on the way out, whether a window opened or not,
    // stops the channel and removes the token file (no `std::process::exit` follows).
    let control = match launch.control.map(|port| Control::start(port, launch.token, token_variable)) {
        None => None,
        Some(Ok(control)) => {
            // Not `eprintln!` once the channel is open: it panics when the write fails, and a panic
            // that does not unwind would leave the token file behind.
            let mut err = std::io::stderr();
            let _ = writeln!(err, "{}: control channel on 127.0.0.1:{}", APP.id, control.port());
            // Where the token is, never the token itself.
            let _ = match control.token_file() {
                Some(file) => writeln!(err, "{}: control token in {}", APP.id, file.display()),
                None => writeln!(err, "{}: control token chosen with --control-token or LOCALMINDMAP_CONTROL_TOKEN", APP.id),
            };
            Some(control)
        }
        Some(Err(e)) => return refuse(&e, 1),
    };
    // Read once: for the language of whatever is said before there is a window, and for the window.
    let store = Store::open(prefs::file());

    // Who draws the window frame: this is the suite's one decision (the desktop on Windows, macOS
    // and X11; on Wayland, the compositor when it offers server-side decorations, the app on GNOME's
    // Mutter). `LOCALMINDMAP_TITLEBAR=app|system` overrides it.
    // The old `LOCALMIND_TITLEBAR` still works when the new variable isn't set.
    let prefix = if std::env::var_os("LOCALMINDMAP_TITLEBAR").is_none() && legacy::env_var_os("TITLEBAR").is_some() {
        craft_window::Prefix::new("LOCALMIND")
    } else {
        craft_window::Prefix::new("LOCALMINDMAP")
    };
    let choice = craft_window::Choice::probe(prefix);
    let viewport = craft_window::decorate(
        egui::ViewportBuilder::default().with_title(APP.name).with_min_inner_size([900.0, 600.0]).with_icon(app_icon()).with_app_id(APP_ID),
        choice.frame(),
    );
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    opening(opengl, store.saved(), graphics_record(), control.is_some())
        .run_to_exit_code(options, creator(choice.into_frame(), store, launch.file, recovery::default_root(), control, roots))
}

/// Says why no window opens, for the exit code `code`. (Not `eprintln!`: it panics when the write fails.)
fn refuse(why: &str, code: u8) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "{}: {why}", APP.id);
    ExitCode::from(code)
}

/// The record of the start's graphics, beside the logs. None without a folder for it (a relative one would leave the
/// file wherever the app was started from), and while the old-named folder still waits to be moved: a file under the
/// new name would keep it from ever moving, and the old folder is not touched for this.
fn graphics_record() -> Option<PathBuf> {
    let settings = prefs::path()?.parent()?.to_path_buf();
    (settings.is_absolute() && !legacy::waits_to_move(&settings)).then(|| settings.join("logs").join("graphics.log"))
}

/// How the window opens. On Windows: never Vulkan, OpenGL only where DirectX 12 has no usable GPU and its driver
/// loads in a copy of the app, and a second start when the first finds no graphics. When nothing opens, a message
/// says so, in the language of the settings: this sets it, for the interface as well. With a control channel a
/// program opened the app, and the message goes to stderr.
fn opening(opengl: OpenGlProbe, prefs: &Prefs, record: Option<PathBuf>, automated: bool) -> Launch {
    i18n::set_language(&prefs.language);
    Launch::new(APP.name)
        .probe_opengl(opengl)
        .automated(automated)
        .record_in(record)
        .failure_text(FailureText::default().translated(|source| i18n::tr(source).to_owned()))
}

/// Makes the app, once there is a window for it. It runs once at most, whatever the number of starts, so the map is
/// opened and the recovery session begun once; when no window opens it is dropped, and the control channel with it.
fn creator(
    frame: craft_window::Frame,
    store: Store,
    initial: Option<PathBuf>,
    recovery: Option<PathBuf>,
    control: Option<Control>,
    roots: Option<craft_mcp::automation::Roots>,
) -> eframe::AppCreator<'static> {
    Box::new(move |cc| {
        let mut app = LocalApp::new(cc, frame, store, initial, recovery);
        app.attach_control(control, roots);
        Ok(Box::new(app))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_id_is_reverse_dns_and_matches_the_desktop_file_name() {
        assert_eq!(APP_ID, "com.localmind.app");
        // The suite catalog keeps the packaging id the product shipped with (Local Mind's), as it
        // does for the other renamed apps, so an installed copy is still the same app to the system.
        assert_eq!(APP_ID, APP.bundle_id());
    }

    /// The copy of the app that tries the OpenGL driver runs `main` down to that line, so nothing may come before it.
    #[test]
    fn main_answers_the_opengl_probe_first() {
        assert_eq!(craft_platform::graphics::main_answers_first(include_str!("main.rs")), Ok(()));
    }

    /// `unsafe` is allowed in one place of the app: where the token's variable leaves the environment.
    #[test]
    fn unsafe_code_is_allowed_only_where_the_token_leaves_the_environment() {
        let mut allowed = vec![];
        let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the sources") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let text = std::fs::read_to_string(&path).expect("a source file");
                    // In two pieces, for this line not to be one of them.
                    for (at, _) in text.match_indices(concat!("allow(", "unsafe_code")) {
                        let after: String = text[at..].lines().skip(1).take(3).map(str::trim).collect();
                        allowed.push((path.file_name().and_then(|name| name.to_str()).map(str::to_owned), after));
                    }
                }
            }
        }
        assert_eq!(allowed, [(Some("main.rs".into()), "unsafe {std::env::remove_var(name.env_var());}".into())]);
        assert!(include_str!("main.rs").contains("#![deny(unsafe_code)]"));
    }

    /// Every line of the message of a window that never opens is in every catalogue.
    #[test]
    fn the_message_of_a_window_that_never_opens_is_translated() {
        for lang in &i18n::LANGUAGES {
            let code = lang.code;
            i18n::set_language(code);
            let _ = FailureText::default().translated(|source| {
                assert!(code == "en" || i18n::tr(source) != source, "{code}: no translation of {source:?}");
                String::new()
            });
        }
        i18n::set_language("en");
    }

    /// The language of the settings holds before there is a window, for that message and for the first frame.
    #[test]
    fn the_window_opens_in_the_language_of_the_settings() {
        let probe = craft_platform::graphics::answer_opengl_probe;
        let record = scratch::folder("opening").join("graphics.log");
        let system = i18n::resolve(i18n::AUTO);
        for (code, title) in [("pt-br", "O {app} não abriu"), ("es", "{app} no se abrió"), ("en", "{app} could not start")] {
            let prefs = Prefs { language: code.into(), ..Prefs::default() };
            let launch = format!("{:?}", opening(probe(), &prefs, Some(record.clone()), true));
            for part in [title, "graphics.log", "OpenGlProbe", "automated: true", APP.name] {
                assert!(launch.contains(part), "{code}: no {part:?} in {launch}");
            }
            if i18n::resolve(code) == system {
                let auto = format!("{:?}", opening(probe(), &Prefs::default(), None, false));
                assert!(auto.contains(title) && auto.contains("automated: false") && !auto.contains("graphics.log"), "{auto}");
            }
        }
        i18n::set_language("en");
    }

    /// The record of the graphics makes its folder: never while the old-named one still has to become it.
    #[test]
    fn the_graphics_are_not_recorded_while_the_old_folder_waits() {
        let config = system::config_dir().expect("the folder of the test");
        let record = config.join(APP.name).join("logs").join("graphics.log");
        assert_eq!(graphics_record(), Some(record.clone()), "a first start");
        std::fs::create_dir_all(config.join("Local Mind")).expect("the old folder");
        assert_eq!(graphics_record(), None);
        std::fs::create_dir_all(config.join(APP.name)).expect("the new folder");
        assert_eq!(graphics_record(), Some(record));
    }

    /// When no window opens, `Launch` drops what would have made the app, and the control channel closes with it: the
    /// token file goes.
    #[test]
    fn a_window_that_never_opens_takes_the_token_file_along() {
        let tmp = craft_mcp::control_auth::testing::TestTokenDir::new("no-window").expect("temp folder");
        let limits = craft_mcp::control_auth::AuthLimits::default();
        let control = Control::start_with(0, limits, |listener| tmp.establish(listener, None)).expect("a free port");
        let file = control.token_file().expect("a generated token").to_path_buf();
        let store = Store::open(Some(scratch::folder("no-window").join("prefs.json")));
        let creator = creator(craft_window::Frame::Desktop, store, None, None, Some(control), None);
        assert!(file.is_file());
        drop(creator);
        assert!(!file.exists());
    }

    #[test]
    fn help_documents_the_flags_the_parser_accepts() {
        for flag in ["-h", "--help", "--version", "FILE"] {
            assert!(HELP.contains(flag), "{flag} is parsed but not documented");
        }
    }

    /// The packaging id is spent in more than one place: the `.desktop` file has to exist, start the
    /// binary this crate builds and name the icon after `APP_ID`.
    #[test]
    fn the_desktop_file_starts_this_binary() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/linux/com.localmind.app.desktop");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(text.contains(&format!("Exec={} %F", APP.id)), "the entry does not start `{}`", APP.id);
        assert!(text.contains(&format!("Icon={APP_ID}")), "the icon is not `{APP_ID}`");
    }
}
