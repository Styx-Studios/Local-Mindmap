//! The panic hook: a crash leaves a record on disk.
//!
//! [`install`] chains a hook in front of the one already set (Rust's default, which prints to
//! standard error): it appends the time, the version, the panic message and place, and a backtrace to
//! `crash.log` in the app's `logs` folder (`<config>/Local Mindmap/logs/`). A release build on Windows
//! has no console, so without the file a crash would leave nothing to report. The user's work is not
//! the hook's business: the recovery copy ([`crate::recovery`]) already holds it.
//!
//! The hook must never panic itself (a panic inside a panic hook aborts): every write is allowed to
//! fail, and its error is dropped, because there is nowhere left to report it. Text the panic message
//! quotes between backticks (a slice of a string, which can be the user's map) is left out, and the
//! user's home folder is written as `~` ([`crate::logging::abbreviate_home`]).

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::suite_entry::APP;

/// The record's file name inside the logs folder.
pub const FILE: &str = "crash.log";

/// `<config>/<App Name>/logs`, where the crash records go.
pub fn log_dir() -> Option<PathBuf> {
    crate::prefs::config_dir().map(|dir| dir.join(APP.name).join("logs"))
}

/// Installs the hook, writing into `dir` (nothing is written without one), then running the
/// previous hook.
pub fn install(dir: Option<PathBuf>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = &dir {
            let location = info.location().map(ToString::to_string);
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            let text = report(crate::recovery::now_secs(), location.as_deref(), info.payload_as_str(), &trace);
            // The record is meant for a bug report: the user's account name stays out of it.
            let text = crate::logging::abbreviate_home(&text);
            // Nowhere left to report a failure to: the previous hook still prints the panic.
            let _ = record(dir, &text);
        }
        previous(info);
    }));
}

/// One crash record.
pub fn report(now_secs: u64, location: Option<&str>, message: Option<&str>, backtrace: &str) -> String {
    let message = message.map_or_else(|| "(no message)".to_string(), redact_quoted);
    format!(
        "=== {} UTC — {} {}\npanic at {}: {message}\n{}\n\n",
        utc(now_secs),
        APP.name,
        env!("CARGO_PKG_VERSION"),
        location.unwrap_or("an unknown place"),
        backtrace.trim_end()
    )
}

/// Appends `text` to `<dir>/crash.log`, moving a log past [`crate::logging::MAX_BYTES`] to `crash.1.log` first (or appending
/// anyway when it cannot be moved, and starting it over past twice the limit, which loses the older
/// records rather than filling the disk: [`crate::logging::open_log`]). Returns the file.
pub fn record(dir: &Path, text: &str) -> io::Result<PathBuf> {
    let (path, mut file) = crate::logging::open_log(dir, FILE, "crash.1.log")?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(path)
}

/// The message with what it quotes between backticks replaced by `…`.
fn redact_quoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    for (i, part) in message.split('`').enumerate() {
        if i > 0 {
            out.push('`');
        }
        out.push_str(if i % 2 == 1 { "…" } else { part });
    }
    out
}

/// `YYYY-MM-DD HH:MM:SS` in UTC (the time zone needs the system's database, which the hook avoids).
/// The log file's lines use it too ([`crate::logging`]).
pub fn utc(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or_default();
    let rest = secs % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("localmindmap-crash-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_time_is_a_utc_date() {
        assert_eq!(utc(0), "1970-01-01 00:00:00");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(utc(1_796_688_000 + 3661), "2026-12-08 01:01:01");
    }

    #[test]
    fn a_record_says_when_what_where_and_the_backtrace() {
        let text = report(0, Some("src/edit.rs:10:5"), Some("index out of bounds"), "   0: frame\n");
        assert!(text.contains("1970-01-01 00:00:00 UTC"), "{text}");
        assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
        assert!(text.contains(APP.name), "{text}");
        assert!(text.contains("panic at src/edit.rs:10:5: index out of bounds"), "{text}");
        assert!(text.contains("0: frame"), "{text}");
        let unknown = report(0, None, None, "");
        assert!(unknown.contains("panic at an unknown place: (no message)"), "{unknown}");
    }

    #[test]
    fn quoted_text_is_left_out() {
        assert_eq!(redact_quoted("byte index 3 is not a char boundary of `my secret map`"), "byte index 3 is not a char boundary of `…`");
        assert_eq!(redact_quoted("no quotes"), "no quotes");
    }

    #[test]
    fn records_are_appended_and_a_large_log_is_moved_aside() {
        let dir = scratch("append");
        let path = record(&dir, "first\n").expect("record");
        record(&dir, "second\n").expect("record");
        assert_eq!(fs::read_to_string(&path).expect("read"), "first\nsecond\n");

        fs::write(&path, vec![b'x'; usize::try_from(crate::logging::MAX_BYTES).unwrap_or(0) + 1]).expect("big");
        record(&dir, "third\n").expect("record");
        assert_eq!(fs::read_to_string(&path).expect("read"), "third\n");
        assert!(dir.join("crash.1.log").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_record_is_written_even_when_the_old_log_cannot_be_moved_aside() {
        let dir = scratch("rotate-blocked");
        // A folder that is not empty where `crash.1.log` goes: no rename replaces it.
        fs::create_dir_all(dir.join("crash.1.log").join("inside")).expect("dir");
        fs::write(dir.join(FILE), vec![b'x'; usize::try_from(crate::logging::MAX_BYTES).unwrap_or(0) + 1]).expect("big");
        let path = record(&dir, "after a failed rotation\n").expect("the crash is still recorded");
        assert!(fs::read_to_string(&path).expect("read").ends_with("after a failed rotation\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_log_lives_in_the_apps_folder() {
        if let Some(dir) = log_dir() {
            assert!(dir.ends_with("logs"));
            assert!(dir.to_string_lossy().contains(APP.name));
        }
    }
}
