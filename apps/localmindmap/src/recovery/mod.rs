//! Crash recovery: while the open map has unsaved changes, a copy of it is kept in the app's own
//! folder (never next to the user's file, never over it), and a copy a crashed window left behind is
//! offered at the next start.
//!
//! - **Where:** `<config>/Local Mindmap/recovery/` (`%APPDATA%` on Windows, `$XDG_CONFIG_HOME` or
//!   `~/.config` on Linux); `LOCALMINDMAP_RECOVERY_DIR` points it elsewhere ([`default_root`] is the
//!   one place that reads it).
//! - **When:** the first change after a clean state is copied at once; after that the map is looked at
//!   every [`INTERVAL`] while it is dirty, and a copy is written only when the map (or its file)
//!   changed since the last one. What is typed in a card or a note and not confirmed yet counts as a change and goes
//!   in the copy, in the place it would take in the map.
//! - **At the end of a Windows session** (sign out, shut down, restart) the copy is written at once and stays, for the
//!   next start: the map's own file is never written there (`LocalApp::before_the_session_ends`).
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

use localmindmap_model::MindMap;

use crate::doc::Document;

/// How often a dirty map is looked at for a new copy.
pub const INTERVAL: Duration = Duration::from_secs(30);

/// The folder of the copies: `LOCALMINDMAP_RECOVERY_DIR` when set (tests and manual runs), else
/// `recovery` in the app's settings folder.
pub fn default_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("LOCALMINDMAP_RECOVERY_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    crate::legacy::settings_dir().map(|dir| dir.join("recovery"))
}

/// Seconds since the Unix epoch, now.
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// What is typed in a field and not in the map yet: the map as it would be with it. `None`: nothing is.
pub type Drafts<'a> = Option<&'a dyn Fn() -> MindMap>;

/// The copy of this window's map, kept up to date with the map.
pub struct Recovery {
    store: Store,
    /// When the map was last looked at; `None` while it is clean, so the first change is copied at once.
    last_check: Option<Instant>,
    /// What the copy on disk holds: the map's file and its JSON. `None`: there is no copy.
    written: Option<(Option<PathBuf>, Option<localmindmap_io::Stamp>, String)>,
    /// The copy of a map that is clean again could not be deleted: when to try once more.
    clear_again: Option<Instant>,
    /// The last write failed.
    failing: bool,
}

impl Recovery {
    /// Opens this window's session in `root` and looks for copies of windows that are gone.
    pub fn start(root: PathBuf) -> std::io::Result<(Self, Scan)> {
        let mut store = Store::open(root)?;
        let scan = store.scan();
        Ok((Self { store, last_check: None, written: None, clear_again: None, failing: false }, scan))
    }

    /// Keeps the copy in step with `doc` and what is typed over it at `now`: removes it when there is nothing unsaved,
    /// writes it when something changed and the interval has passed. Returns when to look again (`None`: only when
    /// something changes, which is a frame anyway).
    pub fn tick(&mut self, doc: &Document, drafts: Drafts<'_>, now: Instant) -> Result<Option<Duration>, String> {
        if !doc.dirty && drafts.is_none() {
            self.last_check = None;
            // Nothing needs a copy now: a failure with the next changes is another one, to be told again.
            self.failing = false;
            return Ok(self.clear(now));
        }
        self.clear_again = None;
        if let Some(last) = self.last_check {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < INTERVAL {
                return Ok(Some(INTERVAL - elapsed));
            }
        }
        self.write_now(doc, drafts, now)?;
        Ok(Some(INTERVAL))
    }

    /// Removes the copy of a map that is clean again. One that cannot be deleted (another program has it open) is tried
    /// again later: left behind, it would be offered as lost work at the next start.
    fn clear(&mut self, now: Instant) -> Option<Duration> {
        self.written.as_ref()?;
        if let Some(wait) = self.clear_again.map(|at| at.saturating_duration_since(now)).filter(|wait| !wait.is_zero()) {
            return Some(wait);
        }
        if let Err(e) = self.store.clear() {
            log::warn!("recovery: the copy of a saved map could not be deleted: {e}; trying again later");
            self.clear_again = Some(now + INTERVAL);
            return Some(INTERVAL);
        }
        self.written = None;
        self.clear_again = None;
        None
    }

    /// Writes the copy now, when it differs from the last: a recovered map, so it is never without one, and the end of
    /// a Windows session.
    pub fn write_now(&mut self, doc: &Document, drafts: Drafts<'_>, now: Instant) -> Result<(), String> {
        self.last_check = Some(now);
        let written = match drafts {
            Some(map) => self.write_if_changed(doc, &map()),
            None => self.write_if_changed(doc, &doc.map),
        };
        self.failing = written.is_err();
        written
    }

    /// Whether the last write failed: there is no copy of what is unsaved, or only an older one.
    pub fn is_failing(&self) -> bool {
        self.failing
    }

