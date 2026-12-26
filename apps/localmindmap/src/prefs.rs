//! The app's own settings, kept in a small JSON file next to the rest of the user's data.
//!
//! Only what the app itself needs: the interface language, the theme and whether the update check
//! runs at startup. The maps live in the files the user opens, never here, and nothing about them
//! is cached in this file.
//!
//! A file that is missing or can't be read gives the defaults: it never keeps the app from opening. The app can be
//! open more than once over the same file, and a newer version may have written it: [`Store`] writes only what changed
//! in its own window, and keeps the rest as it is there.

use std::fs::{self, File, TryLockError};
use std::io::{Error, ErrorKind, Read as _, Result, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use localmindmap_io::held;
use serde_json::{Map, Value};

use crate::i18n;
use crate::suite_entry::APP;

/// The file name inside the app's folder.
const FILE: &str = "prefs.json";

/// What an error says when another window keeps the file. The interface translates it.
pub const BUSY: &str = "another window is writing the settings";
/// What an error says when the environment has no folder for settings. The interface translates it.
pub const NO_FOLDER: &str = "there is no folder for settings";

/// What the app remembers between runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// The `language` setting: `auto` or a code from `i18n::LANGUAGES`.
    pub language: String,
    /// The `theme` setting: `system` (follow the OS, the default), `light` or `dark` (`craft_icons::ThemeMode`).
    pub theme: String,
    /// Check for a new release when the app opens, on by default: the updater's prompt opens when
    /// there is one. Off, that check does not run; "Check for Updates…" in About still does.
    pub check_updates_at_startup: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { language: i18n::AUTO.to_string(), theme: craft_icons::ThemeMode::System.id().to_string(), check_updates_at_startup: true }
    }
}

impl Prefs {
    /// Each choice on its own: one that is missing, or that isn't written as this version writes it, is the default.
    fn from_fields(settings: &Map<String, Value>) -> Self {
        let default = Self::default();
        let text = |name: &str| settings.get(name).and_then(Value::as_str).map(str::to_owned);
        Self {
            language: text("language").unwrap_or(default.language),
            theme: text("theme").unwrap_or(default.theme),
            check_updates_at_startup: settings.get("check_updates_at_startup").and_then(Value::as_bool).unwrap_or(default.check_updates_at_startup),
        }
    }

    /// Each choice under its name in the file.
    fn fields(&self) -> [(&'static str, Value); 3] {
        let Self { language, theme, check_updates_at_startup } = self;
        [("language", language.as_str().into()), ("theme", theme.as_str().into()), ("check_updates_at_startup", (*check_updates_at_startup).into())]
    }
}

/// `<config>/<App Name>/prefs.json`, following the environment (and a redirected Windows profile): where the settings
/// belong. [`file`] is where they are.
pub fn path() -> Option<PathBuf> {
    crate::system::config_dir().map(|dir| dir.join(APP.name).join(FILE))
}

/// The settings file of this run: [`path`], or the one in the old-named folder while that folder still waits to be
/// moved ([`crate::legacy::settings_dir`]).
pub fn file() -> Option<PathBuf> {
    crate::legacy::settings_dir().map(|dir| dir.join(FILE))
}

/// What the file holds.
enum OnDisk {
    Nothing,
    /// The choices, and all the file has as it has it: also what this version doesn't know.
    Settings(Prefs, Map<String, Value>),
    /// Something that is not a JSON object.
    Unreadable,
}

/// Whether to wait for another window that is saving, or for another program that holds the file for a moment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    Patiently,
    /// One try of each step.
    No,
}

fn read(path: &Path, wait: Wait) -> Result<OnDisk> {
    let file = if wait == Wait::Patiently { held::open(path) } else { File::open(path) };
    let mut bytes = Vec::new();
    match file.and_then(|mut file| file.read_to_end(&mut bytes)) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(OnDisk::Nothing),
        Err(e) => return Err(e),
    }
    let settings = serde_json::from_slice::<Map<String, Value>>(&bytes);
    Ok(settings.map_or(OnDisk::Unreadable, |settings| OnDisk::Settings(Prefs::from_fields(&settings), settings)))
}

/// How long a save waits for another window that is saving.
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// The settings file, and what this window last read from it or wrote to it.
#[derive(Debug)]
pub struct Store {
    file: Option<PathBuf>,
    saved: Prefs,
}

