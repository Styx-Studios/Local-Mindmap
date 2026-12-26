//! The panic hook and the logger of the real binary, end to end and without a window.
//!
//! A debug build of the app panics on purpose when `LOCALMINDMAP_TEST_PANIC` is set, right after the
//! panic hook and the log file are in place and before any window (`panic_if_asked` in `main.rs`; a
//! release build has no such switch, so these tests only exist in debug builds).
//!
//! The run must not touch the user's folders. The settings folder follows `APPDATA` (Windows) and
//! `XDG_CONFIG_HOME` (Linux), the AI connections follow `LOCAL_AI_TEST_DIR`, and the updater's
//! folders, which on Windows come from the system and not from the environment, follow the program
//! when a `portable.txt` sits beside it: so the binary runs from a scratch folder of its own, which is
//! also its home (`HOME`, `USERPROFILE`).
#![cfg(debug_assertions)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A scratch folder, fresh per test, removed when the test ends (passing or not).
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        // The clock alone is not enough: two tests that run together may read the same instant.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("localmindmap-crashlog-{tag}-{}-{n}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        Self(dir)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the app from a portable copy in `home` with every per-user folder inside `home`, asking it
/// to panic.
fn run_panicking(home: &Path) -> Output {
    let built = PathBuf::from(env!("CARGO_BIN_EXE_localmindmap"));
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let exe = bin.join(built.file_name().expect("the binary's name"));
    // A hard link costs no disk; a copy when the scratch folder is on another volume.
    if std::fs::hard_link(&built, &exe).is_err() {
        std::fs::copy(&built, &exe).expect("copy the binary");
    }
    std::fs::write(bin.join("portable.txt"), b"").expect("portable");
    let config = home.join("config");
    let updater = home.join("updater");
    std::fs::create_dir_all(&updater).expect("updater");
    Command::new(&exe)
        .env("APPDATA", &config)
        .env("LOCALAPPDATA", home.join("local"))
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("HOME", home)
        // The home folder too (what `home_dir` reads on Windows), so the log abbreviates the same way
        // wherever the scratch folder is: on a CI runner `TEMP` holds the short `RUNNER~1` name of the
        // home, which is not the home's own spelling. Nothing that runs before the panic follows it to
        // a real folder: the updater's folders come from the system, and `portable.txt` keeps them
        // beside the program.
        .env("USERPROFILE", home)
        .env("LOCAL_AI_TEST_DIR", home.join("ai"))
        .env("LOCALMINDMAP_RECOVERY_DIR", home.join("recovery"))
        // No update, and the updater's folders here.
        .env("CRAFT_UPDATE_TEST_DIR", updater)
        .env("LOCALMINDMAP_TEST_PANIC", "1")
        .env_remove("RUST_LOG")
        .output()
        .expect("the app starts")
}

fn logs(home: &Path) -> PathBuf {
    home.join("config").join("Local Mindmap").join("logs")
}

#[test]
fn a_panic_leaves_a_crash_log_in_the_settings_folder() {
    let home = Home::new("crash");
    let home = &home.0;
    let output = run_panicking(home);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the app panicked: {stderr}");
    // The previous hook (Rust's own) still runs after the record is written.
    assert!(stderr.contains("panic requested by LOCALMINDMAP_TEST_PANIC"), "{stderr}");
    let log = std::fs::read_to_string(logs(home).join("crash.log")).unwrap_or_else(|e| panic!("no crash.log ({e}); stderr: {stderr}"));
    assert!(log.contains("=== "), "{log}");
    assert!(log.contains(env!("CARGO_PKG_VERSION")), "{log}");
    assert!(log.contains("panic at "), "{log}");
    assert!(log.contains("main.rs"), "the place of the panic: {log}");
    assert!(log.contains("panic requested by LOCALMINDMAP_TEST_PANIC"), "{log}");
    assert!(!log.contains("map text"), "text quoted between backticks is left out: {log}");
}

#[test]
fn warnings_reach_the_log_file_beside_the_crash_log() {
    let home = Home::new("log");
    let home = &home.0;
    let output = run_panicking(home);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let log = std::fs::read_to_string(logs(home).join("localmindmap.log")).unwrap_or_else(|e| panic!("no localmindmap.log ({e}); stderr: {stderr}"));
    // Logged by the AI crate during the folder migration, before the log file was opened.
    assert!(log.contains("WARN") && log.contains("LOCAL_AI_TEST_DIR is set"), "{log}");
    // The folder in that line is under the home folder, written as `~` (the account name stays out).
    assert!(log.contains("go to ~"), "{log}");
    // Logged by the app once the file was open.
    assert!(log.contains("LOCALMINDMAP_TEST_PANIC is set: panicking on purpose"), "{log}");
}
