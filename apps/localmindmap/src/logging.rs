//! The app's logger: `log::` records go to standard error and to a log file.
//!
//! Without a logger every `log::warn!` in the app (a recovery copy that could not be written or read,
//! preferences that could not be saved, a folder of the old name that could not be moved) vanished. A
//! launch from a desktop menu has no terminal, so the file is what a bug report can attach:
//! `<config>/Local Mindmap/logs/localmindmap.log`, next to `crash.log` ([`crate::crash`]).
//!
//! Every window is its own process and they all append to the same file, so each line carries the
//! process id. The size is kept the way `crash.log` keeps it ([`open_log`]): a log past [`MAX_BYTES`]
//! when a window starts is moved to `localmindmap.1.log` (replacing the older one), and one run writes
//! at most [`MAX_BYTES`] (a runaway warning cannot fill the disk). A log that cannot be moved aside (open
//! in another program) is appended to all the same.
//!
//! The file is meant to be attached to a bug report, so the user's home folder is written as `~`, and
//! the settings and data folders outside it by their variable ([`abbreviate_home`]); a path outside
//! all of them is written whole. No message of
//! the app quotes the text of a map. On Unix the folder and the file are readable by their owner only.
//!
//! Levels: `info` for the app's own crates, the updater and how the window's graphics started, `warn` for everything else (wgpu and naga
//! are chatty). `RUST_LOG` replaces that with env_logger-style directives (`debug`,
//! `warn,localmindmap=debug`); a directive ending in `*` matches every target that starts with it.
//!
//! Records logged before the folder is known (the folder migration runs first) are kept, up to
//! [`MAX_PENDING`], and written once the file is attached. Logging never panics and never stops the
//! app: a folder or a file that cannot be used leaves standard error as the only sink.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use log::LevelFilter;

/// The log's file name inside the logs folder.
pub const FILE: &str = "localmindmap.log";
/// What a log past [`MAX_BYTES`] is moved to when a window starts.
const PREVIOUS: &str = "localmindmap.1.log";
/// The size past which the log is moved aside, and the most one run writes.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// Records kept in memory until the log file is attached.
pub const MAX_PENDING: usize = 256;
/// The filter when `RUST_LOG` is unset or empty.
pub const DEFAULT_FILTER: &str = "warn,localmindmap*=info,craft_update=info,craft_platform=info";

/// Per-target levels parsed from env_logger-style directives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    default: LevelFilter,
    directives: Vec<(String, LevelFilter)>,
}

impl Filter {
    /// Parses `spec`; unknown levels and empty parts are skipped. Without a bare level, targets no
    /// directive names log errors only.
    pub fn parse(spec: &str) -> Filter {
        let mut f = Filter { default: LevelFilter::Error, directives: Vec::new() };
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.split_once('=') {
                Some((name, level)) => {
                    let name = name.trim();
                    if let (false, Ok(level)) = (name.is_empty(), level.trim().parse()) {
                        f.directives.push((name.to_owned(), level));
                    }
                }
                None => match part.parse() {
                    Ok(level) => f.default = level,
                    // A bare target name: everything from it (env_logger does the same).
                    Err(_) => f.directives.push((part.to_owned(), LevelFilter::Trace)),
                },
            }
        }
        f
    }

    /// The level that applies to `target` (the most specific matching directive wins).
    pub fn level_for(&self, target: &str) -> LevelFilter {
        self.directives.iter().filter(|(name, _)| matches(name, target)).max_by_key(|(name, _)| name.len()).map_or(self.default, |(_, level)| *level)
    }

    /// The most verbose level any target can reach (for `log::set_max_level`).
    pub fn max(&self) -> LevelFilter {
        self.directives.iter().map(|(_, level)| *level).fold(self.default, Ord::max)
    }
}

/// `name` matches `target` itself and its submodules (`a` matches `a` and `a::b`, not `ab`);
/// `name*` matches every target starting with `name`.
fn matches(name: &str, target: &str) -> bool {
    match name.strip_suffix('*') {
        Some(prefix) => target.starts_with(prefix),
        None => target.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with("::")),
    }
}