impl Store {
    /// Reads `file`. Without one (no folder for settings) the defaults hold, and a save is an error.
    pub fn open(file: Option<PathBuf>) -> Self {
        let saved = match file.as_deref().map(|file| (file, read(file, Wait::Patiently))) {
            None | Some((_, Ok(OnDisk::Nothing))) => Prefs::default(),
            Some((_, Ok(OnDisk::Settings(prefs, _)))) => prefs,
            Some((file, Ok(OnDisk::Unreadable))) => {
                log::warn!("prefs: {} is not a settings file; using the defaults", file.display());
                Prefs::default()
            }
            Some((file, Err(e))) => {
                log::warn!("prefs: {} could not be read ({e}); using the defaults", file.display());
                Prefs::default()
            }
        };
        Self { file, saved }
    }

    /// A file whose settings are `saved` (tests).
    #[cfg(test)]
    pub fn with(file: PathBuf, saved: Prefs) -> Self {
        Self { file: Some(file), saved }
    }

    #[cfg(test)]
    pub fn file(&self) -> &Path {
        self.file.as_deref().expect("a file")
    }

    pub fn saved(&self) -> &Prefs {
        &self.saved
    }

    /// Whether `prefs` has a choice that is not in the file yet: a save that failed.
    pub fn is_pending(&self, prefs: &Prefs) -> bool {
        self.saved != *prefs
    }

    /// Writes the choices of `prefs` that changed in this window; the rest stays as the file has it: what another
    /// window saved, a field of a newer version, a theme or a language this one doesn't know. A file that can't be
    /// understood is copied to `prefs.unreadable.json` before it is written over, and one that can't be read is left
    /// alone. After an error everything is still pending: the next save tries it again.
    pub fn save(&mut self, prefs: &Prefs) -> Result<()> {
        self.write(prefs, Wait::Patiently)
    }

    /// [`Self::save`] without waiting for anybody, for the end of the Windows session, whose time is short.
    pub fn save_at_once(&mut self, prefs: &Prefs) -> Result<()> {
        self.write(prefs, Wait::No)
    }

    fn write(&mut self, prefs: &Prefs, wait: Wait) -> Result<()> {
        if !self.is_pending(prefs) {
            return Ok(());
        }
        let file = self.file.as_deref().ok_or_else(|| Error::new(ErrorKind::NotFound, NO_FOLDER))?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let _saving = lock(file, wait)?;
        let on_disk = match read(file, wait)? {
            OnDisk::Settings(_, settings) => Some(settings),
            OnDisk::Nothing => None,
            OnDisk::Unreadable => {
                fs::copy(file, file.with_extension("unreadable.json"))?;
                None
            }
        };
        let all = on_disk.is_none();
        let mut settings = on_disk.unwrap_or_default();
        for ((name, ours), (_, before)) in prefs.fields().into_iter().zip(self.saved.fields()) {
            if all || ours != before {
                settings.insert(name.into(), ours);
            }
        }
        let text = serde_json::to_string_pretty(&settings)?;
        replace(file, &text, wait)?;
        self.saved = prefs.clone();
        Ok(())
    }
}

/// Writes `text` over `file` through a file beside it, which is on the disk before it takes the place: a power cut leaves
/// the old settings or the new ones, never an empty file.
fn replace(file: &Path, text: &str, wait: Wait) -> Result<()> {
    let temp = file.with_extension(format!("json.{}.tmp", std::process::id()));
    let written = (|| {
        let mut new = File::create(&temp)?;
        new.write_all(text.as_bytes())?;
        localmindmap_io::sync(&new)?;
        drop(new);
        if wait == Wait::Patiently { held::rename(&temp, file) } else { fs::rename(&temp, file) }
    })();
    if written.is_err()
        && let Err(e) = fs::remove_file(&temp)
        && e.kind() != ErrorKind::NotFound
    {
        log::warn!("prefs: {} was left behind: {e}", temp.display());
    }
    written
}