    /// `map` is `doc`'s, with what is typed over it.
    fn write_if_changed(&mut self, doc: &Document, map: &MindMap) -> Result<(), String> {
        let json = localmindmap_io::to_json(map).map_err(|e| e.to_string())?;
        if self.written.as_ref().is_some_and(|(path, disk, last)| *path == doc.path && *disk == doc.disk && *last == json) {
            return Ok(());
        }
        self.store.write_copy(map, doc.path.as_deref(), doc.disk, now_secs()).map_err(|e| e.to_string())?;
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

    /// The process is going away with unsaved work: the copy stays, and the next start offers it (the lock goes with
    /// the process).
    pub fn leave(self) {
        log::info!("recovery: the copy of the unsaved map stays for the next start");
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

    fn scratch(tag: &str) -> PathBuf {
        crate::scratch::folder(tag).join("recovery")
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
        assert_eq!(recovery.tick(&doc(false), None, now), Ok(None));
        assert_eq!(recovery.tick(&doc(false), None, now + INTERVAL * 3), Ok(None));
        assert!(!recovery.own_copy().exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_change_is_copied_at_once() {
        let root = scratch("dirty");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let mut map = doc(false);
        edit(&mut map, "first");
        assert_eq!(recovery.tick(&map, None, Instant::now()), Ok(Some(INTERVAL)));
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
        recovery.tick(&map, None, start).expect("tick");
        edit(&mut map, "two");
        let wait = recovery.tick(&map, None, start + Duration::from_secs(10)).expect("tick");
        assert_eq!(wait, Some(Duration::from_secs(20)), "the next look is when the interval ends");
        assert!(!std::fs::read_to_string(recovery.own_copy()).expect("copy").contains("two"), "not yet");
        recovery.tick(&map, None, start + INTERVAL).expect("tick");
        assert!(std::fs::read_to_string(recovery.own_copy()).expect("copy").contains("two"));

        // Nothing changed: the file is not touched again.
        let before = modified(&recovery);
        std::fs::remove_file(recovery.own_copy()).expect("remove to detect a rewrite");
        recovery.tick(&map, None, start + INTERVAL * 2).expect("tick");
        assert!(before.is_some());
        assert!(!recovery.own_copy().exists(), "an unchanged map is not written again");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What is typed in a field is a change like another, over a clean map too: copied, kept in step, and gone when it is
    /// given up. The document itself is not touched.
    #[test]
    fn what_is_typed_in_a_field_is_copied_until_it_is_given_up() {
        let root = scratch("drafts");
        let (mut recovery, _) = Recovery::start(root).expect("start");
        let (clean, start) = (doc(false), Instant::now());
        let typed = |words: &str| {
            let mut map = clean.map.clone();
            let id = map.root_id().map(str::to_string).unwrap_or_default();
            map.set_text(&id, words);
            move || map.clone()
        };
        let copy = |recovery: &Recovery| std::fs::read_to_string(recovery.own_copy()).unwrap_or_default();
        assert_eq!(recovery.tick(&clean, Some(&typed("half a")), start), Ok(Some(INTERVAL)));
        assert!(copy(&recovery).contains("half a"));
        assert_eq!(recovery.tick(&clean, Some(&typed("half a word")), start + INTERVAL), Ok(Some(INTERVAL)));
        assert!(copy(&recovery).contains("half a word"));
        assert_eq!(recovery.tick(&clean, None, start + INTERVAL), Ok(None));
        assert!(!recovery.own_copy().exists());
    }

    /// A copy that could not be deleted when the map was saved is tried again: left there, it would be offered as lost
    /// work at the next start.
    #[test]
    fn a_copy_that_could_not_be_deleted_is_deleted_later() {
        let root = scratch("clear-again");
        let (mut recovery, _) = Recovery::start(root).expect("start");
        let start = Instant::now();
        recovery.tick(&doc(true), None, start).expect("tick");
        // A folder with something in it, in the place of the copy: no system deletes it as a file.
        let copy = recovery.own_copy();
        std::fs::remove_file(&copy).expect("the copy");
        std::fs::create_dir_all(copy.join("in the way")).expect("a folder");
        assert_eq!(recovery.tick(&doc(false), None, start), Ok(Some(INTERVAL)));
        assert_eq!(recovery.tick(&doc(false), None, start + INTERVAL / 2), Ok(Some(INTERVAL / 2)), "not at every frame");
        std::fs::remove_dir_all(&copy).expect("the folder goes");
        std::fs::write(&copy, "the copy again").expect("a file");
        assert_eq!(recovery.tick(&doc(false), None, start + INTERVAL), Ok(None));
        assert!(!copy.exists());
    }

    /// The end of a Windows session: the copy is written at once, whatever the interval, and stays for the next start.
    #[test]
    fn a_copy_left_at_the_end_of_the_session_is_found_by_the_next_start() {
        let root = scratch("leave");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let (mut map, start) = (doc(false), Instant::now());
        edit(&mut map, "one");
        recovery.tick(&map, None, start).expect("tick");
        edit(&mut map, "two");
        recovery.write_now(&map, None, start).expect("written");
        recovery.leave();
        let (_, scan) = Recovery::start(root).expect("start");
        assert_eq!(scan.found.len(), 1);
        assert_eq!(scan.found[0].map, map.map);
    }

    #[test]
    fn saving_removes_the_copy() {
        let root = scratch("saved");
        let (mut recovery, _) = Recovery::start(root.clone()).expect("start");
        let mut map = doc(false);
        edit(&mut map, "work");
        recovery.tick(&map, None, Instant::now()).expect("tick");
        assert!(recovery.own_copy().exists());
        let target = root.join("saved.tmind");
        map.save(&target).expect("save");
        assert_eq!(recovery.tick(&map, None, Instant::now()), Ok(None));
        assert!(!recovery.own_copy().exists(), "a saved map has no copy");

        // Dirty again after the save: copied at once, with the file it now has.
        edit(&mut map, "more");
        recovery.tick(&map, None, Instant::now()).expect("tick");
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
        recovery.tick(&map, None, Instant::now()).expect("tick");
        recovery.close().expect("close");
        let left = crate::scratch::names_in(&root);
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