/// One line: `<UTC time> <LEVEL> [<process id>] <target>: <message>\n`.
pub fn format_line(now_secs: u64, level: log::Level, target: &str, message: &str) -> String {
    let message = message.strip_suffix('\n').unwrap_or(message);
    format!("{} {level:<5} [{}] {target}: {message}\n", crate::crash::utc(now_secs), std::process::id())
}

/// Opens `<dir>/<name>` for appending (the folder is created when missing, private on Unix), moving a
/// file past [`MAX_BYTES`] to `<dir>/<previous>` first. A file that cannot be moved aside is appended to
/// anyway, with a word on standard error: losing the record would be worse than a long file.
/// `crash.log` uses it too.
pub fn open_log(dir: &Path, name: &str, previous: &str) -> std::io::Result<(PathBuf, File)> {
    crate::recovery::private_dir(dir)?;
    let path = dir.join(name);
    if let Ok(meta) = std::fs::metadata(&path)
        && meta.len() > MAX_BYTES
        && let Err(e) = std::fs::rename(&path, dir.join(previous))
    {
        // Past twice the limit a file that never moves aside would grow without end: it starts over.
        // For `crash.log` that loses the older records, which is the lesser harm than a full disk.
        let over = meta.len() > 2 * MAX_BYTES;
        let what = if over { "starting it over" } else { "appending to it" };
        // Standard error only: the log is what is being opened (and the panic hook calls this too).
        let _ = writeln!(std::io::stderr(), "{}: {name} could not be moved aside ({e}); {what}", crate::suite_entry::APP.id);
        if over && let Err(e) = OpenOptions::new().write(true).truncate(true).open(&path) {
            let _ = writeln!(std::io::stderr(), "{}: {name} could not be started over ({e}); appending to it", crate::suite_entry::APP.id);
        }
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&path)?;
    Ok((path, file))
}

