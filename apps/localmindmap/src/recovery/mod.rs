//! Crash recovery: while the open map has unsaved changes, a copy of it is kept in the app's own
//! folder (never next to the user's file, never over it), and a copy a crashed window left behind is
//! offered at the next start.
//!
//! - **Where:** `<config>/Local Mindmap/recovery/` (`%APPDATA%` on Windows, `$XDG_CONFIG_HOME` or
//!   `~/.config` on Linux); `LOCALMINDMAP_RECOVERY_DIR` points it elsewhere ([`default_root`] is the
//!   one place that reads it).
//! - **When:** the first change after a clean state is copied at once; after that the map is looked at
//!   every [`INTERVAL`] while it is dirty, and a copy is written only when the map (or its file)
//!   changed since the last one.
//! - **Until:** the map is clean again (saved, or replaced by a clean one after "Don't save"), or the
//!   window closes normally. A clean session leaves nothing behind.
//! - **Whose:** see [`store`]: a lock held by each running window tells its copies apart.

mod prompt;
mod store;

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use prompt::{Answer, prompt};
/// The private folder the log files use too.
pub(crate) use store::private_dir;
pub use store::{Found, Scan, Store};

use crate::doc::Document;
use crate::suite_entry::APP;

/// How often a dirty map is looked at for a new copy.
pub const INTERVAL: Duration = Duration::from_secs(30);

/// The folder of the copies: `LOCALMINDMAP_RECOVERY_DIR` when set (tests and manual runs), else
/// `recovery` in the app's settings folder.
pub fn default_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("LOCALMINDMAP_RECOVERY_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    crate::prefs::config_dir().map(|dir| dir.join(APP.name).join("recovery"))
}

/// Seconds since the Unix epoch, now.
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// The copy of this window's map, kept up to date with the map.
pub struct Recovery {
    store: Store,
    /// When the map was last looked at; `None` while it is clean, so the first change is copied at once.
    last_check: Option<Instant>,
    /// What the copy on disk holds: the map's file and its JSON. `None`: there is no copy.
    written: Option<(Option<PathBuf>, Option<localmindmap_io::Stamp>, String)>,
}

impl Recovery {
    /// Opens this window's session in `root` and looks for copies of windows that are gone.
    pub fn start(root: PathBuf) -> std::io::Result<(Self, Scan)> {
        let mut store = Store::open(root)?;
        let scan = store.scan();
        Ok((Self { store, last_check: None, written: None }, scan))
    }

    /// Keeps the copy in step with `doc` at `now`: removes it when the map is clean, writes it when
    /// the map changed and the interval has passed. Returns when to look again (`None`: only when
    /// the map changes, which is a frame anyway).
    pub fn tick(&mut self, doc: &Document, now: Instant) -> Result<Option<Duration>, String> {
        if !doc.dirty {
            self.last_check = None;
            if self.written.take().is_some() {
                self.store.clear().map_err(|e| e.to_string())?;
            }
            return Ok(None);
        }
        if let Some(last) = self.last_check {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < INTERVAL {
                return Ok(Some(INTERVAL - elapsed));
            }
        }
        self.last_check = Some(now);
        self.write_if_changed(doc)?;
        Ok(Some(INTERVAL))
    }

    /// Writes the copy now (a recovered map, so it is never without one), when it differs from the last.
    pub fn write_now(&mut self, doc: &Document, now: Instant) -> Result<(), String> {
        self.last_check = Some(now);
        self.write_if_changed(doc)
    }

    fn write_if_changed(&mut self, doc: &Document) -> Result<(), String> {
        let json = localmindmap_io::to_json(&doc.map).map_err(|e| e.to_string())?;
        if self.written.as_ref().is_some_and(|(path, disk, last)| *path == doc.path && *disk == doc.disk && *last == json) {
            return Ok(());
        }
        self.store.write_copy(&doc.map, doc.path.as_deref(), doc.disk, now_secs()).map_err(|e| e.to_string())?;
        self.written = Some((doc.path.clone(), doc.disk, json));
        Ok(())
    }

    /// Deletes a copy found at start (recovered, or discarded).
    pub fn discard(&mut self, id: &str) -> std::io::Result<()> {
        self.store.discard(id)
    }

    /// Leaves a copy found at start on disk, for the next start.
    pub fn release(&mut self, id: &str) {
        self.store.release(id);
    }

    /// The window closed normally: this window's copy and its lock go.
    pub fn close(self) -> std::io::Result<()> {
        self.store.close()
    }

    /// This window's copy, written or not.
    #[cfg(test)]
    pub fn own_copy(&self) -> PathBuf {
        self.store.own_copy()
    }
}

