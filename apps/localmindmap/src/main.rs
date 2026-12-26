//! Local Mindmap - mind maps (Rust + egui, no account, no telemetry, no third-party servers).
//!
//! Usage: `localmindmap [--version] [--help] [<map>]`. A map path opens at start, which is what the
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
mod ui_tests;

use std::io::Write;

use app::LocalApp;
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

USAGE: localmindmap [OPTIONS] [FILE]

OPTIONS:
  -h, --help       print this help and exit
      --version    print the version and exit

FILE is a .tmind map to open; the same format the original LocalMind (Electron) wrote, so the maps
you already have open as they are.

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

fn main() -> eframe::Result {
    // The control token's variable leaves the environment first thing, in every mode, so no
    // process the app starts (the system's opener behind a link, the updater's helper, the file
    // picker) inherits it; its value goes on by hand: to the window's channel and to `mcp --connect`.
    let token_variable = match automation::control::channel_name() {
        Ok(name) => {
            let value = std::env::var_os(name.env_var());
            // SAFETY: this is the first statement of `main`, nothing has started a thread yet and no
            // static of this program starts one, so no other thread reads or writes the environment.
            #[allow(unsafe_code, reason = "the one environment write of the app, before any thread exists")]
            unsafe {
                std::env::remove_var(name.env_var());
            }
            value
        }
        // A constant name: never refused (the channel would then refuse to open, saying why).
        Err(_) => None,
    };
    let mut initial: Option<std::path::PathBuf> = None;
    let mut unknown: Vec<String> = Vec::new();
    // Agent-native: `mcp`, `run` e `commands` saem antes da janela; o `--control PORT` e as
    // raízes de automação saem dos args antes do parser da janela (que lê o resto como sempre).
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The logger first, so nothing logged at start is lost (see the log file below).
    let logger = logging::install();
    if automation::cli::is_command(&args) {
        // The agent commands speak their protocol on standard output: their records go to standard
        // error only, and they keep no log file.
        if let Some(logger) = logger {
            logger.stderr_only();
        }
    }
    if let Some(code) = automation::cli::run(&args, token_variable.clone()) {
        std::process::exit(code);
    }
    // Printing and leaving reads nothing and writes nothing: `packaging/linux/package.sh` runs
    // `--version` at the end of every release build, and migrating there would move the folders of
    // whoever is packaging. This has to come before `system::migrate_old_names()`.
    for arg in &args {
        match arg.as_str() {
            "--version" => {
                println!("{} {}", APP.id, env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            _ => {}
        }
    }

    // The product was renamed (Local Mind -> Local Mindmap): move the old-named folders over once
    // and copy the keychain keys, before anything reads or writes them.
    //
    // The place is the point. After the headless dispatch and the print-and-exit flags: `mcp`,
    // `run`, `commands`, `--version` and `--help` touch none of these folders, and the tests and
    // packaging scripts run them, so neither a test run nor a release build moves a real user's
    // folders. Before the update helper: its failure path creates `<data>/logs`, and a folder that
    // already exists at the new name leaves the old updater folder with nowhere to move — it would
    // never be migrated.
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
    if let Some(result) = craft_update::self_update::finish(&APP, &std::env::args_os().skip(1).collect::<Vec<_>>()) {
        std::process::exit(i32::from(result.is_err()));
    }

    let launch = match automation::launch::parse(&args) {
        Ok(launch) => launch,
        Err(e) => {
            eprintln!("{}: {e}", APP.id);
            std::process::exit(2);
        }
    };
    let roots = match launch.roots.roots() {
        Ok(roots) => roots,
        Err(e) => {
            eprintln!("{}: {e}", APP.id);
            std::process::exit(2);
        }
    };
    for arg in &launch.args {
        match arg.as_str() {
            other if other.starts_with('-') => unknown.push(other.to_string()),
            // One map per window: a second path is a mistake, not something to guess about.
            other if initial.is_some() => unknown.push(other.to_string()),
            other => initial = Some(std::path::PathBuf::from(other)),
        }
    }
    if !unknown.is_empty() {
        for option in &unknown {
            eprintln!("{}: unexpected argument `{option}`", APP.id);
        }
        eprintln!("\n{HELP}");
        std::process::exit(2);
    }
    // The control channel (agents, scripts). It listens on loopback before the window, so a taken
    // port or a token that cannot be set up fails here and not in the middle of use; after the
    // arguments, whose mistakes leave by `std::process::exit` and so must come before a token file
    // exists. The token: `--control-token`, else the variable taken above, else a generated one
    // written for the port. The `Control` lives in the app's state; its drop on the way out stops
    // the channel and removes the token file (no `std::process::exit` follows).
    let control = match launch.control.map(|port| automation::control::Control::start(port, launch.token, token_variable)) {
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
        Some(Err(e)) => {
            eprintln!("{}: {e}", APP.id);
            std::process::exit(1);
        }
    };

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
    let frame = choice.into_frame();
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    // Before the window exists: on Windows, never Vulkan, and OpenGL only where DirectX 12 has no
    // usable GPU (see `craft_platform::graphics`).
    craft_platform::graphics::configure(&mut options);
    eframe::run_native(
        APP.name,
        options,
        Box::new(move |cc| {
            let mut app = LocalApp::new(cc, frame, initial);
            app.attach_control(control, roots);
            Ok(Box::new(app))
        }),
    )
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