/// One window at a time between reading the file and writing it. The system lets go of the lock with its holder, also
/// after a crash. `None` where the folder's file system has no locks: better to save without one.
fn lock(file: &Path, wait: Wait) -> Result<Option<File>> {
    let lock = File::options().create(true).write(true).truncate(false).open(file.with_extension("lock"))?;
    let started = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(Some(lock)),
            Err(TryLockError::Error(_)) => return Ok(None),
            Err(TryLockError::WouldBlock) if wait == Wait::Patiently && started.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(TryLockError::WouldBlock) => return Err(Error::new(ErrorKind::TimedOut, BUSY)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        crate::scratch::folder(name).join(FILE)
    }

    fn prefs(language: &str, theme: &str) -> Prefs {
        Prefs { language: language.into(), theme: theme.into(), check_updates_at_startup: true }
    }

    fn load(path: &Path) -> Prefs {
        Store::open(Some(path.to_path_buf())).saved().clone()
    }

    fn json(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).expect("the file")).expect("JSON")
    }

    #[test]
    fn a_missing_language_reads_as_auto() {
        let path = scratch("empty");
        assert_eq!(load(&path), Prefs::default(), "no file");
        fs::write(&path, "{}").expect("a file");
        let prefs = load(&path);
        assert_eq!(prefs.language, i18n::AUTO);
        assert_eq!(prefs.theme, "system");
    }

    #[test]
    fn the_language_and_the_theme_survive_a_round_trip() {
        // The folder is made with the first save.
        let path = crate::scratch::folder("roundtrip").join("new").join(FILE);
        let prefs = prefs("pt-br", "dark");
        let mut store = Store::open(Some(path.clone()));
        assert!(store.is_pending(&prefs));
        store.save(&prefs).expect("saved");
        assert!(!store.is_pending(&prefs));
        let back = load(&path);
        assert_eq!(back.language, "pt-br");
        assert_eq!(crate::theme::mode_from_pref(&back.theme), craft_icons::ThemeMode::Dark);
    }

    /// A settings file from before the choice (no such field) opens checking.
    #[test]
    fn a_file_without_the_update_check_opens_checking() {
        let path = scratch("old");
        fs::write(&path, r#"{"language":"es","theme":"dark"}"#).expect("a file");
        assert_eq!(load(&path), prefs("es", "dark"));
        assert!(load(&path).check_updates_at_startup);
    }

    #[test]
    fn the_update_check_choice_survives_a_round_trip() {
        let path = scratch("update-check");
        let mut prefs = Prefs::default();
        assert!(prefs.check_updates_at_startup, "on by default");
        prefs.check_updates_at_startup = false;
        Store::open(Some(path.clone())).save(&prefs).expect("saved");
        assert!(!load(&path).check_updates_at_startup);
    }

    #[test]
    fn the_path_ends_with_the_app_folder_and_the_file() {
        let path = path().expect("the folder of the test");
        assert!(path.ends_with(Path::new(APP.name).join(FILE)), "{}", path.display());
        assert_eq!(file(), Some(path));
    }

    /// Another program that holds the file when the app opens (an antivirus, a sync client) does not make it open in
    /// another language.
    #[cfg(windows)]
    #[test]
    fn a_file_held_for_a_moment_is_read_all_the_same() {
        let path = scratch("held");
        Store::open(Some(path.clone())).save(&prefs("es", "dark")).expect("a file");
        let read = (0..20).find_map(|_| crate::scratch::while_held(&path, crate::scratch::SHARE_NOTHING, || load(&path)));
        assert_eq!(read, Some(prefs("es", "dark")));
    }

    /// Two windows over the same file: each saves its own choice and keeps the other's.
    #[test]
    fn a_window_keeps_what_another_saved() {
        let path = scratch("two-windows");
        let start = prefs("en", "light");
        let open = || Store::open(Some(path.clone()));
        open().save(&start).expect("a file");
        let (mut one, mut other) = (open(), open());
        one.save(&Prefs { language: "es".into(), ..start.clone() }).expect("the language");
        other.save(&Prefs { check_updates_at_startup: false, ..start }).expect("the update check");
        let both = Prefs { check_updates_at_startup: false, ..prefs("es", "light") };
        assert_eq!(load(&path), both);
        // Again from the first, whose window never heard of the other's choice.
        one.save(&prefs("es", "dark")).expect("the theme");
        assert_eq!(load(&path), Prefs { theme: "dark".into(), ..both });
    }

    /// What this version doesn't know stays in the file until the person changes that very choice.
    #[test]
    fn what_a_newer_version_wrote_is_kept() {
        let path = scratch("newer");
        fs::write(&path, r#"{"language":"tlh","theme":"sepia","zoom":{"last":2}}"#).expect("a file");
        let mut store = Store::open(Some(path.clone()));
        let mut prefs = store.saved().clone();
        assert_eq!(i18n::resolve(&prefs.language), i18n::resolve("en"));
        assert_eq!(crate::theme::mode_from_pref(&prefs.theme), craft_icons::ThemeMode::System);
        prefs.check_updates_at_startup = false;
        store.save(&prefs).expect("saved");
        let mut expected = serde_json::json!({"language": "tlh", "theme": "sepia", "zoom": {"last": 2}, "check_updates_at_startup": false});
        assert_eq!(json(&path), expected);
        prefs.theme = "dark".into();
        store.save(&prefs).expect("saved");
        expected["theme"] = "dark".into();
        assert_eq!(json(&path), expected);
    }

    /// A choice that a newer version writes as something else is the default here, and spoils none of the others.
    #[test]
    fn a_choice_of_another_type_is_the_default_and_is_kept() {
        let path = scratch("other-type");
        fs::write(&path, r#"{"language":"es","theme":{"day":"sepia"},"check_updates_at_startup":false}"#).expect("a file");
        let mut prefs = Prefs { check_updates_at_startup: false, ..prefs("es", "system") };
        assert_eq!(load(&path), prefs);
        let mut store = Store::open(Some(path.clone()));
        prefs.language = "en".into();
        store.save(&prefs).expect("saved");
        assert_eq!(json(&path), serde_json::json!({"language": "en", "theme": {"day": "sepia"}, "check_updates_at_startup": false}));
        assert!(!path.with_file_name("prefs.unreadable.json").exists());
    }

    /// Reading, merging and writing are one step for the other windows: with nothing between them, choices get lost.
    #[test]
    fn windows_that_save_at_the_same_time_lose_nothing() {
        let path = scratch("same-time");
        for round in 0..20 {
            let start = prefs("en", "light");
            fs::write(&path, r#"{"language":"en","theme":"light"}"#).expect("a file");
            let choices = [
                Prefs { language: "es".into(), ..start.clone() },
                Prefs { theme: "dark".into(), ..start.clone() },
                Prefs { check_updates_at_startup: false, ..start },
            ];
            let together = std::sync::Barrier::new(choices.len());
            std::thread::scope(|scope| {
                for choice in &choices {
                    scope.spawn(|| {
                        let mut store = Store::open(Some(path.clone()));
                        together.wait();
                        // On a slow disk the others may keep the file longer than a save waits.
                        let deadline = Instant::now() + Duration::from_secs(60);
                        while let Err(e) = store.save(choice) {
                            assert!(e.kind() == ErrorKind::TimedOut && Instant::now() < deadline, "{e}");
                        }
                    });
                }
            });
            assert_eq!(load(&path), Prefs { check_updates_at_startup: false, ..prefs("es", "dark") }, "round {round}");
        }
    }

    /// Settings nobody can understand are kept aside before the app writes its own over them.
    #[test]
    fn an_unreadable_file_is_kept_before_it_is_written_over() {
        let path = scratch("kept");
        fs::write(&path, "{ by hand, and wrong").expect("a file");
        assert_eq!(load(&path), Prefs::default());
        let prefs = prefs("es", "dark");
        Store::open(Some(path.clone())).save(&prefs).expect("saved");
        assert_eq!(load(&path), prefs);
        let kept = fs::read_to_string(path.with_file_name("prefs.unreadable.json")).expect("the copy");
        assert_eq!(kept, "{ by hand, and wrong");
    }

    /// A save that fails is still to be done, and the next one does it.
    #[test]
    fn a_save_that_failed_is_done_by_the_next_one() {
        let path = scratch("retry");
        // A folder where the file goes.
        fs::create_dir_all(&path).expect("a folder");
        let mut store = Store::with(path.clone(), Prefs::default());
        let mut prefs = Prefs { language: "es".into(), ..Prefs::default() };
        store.save(&prefs).expect_err("a folder is no file");
        assert!(store.is_pending(&prefs));
        fs::remove_dir(&path).expect("the folder goes");
        prefs.theme = "dark".into();
        store.save(&prefs).expect("saved");
        assert_eq!(load(&path), prefs);
    }

    /// Without a folder for settings the app opens with the defaults, and a choice says it can't be kept.
    #[test]
    fn without_a_folder_the_defaults_hold_and_a_save_says_so() {
        let mut store = Store::open(None);
        assert_eq!(store.saved(), &Prefs::default());
        let refused = store.save(&prefs("es", "dark")).expect_err("nowhere to write");
        assert_eq!(refused.to_string(), NO_FOLDER);
    }
}