/// How long ago `taken_at` was, in a few words of the current language.
pub fn age(taken_at: u64, now: u64) -> String {
    let minutes = now.saturating_sub(taken_at) / 60;
    if minutes < 1 {
        crate::tl!("less than a minute ago").to_string()
    } else if minutes < 60 {
        crate::i18n::tr_fmt("{n} min ago", &[("n", &minutes.to_string())])
    } else if minutes < 48 * 60 {
        crate::i18n::tr_fmt("{n} h ago", &[("n", &(minutes / 60).to_string())])
    } else {
        crate::i18n::tr_fmt("{n} days ago", &[("n", &(minutes / (24 * 60)).to_string())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use localmindmap_model::MindMap;

    fn scratch(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("localmindmap-cadence-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn doc(dirty: bool) -> Document {
        Document { map: MindMap::new("Map", "Central"), path: None, dirty, disk: None }
    }

    fn edit(doc: &mut Document, text: &str) {
        let root = doc.map.root_id().map(str::to_string).unwrap_or_default();
        doc.map.add_child(&root, text, None);
        doc.dirty = true;
    }

    fn modified(recovery: &Recovery) -> Option<SystemTime> {
        std::fs::metadata(recovery.own_copy()).and_then(|m| m.modified()).ok()
    }

    #[test]
    fn a_clean_map_writes_no_copy() {
        let root = scratch("clean");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let now = Instant::now();
        assert_eq!(recovery.tick(&doc(false), now), Ok(None));
        assert_eq!(recovery.tick(&doc(false), now + INTERVAL * 3), Ok(None));
        assert!(!recovery.own_copy().exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_change_is_copied_at_once() {
        let root = scratch("dirty");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let mut map = doc(false);
        edit(&mut map, "first");
        assert_eq!(recovery.tick(&map, Instant::now()), Ok(Some(INTERVAL)));
        let text = std::fs::read_to_string(recovery.own_copy()).expect("a copy");
        assert!(text.contains("first"), "{text}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn later_changes_wait_for_the_interval_and_an_unchanged_map_is_not_rewritten() {
        let root = scratch("interval");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let mut map = doc(false);
        let start = Instant::now();
        edit(&mut map, "one");
        recovery.tick(&map, start).expect("tick");
        edit(&mut map, "two");
        let wait = recovery.tick(&map, start + Duration::from_secs(10)).expect("tick");
        assert_eq!(wait, Some(Duration::from_secs(20)), "the next look is when the interval ends");
        assert!(!std::fs::read_to_string(recovery.own_copy()).expect("copy").contains("two"), "not yet");
        recovery.tick(&map, start + INTERVAL).expect("tick");
        assert!(std::fs::read_to_string(recovery.own_copy()).expect("copy").contains("two"));

        // Nothing changed: the file is not touched again.
        let before = modified(&recovery);
        std::fs::remove_file(recovery.own_copy()).expect("remove to detect a rewrite");
        recovery.tick(&map, start + INTERVAL * 2).expect("tick");
        assert!(before.is_some());
        assert!(!recovery.own_copy().exists(), "an unchanged map is not written again");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn saving_removes_the_copy() {
        let root = scratch("saved");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let mut map = doc(false);
        edit(&mut map, "work");
        recovery.tick(&map, Instant::now()).expect("tick");
        assert!(recovery.own_copy().exists());
        let target = root.join("saved.tmind");
        map.save(&target).expect("save");
        assert_eq!(recovery.tick(&map, Instant::now()), Ok(None));
        assert!(!recovery.own_copy().exists(), "a saved map has no copy");

        // Dirty again after the save: copied at once, with the file it now has.
        edit(&mut map, "more");
        recovery.tick(&map, Instant::now()).expect("tick");
        let text = std::fs::read_to_string(recovery.own_copy()).expect("copy");
        assert!(text.contains("saved.tmind"), "{text}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn closing_normally_leaves_no_copy() {
        let root = scratch("close");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let mut map = doc(false);
        edit(&mut map, "discarded");
        recovery.tick(&map, Instant::now()).expect("tick");
        recovery.close().expect("close");
        let left: Vec<_> = std::fs::read_dir(&root).expect("list").flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_age_is_said_in_minutes_hours_or_days() {
        crate::i18n::set_language("en");
        assert_eq!(age(1000, 1030), "less than a minute ago");
        assert_eq!(age(0, 5 * 60), "5 min ago");
        assert_eq!(age(0, 3 * 3600), "3 h ago");
        assert_eq!(age(0, 3 * 86400), "3 days ago");
        assert_eq!(age(100, 0), "less than a minute ago", "a clock that went back is not a negative age");
    }
}