/// `text` with the user's folders abbreviated, for what goes into the log files: the home folder is
/// written as `~`, and the settings and data folders the app uses, when they live outside it (a
/// redirected profile, a network share), by the name of their variable (`%APPDATA%`, `%LOCALAPPDATA%`;
/// `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME`, `$XDG_CACHE_HOME` elsewhere). Other paths outside them are
/// written whole. The folders of this run come from the system; nothing to do without them.
pub fn abbreviate_home(text: &str) -> String {
    static FOLDERS: OnceLock<Vec<(String, &'static str)>> = OnceLock::new();
    let folders = FOLDERS.get_or_init(|| {
        let vars: &[&'static str] =
            if cfg!(windows) { &["APPDATA", "LOCALAPPDATA"] } else { &["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] };
        let marks: &[&'static str] =
            if cfg!(windows) { &["%APPDATA%", "%LOCALAPPDATA%"] } else { &["$XDG_CONFIG_HOME", "$XDG_DATA_HOME", "$XDG_CACHE_HOME"] };
        // The home folder first: a folder inside it is then written from `~`.
        let mut folders: Vec<(String, &'static str)> =
            std::env::home_dir().and_then(|h| h.to_str().map(str::to_owned)).map(|h| (h, "~")).into_iter().collect();
        for (var, mark) in vars.iter().zip(marks) {
            if let Some(dir) = std::env::var_os(var).map(PathBuf::from).filter(|d| d.is_absolute()).and_then(|d| d.to_str().map(str::to_owned)) {
                folders.push((dir, mark));
            }
        }
        folders
    });
    folders.iter().fold(text.to_owned(), |text, (dir, mark)| abbreviate(&text, dir, mark, cfg!(windows)))
}

/// `text` with `dir` written as `mark`. On Windows (`windows`) a path matches without regard to ASCII
/// case and with either slash; elsewhere it matches exactly. A match must start and end a name
/// (`/srv/home/joana` is not the home `/home/joana`, nor `https://x.com/data` the folder `/data`): the folder
/// `C:\Users\Jo` is not found inside `C:\Users\Joana`.
fn abbreviate(text: &str, dir: &str, mark: &str, windows: bool) -> String {
    let dir = dir.trim_end_matches(|c| c == '/' || (windows && c == '\\'));
    // A folder of `/` or a bare drive would turn every path into the mark.
    if dir.len() < 3 {
        return text.to_owned();
    }
    let sep = |b: u8| b == b'/' || (windows && b == b'\\');
    let same = |part: &str| {
        part.len() == dir.len()
            && part.bytes().zip(dir.bytes()).all(|(a, b)| a == b || (windows && (a.eq_ignore_ascii_case(&b) || (sep(a) && sep(b)))))
    };
    let mut out = String::with_capacity(text.len());
    // A match starts and ends a name: what touches it on either side is not part of a file name.
    let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || "-_.".contains(c)));
    let mut rest = text;
    let mut prev = None;
    while let Some(c) = rest.chars().next() {
        if let Some(part) = rest.get(..dir.len())
            && same(part)
            && edge(prev)
            && edge(rest.get(dir.len()..).and_then(|after| after.chars().next()))
        {
            out.push_str(mark);
            prev = part.chars().next_back();
            rest = rest.get(dir.len()..).unwrap_or_default();
            continue;
        }
        out.push(c);
        prev = Some(c);
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
    }
    out
}

/// Where lines go besides standard error: kept in memory until a file is attached, then appended to
/// it until this run has written `max_bytes`.
pub struct Sink {
    file: Option<File>,
    pending: Vec<String>,
    dropped: usize,
    written: u64,
    max_bytes: u64,
    /// No more lines go to a file: none is coming, the cap was reached, or a write failed.
    closed: bool,
}

impl Sink {
    pub fn new(max_bytes: u64) -> Sink {
        Sink { file: None, pending: Vec::new(), dropped: 0, written: 0, max_bytes, closed: false }
    }

    /// Appends `line` to the file, or keeps it until [`Sink::attach`].
    pub fn write(&mut self, line: &str) {
        if self.closed {
            return;
        }
        if self.file.is_none() {
            if self.pending.len() < MAX_PENDING {
                self.pending.push(line.to_owned());
            } else {
                self.dropped = self.dropped.saturating_add(1);
            }
            return;
        }
        self.append(line);
    }

    /// Starts writing to `file`, first the lines kept so far.
    pub fn attach(&mut self, file: File) {
        self.file = Some(file);
        for line in std::mem::take(&mut self.pending) {
            self.append(&line);
        }
        if self.dropped > 0 {
            let note = format!("{} earlier log lines were dropped before the log file was opened\n", self.dropped);
            self.dropped = 0;
            self.append(&note);
        }
    }

    /// There will be no log file: forget the lines kept for it and keep no more.
    pub fn no_file(&mut self) {
        self.file = None;
        self.pending = Vec::new();
        self.dropped = 0;
        self.closed = true;
    }

    fn append(&mut self, line: &str) {
        if self.closed {
            return;
        }
        let Some(file) = self.file.as_mut() else { return };
        let len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        let text = if self.written.saturating_add(len) > self.max_bytes {
            self.closed = true;
            format!("this run reached {} bytes of log; later records go to standard error only\n", self.max_bytes)
        } else {
            self.written = self.written.saturating_add(len);
            line.to_owned()
        };
        // A full disk or a vanished file must not take the app down: drop the file sink.
        if file.write_all(text.as_bytes()).is_err() {
            self.file = None;
            self.closed = true;
        }
    }
}

/// The installed logger: a [`Filter`], standard error and a [`Sink`].
pub struct AppLogger {
    filter: Filter,
    stderr: bool,
    sink: Mutex<Sink>,
}

impl AppLogger {
    pub fn new(filter: Filter, stderr: bool) -> AppLogger {
        AppLogger { filter, stderr, sink: Mutex::new(Sink::new(MAX_BYTES)) }
    }

    /// This run has no log file (the agent commands: their protocol is on standard output, so their
    /// records go to standard error only).
    pub fn stderr_only(&self) {
        self.sink.lock().unwrap_or_else(PoisonError::into_inner).no_file();
    }

    /// Sends records to the log in `dir` (`None`: there is no settings folder); returns the file.
    /// On an error standard error stays the only sink.
    pub fn attach_dir(&self, dir: Option<&Path>) -> Result<PathBuf, String> {
        // A thread that panicked while logging leaves the sink usable: take it back.
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(dir) = dir else {
            sink.no_file();
            return Err("no settings folder".into());
        };
        match open_log(dir, FILE, PREVIOUS) {
            Ok((path, file)) => {
                sink.attach(file);
                Ok(path)
            }
            Err(e) => {
                sink.no_file();
                Err(format!("{}: {e}", dir.display()))
            }
        }
    }
}

impl log::Log for AppLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= self.filter.level_for(metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Formatted before the sink is locked, so a message that logs while it is formatted can't deadlock.
        let line = format_line(crate::recovery::now_secs(), record.level(), record.target(), &abbreviate_home(&record.args().to_string()));
        if self.stderr {
            // No terminal (a Windows GUI build, a closed pipe) is not an error worth reporting.
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        self.sink.lock().unwrap_or_else(PoisonError::into_inner).write(&line);
    }

    fn flush(&self) {}
}

/// Installs the logger (filter from `RUST_LOG`, else [`DEFAULT_FILTER`]); `None` when another logger
/// was installed first. Call [`AppLogger::attach_dir`] once the logs folder is known.
pub fn install() -> Option<&'static AppLogger> {
    static LOGGER: OnceLock<AppLogger> = OnceLock::new();
    let spec = std::env::var("RUST_LOG").ok().filter(|s| !s.trim().is_empty());
    let filter = Filter::parse(spec.as_deref().unwrap_or(DEFAULT_FILTER));
    let max = filter.max();
    let logger = LOGGER.get_or_init(|| AppLogger::new(filter, true));
    log::set_logger(logger).ok()?;
    log::set_max_level(max);
    Some(logger)
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Log as _;

    fn scratch(tag: &str) -> PathBuf {
        crate::scratch::folder(tag).join("logs")
    }

    fn warn(logger: &AppLogger, target: &str, message: &str) {
        logger.log(&log::Record::builder().level(log::Level::Warn).target(target).args(format_args!("{message}")).build());
    }

    fn logger() -> AppLogger {
        AppLogger::new(Filter::parse(DEFAULT_FILTER), false)
    }

    #[test]
    fn a_warning_reaches_the_file_even_when_logged_before_it_was_opened() {
        let dir = scratch("warn").join("Local Mindmap").join("logs");
        let logger = logger();
        warn(&logger, "localmindmap::legacy", "before the folder was known");
        let path = logger.attach_dir(Some(&dir)).expect("attach");
        warn(&logger, "localmindmap::recovery::store", "recovery: the copy could not be written");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("WARN  ["), "{text}");
        assert!(text.contains("localmindmap::legacy: before the folder was known"), "{text}");
        assert!(text.contains("localmindmap::recovery::store: recovery: the copy could not be written"), "{text}");
        assert!(text.contains(&format!("[{}] ", std::process::id())), "{text}");
        assert_eq!(path, dir.join(FILE));
    }

    #[test]
    fn a_folder_that_cannot_be_used_leaves_standard_error_only() {
        let root = scratch("blocked");
        std::fs::create_dir_all(&root).expect("dir");
        // A file where the folder should be: neither it nor anything under it can be created.
        let blocker = root.join("logs");
        std::fs::write(&blocker, b"a file").expect("write");
        let logger = logger();
        warn(&logger, "localmindmap", "kept until the file is known");
        assert!(logger.attach_dir(Some(&blocker.join("deeper"))).is_err());
        warn(&logger, "localmindmap", "after the failure");
        assert_eq!(std::fs::read(&blocker).expect("read"), b"a file");
        assert!(logger.attach_dir(None).is_err(), "no settings folder is not a crash either");
        warn(&logger, "localmindmap", "still fine");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_append_to_one_log_and_a_large_one_is_moved_aside() {
        let dir = scratch("append");
        let first = logger();
        first.attach_dir(Some(&dir)).expect("attach");
        warn(&first, "localmindmap", "first window");
        let second = logger();
        second.attach_dir(Some(&dir)).expect("attach");
        warn(&second, "localmindmap", "second window");
        let text = std::fs::read_to_string(dir.join(FILE)).expect("read");
        assert!(text.contains("first window") && text.contains("second window"), "{text}");

        let big = vec![b'x'; usize::try_from(MAX_BYTES).unwrap_or(0) + 1];
        std::fs::write(dir.join(FILE), &big).expect("big");
        let third = logger();
        third.attach_dir(Some(&dir)).expect("attach");
        warn(&third, "localmindmap", "third window");
        assert!(std::fs::read_to_string(dir.join(FILE)).expect("read").ends_with("third window\n"));
        assert_eq!(std::fs::metadata(dir.join(PREVIOUS)).expect("moved").len(), u64::try_from(big.len()).unwrap_or(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A log past the limit with something in the way of `localmindmap.1.log`: a folder that is not
    /// empty, which no rename replaces on any system.
    fn blocked_rotation(tag: &str) -> PathBuf {
        let dir = scratch(tag);
        std::fs::create_dir_all(dir.join(PREVIOUS).join("inside")).expect("dir");
        std::fs::write(dir.join(FILE), vec![b'x'; usize::try_from(MAX_BYTES).unwrap_or(0) + 1]).expect("big");
        dir
    }

    #[test]
    fn a_log_that_cannot_be_moved_aside_is_still_written_to() {
        let dir = blocked_rotation("rotate-blocked");
        let logger = logger();
        logger.attach_dir(Some(&dir)).expect("the run keeps its log");
        warn(&logger, "localmindmap", "after a failed rotation");
        assert!(std::fs::read_to_string(dir.join(FILE)).expect("read").ends_with("after a failed rotation\n"));
        assert!(dir.join(PREVIOUS).join("inside").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The case from the field: the log open in another program that does not share it for delete.
    #[cfg(windows)]
    #[test]
    fn a_log_held_open_by_another_program_is_still_written_to() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = scratch("rotate-held");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join(FILE), vec![b'x'; usize::try_from(MAX_BYTES).unwrap_or(0) + 1]).expect("big");
        // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE: a rename is refused.
        let holder = OpenOptions::new().read(true).share_mode(0x1 | 0x2).open(dir.join(FILE)).expect("hold");
        let logger = logger();
        logger.attach_dir(Some(&dir)).expect("the run keeps its log");
        warn(&logger, "localmindmap", "while another program holds it");
        drop(holder);
        assert!(std::fs::read_to_string(dir.join(FILE)).expect("read").ends_with("while another program holds it\n"));
        assert!(!dir.join(PREVIOUS).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_run_writes_at_most_its_share() {
        let dir = scratch("cap");
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("capped.log");
        let mut sink = Sink::new(40);
        sink.attach(File::create(&path).expect("create"));
        sink.write("0123456789\n");
        sink.write("0123456789\n");
        sink.write("0123456789\n");
        sink.write("0123456789\n");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.starts_with("0123456789\n0123456789\n0123456789\nthis run reached 40 bytes"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn records_kept_before_the_file_are_bounded() {
        let mut sink = Sink::new(MAX_BYTES);
        for _ in 0..MAX_PENDING + 5 {
            sink.write("line\n");
        }
        assert_eq!(sink.pending.len(), MAX_PENDING);
        assert_eq!(sink.dropped, 5);
        sink.no_file();
        sink.write("line\n");
        assert!(sink.pending.is_empty());
    }

    #[test]
    fn the_home_folder_is_written_as_a_tilde() {
        let win = |t: &str| abbreviate(t, r"C:\Users\Joana", "~", true);
        assert_eq!(
            win(r"C:\Users\Joana\AppData\Roaming\Local Mindmap\recovery could not be listed"),
            r"~\AppData\Roaming\Local Mindmap\recovery could not be listed"
        );
        assert_eq!(win("c:/users/JOANA/maps and C:\\Users\\Joana"), "~/maps and ~");
        assert_eq!(
            win(r"C:\Users\Joanabc\x and C:\Users\Joana.old"),
            r"C:\Users\Joanabc\x and C:\Users\Joana.old",
            "another account's folder is not this one"
        );
        assert_eq!(win(r"(C:\Users\Joana): ação"), "(~): ação");
        assert_eq!(win(r"\\?\C:\Users\Joana\maps"), r"\\?\~\maps", "a verbatim path");
        assert_eq!(win(r"D:\backupC:\Users\Joana"), r"D:\backupC:\Users\Joana");
        let unix = |t: &str| abbreviate(t, "/home/joana", "~", false);
        assert_eq!(unix("file:///home/joana/x"), "file://~/x");
        assert_eq!(unix("/srv/home/joana/x \"/home/joana\""), "/srv/home/joana/x \"~\"", "a folder that only ends the same");
        assert_eq!(abbreviate("https://x.com/data/y and /data/y", "/data", "$XDG_DATA_HOME", false), "https://x.com/data/y and $XDG_DATA_HOME/y");
        assert_eq!(abbreviate("/home/joana/.config and /home/Joana/x", "/home/joana/", "~", false), "~/.config and /home/Joana/x", "exact on Unix");
        assert_eq!(abbreviate("/x and C:\\y", "/", "~", false), "/x and C:\\y", "a home of / is no home");
        assert_eq!(abbreviate("anything", "", "~", true), "anything");
    }

    /// Windows can also spell a folder by its short 8.3 name (`RUNNER~1` for `runneradmin`); asking
    /// it for that name takes a system call this crate does not make, so the short spelling is
    /// written as it is.
    #[test]
    fn only_the_long_spelling_of_the_home_is_abbreviated() {
        let text = r"C:\Users\RUNNER~1\AppData\Local\Temp\x";
        assert_eq!(abbreviate(text, r"C:\Users\runneradmin", "~", true), text);
    }

    #[test]
    fn folders_outside_the_home_are_written_by_their_variable() {
        let appdata = |t: &str| abbreviate(t, r"D:\Dados\joana\AppData\Roaming", "%APPDATA%", true);
        assert_eq!(appdata(r"d:\dados\JOANA\AppData\Roaming\Local Mindmap\recovery"), r"%APPDATA%\Local Mindmap\recovery");
        let share = abbreviate(r"\\server\profiles\joana\AppData\Local\x", r"\\server\profiles\joana\AppData\Local", "%LOCALAPPDATA%", true);
        assert_eq!(share, r"%LOCALAPPDATA%\x");
        assert_eq!(appdata(r"D:\Dados\joana\AppData\Roaming2\x"), r"D:\Dados\joana\AppData\Roaming2\x", "the same end of name");
        assert_eq!(abbreviate("/data/joana/cfg/Local Mindmap", "/data/joana/cfg", "$XDG_CONFIG_HOME", false), "$XDG_CONFIG_HOME/Local Mindmap");
    }

    #[test]
    fn a_log_that_never_moves_aside_starts_over_past_twice_the_limit() {
        let dir = scratch("rotate-never");
        std::fs::create_dir_all(dir.join(PREVIOUS).join("inside")).expect("dir");
        std::fs::write(dir.join(FILE), vec![b'x'; usize::try_from(2 * MAX_BYTES).unwrap_or(0) + 1]).expect("huge");
        let logger = logger();
        logger.attach_dir(Some(&dir)).expect("attach");
        warn(&logger, "localmindmap", "after starting over");
        let text = std::fs::read_to_string(dir.join(FILE)).expect("read");
        assert!(!text.contains('x') && text.ends_with("after starting over\n"), "{} bytes", text.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_filter_keeps_the_apps_info_and_everyones_warnings() {
        let f = Filter::parse(DEFAULT_FILTER);
        assert_eq!(f.level_for("localmindmap::recovery::store"), LevelFilter::Info);
        assert_eq!(f.level_for("localmindmap_io"), LevelFilter::Info);
        assert_eq!(f.level_for("craft_update::check"), LevelFilter::Info);
        // How the video start went is written by the crate that draws the window.
        assert_eq!(f.level_for("craft_platform::graphics::launch"), LevelFilter::Info);
        assert_eq!(f.level_for("wgpu_core::device"), LevelFilter::Warn);
        assert_eq!(f.max(), LevelFilter::Info);
        let custom = Filter::parse("error,localmindmap=debug,bogus=loud");
        assert_eq!(custom.level_for("localmindmap::app"), LevelFilter::Debug);
        assert_eq!(custom.level_for("localmindmapx"), LevelFilter::Error);
        assert_eq!(custom.level_for("bogus"), LevelFilter::Error, "an unknown level is skipped");
    }
}
