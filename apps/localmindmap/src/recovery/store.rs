//! The recovery folder on disk.
//!
//! Every window that runs holds one *session*: a lock file `<id>.lock`, locked exclusively for as long
//! as the process lives, and, while its map has unsaved changes, a copy `<id>.recovery`. The operating
//! system drops the lock when the process ends, however it ends, so a copy whose lock can be taken
//! belongs to a window that is gone (a crash, a power cut, a killed process), and a copy whose lock is
//! held belongs to a window still running and is left alone. A process id alone would not do: ids are
//! reused, and a live process with the old id would hide a copy forever.
//!
//! A copy is written to a temporary file with a unique name, synced to disk and renamed over the
//! previous copy, so a crash during the write leaves the previous copy whole; the temporary file it
//! leaves (`<id>.<n>.tmp`) is removed by the next scan once its session is gone. A copy that cannot be
//! read is renamed aside (`<id>.recovery.unreadable`) and reported once, never deleted: it may still
//! hold the user's work.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use localmindmap_io::Stamp;
use localmindmap_model::MindMap;
use serde::{Deserialize, Serialize};

/// The extension of a copy.
const COPY_EXT: &str = "recovery";
/// The extension of a session's lock file.
const LOCK_EXT: &str = "lock";
/// The extension of the temporary file a copy is written to: `<id>.<n>.tmp`.
const TEMP_EXT: &str = "tmp";
/// What an unreadable copy is renamed to: `<id>.recovery` + this.
const UNREADABLE: &str = ".unreadable";
/// The version of the copy's JSON. A copy of another version is not guessed at: it is set aside.
const FORMAT: u32 = 1;
/// The largest copy that is read; a map past this is not one a person typed.
const MAX_COPY_BYTES: u64 = 80 * 1024 * 1024;

/// A copy as it is written.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CopyOut<'a> {
    version: u32,
    pid: u32,
    path: Option<&'a Path>,
    /// What `path` held when the window last read or wrote it, so a save after the recovery still
    /// checks the file against it (`Document::disk`). Left out when the window did not know.
    #[serde(skip_serializing_if = "Option::is_none")]
    disk: Option<DiskStamp>,
    taken_at: u64,
    map: &'a MindMap,
}

/// A [`Stamp`] as a copy keeps it.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct DiskStamp {
    len: u64,
    hash: u64,
}

/// A copy as it is read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CopyIn {
    version: u32,
    path: Option<PathBuf>,
    /// Absent in a copy written before the field existed (or by a window that did not know).
    #[serde(default)]
    disk: Option<DiskStamp>,
    taken_at: u64,
    map: MindMap,
}

/// A copy left by a window that is gone.
#[derive(Clone, Debug)]
pub struct Found {
    /// The session that wrote it.
    pub id: String,
    /// The file the map came from, `None` for a map that was never saved.
    pub path: Option<PathBuf>,
    /// What that file held when the crashed window last read or wrote it (`None`: not known).
    pub disk: Option<Stamp>,
    /// When it was taken, in seconds since the Unix epoch.
    pub taken_at: u64,
    pub map: MindMap,
}

/// What a scan of the folder found.
#[derive(Debug, Default)]
pub struct Scan {
    /// Copies of windows that are gone, oldest first.
    pub found: Vec<Found>,
    /// Copies that could not be read, under the name they were moved to.
    pub unreadable: Vec<PathBuf>,
}

/// This process's session in the recovery folder.
pub struct Store {
    root: PathBuf,
    id: String,
    /// The lock that tells other windows this session is alive. Held, never read.
    _own: File,
    /// The locks of the copies found by [`Store::scan`] and not settled yet, so a second window
    /// started at the same time does not offer the same copy.
    held: BTreeMap<String, File>,
}

impl Store {
    /// Opens a new session in `root` (created when missing).
    pub fn open(root: PathBuf) -> io::Result<Self> {
        private_dir(&root)?;
        let id = new_id();
        let own = private_file(&root.join(format!("{id}.{LOCK_EXT}")), true)?;
        own.try_lock().map_err(io::Error::other)?;
        Ok(Self { root, id, _own: own, held: BTreeMap::new() })
    }

    fn copy_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.{COPY_EXT}"))
    }

    fn lock_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.{LOCK_EXT}"))
    }

    /// This session's copy, written or not.
    #[cfg(test)]
    pub fn own_copy(&self) -> PathBuf {
        self.copy_path(&self.id)
    }

    /// The copies of the sessions that are gone. Copies of running windows are skipped; unreadable
    /// copies are set aside and listed; lock files left without a copy, and temporary files of
    /// sessions that are gone, are removed.
    pub fn scan(&mut self) -> Scan {
        let mut scan = Scan::default();
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) => {
                log::warn!("recovery: {} could not be listed: {e}", self.root.display());
                return scan;
            }
        };
        let mut copies = Vec::new();
        let mut locks = Vec::new();
        let mut temps = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some(id) = name.strip_suffix(&format!(".{COPY_EXT}")).filter(|id| id_ok(id)) {
                copies.push(id.to_string());
            } else if let Some(id) = name.strip_suffix(&format!(".{LOCK_EXT}")).filter(|id| id_ok(id)) {
                locks.push(id.to_string());
            } else if let Some(id) = temp_owner(name) {
                temps.push((id.to_string(), entry.path()));
            }
        }
        for id in copies {
            if id == self.id || self.held.contains_key(&id) {
                continue;
            }
            let Some(lock) = self.take_lock(&id) else { continue };
            let path = self.copy_path(&id);
            match read_copy(&path) {
                Ok(copy) => {
                    self.held.insert(id.clone(), lock);
                    let disk = copy.disk.map(|d| Stamp { len: d.len, hash: d.hash });
                    scan.found.push(Found { id, path: copy.path, disk, taken_at: copy.taken_at, map: copy.map });
                }
                Err(e) => {
                    log::warn!("recovery: {} could not be read ({e}); it is kept aside", path.display());
                    let mut aside = path.clone().into_os_string();
                    aside.push(UNREADABLE);
                    let aside = PathBuf::from(aside);
                    match fs::rename(&path, &aside) {
                        Ok(()) => {
                            drop(lock);
                            remove_quietly(&self.lock_path(&id));
                            scan.unreadable.push(aside);
                        }
                        // Left where it is, it is reported again at the next start: better than lost.
                        Err(e) => {
                            log::warn!("recovery: {} could not be renamed aside: {e}", path.display());
                            scan.unreadable.push(path);
                        }
                    }
                }
            }
        }
        // A crash between writing the temporary file and renaming it over the copy leaves the
        // temporary file behind; the copy before it is whole, so the temporary one only takes room.
        // It is removed once its session is known to be gone: its lock is one this window holds (a
        // copy it found) or one it can take. A running window's write in progress is never touched.
        for (id, path) in temps {
            if id == self.id || !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                continue;
            }
            if self.held.contains_key(&id) {
                remove_quietly(&path);
                continue;
            }
            let Some(lock) = self.take_lock(&id) else { continue };
            remove_quietly(&path);
            drop(lock);
            // Taking the lock creates its file when the session had none left; a session without a
            // copy keeps no lock file (the same tidying as below).
            if !self.copy_path(&id).exists() {
                remove_quietly(&self.lock_path(&id));
            }
        }
        // A session that ended with nothing unsaved (or crashed before its first copy) leaves its
        // lock file behind; take it, then remove it.
        for id in locks {
            if id == self.id || self.held.contains_key(&id) || self.copy_path(&id).exists() {
                continue;
            }
            if let Some(lock) = self.take_lock(&id) {
                drop(lock);
                remove_quietly(&self.lock_path(&id));
            }
        }
        scan.found.sort_by_key(|f| f.taken_at);
        scan
    }

    /// The lock of session `id`, when its window is gone; `None` while it runs (or the lock cannot
    /// be taken at all, which is treated the same way: the copy is not touched).
    fn take_lock(&self, id: &str) -> Option<File> {
        let path = self.lock_path(id);
        let file = match private_file(&path, false) {
            Ok(file) => file,
            Err(e) => {
                log::warn!("recovery: {} could not be opened: {e}", path.display());
                return None;
            }
        };
        match file.try_lock() {
            Ok(()) => Some(file),
            Err(fs::TryLockError::WouldBlock) => None,
            Err(fs::TryLockError::Error(e)) => {
                log::warn!("recovery: {} could not be locked: {e}", path.display());
                None
            }
        }
    }

    /// Writes this session's copy of `map` without a disk stamp (the tests' shorthand).
    #[cfg(test)]
    pub fn write(&self, map: &MindMap, path: Option<&Path>, taken_at: u64) -> io::Result<()> {
        self.write_copy(map, path, None, taken_at)
    }

    /// Writes this session's copy of `map` (from `path`, which held `disk`): a temporary file,
    /// synced, renamed over the last copy.
    pub fn write_copy(&self, map: &MindMap, path: Option<&Path>, disk: Option<Stamp>, taken_at: u64) -> io::Result<()> {
        let disk = disk.map(|d| DiskStamp { len: d.len, hash: d.hash });
        let copy = CopyOut { version: FORMAT, pid: std::process::id(), path, disk, taken_at, map };
        let bytes = serde_json::to_vec(&copy).map_err(io::Error::other)?;
        static N: AtomicU64 = AtomicU64::new(0);
        let temp = self.root.join(format!("{}.{}.{TEMP_EXT}", self.id, N.fetch_add(1, Ordering::Relaxed)));
        let written = (|| {
            let mut file = private_file(&temp, true)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, self.copy_path(&self.id))
        })();
        if written.is_err() {
            remove_quietly(&temp);
        } else {
            sync_dir(&self.root);
        }
        written
    }

    /// Removes this session's copy (the map was saved, or replaced by a clean one).
    pub fn clear(&self) -> io::Result<()> {
        remove_if_there(&self.copy_path(&self.id))
    }

    /// Deletes a copy [`Store::scan`] found (recovered or discarded) and its lock file.
    pub fn discard(&mut self, id: &str) -> io::Result<()> {
        if !self.held.contains_key(id) {
            return Err(io::Error::other("not a copy this window found"));
        }
        remove_if_there(&self.copy_path(id))?;
        self.held.remove(id);
        remove_quietly(&self.lock_path(id));
        Ok(())
    }

    /// Lets go of a copy [`Store::scan`] found without deleting it: it is offered again at the next
    /// start.
    pub fn release(&mut self, id: &str) {
        self.held.remove(id);
    }

    /// Ends the session of a window that closed normally: its copy and its lock file go.
    pub fn close(self) -> io::Result<()> {
        let copy = remove_if_there(&self.copy_path(&self.id));
        let lock = self.lock_path(&self.id);
        drop(self);
        remove_if_there(&lock)?;
        copy
    }
}

/// A session id: the process id, the start time and a counter (for two sessions of one process, as
/// the tests open), which no other session shares.
fn new_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    format!("{}-{nanos:x}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// Only names this module writes are touched.
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The session of a temporary copy, named `<id>.<n>.tmp` exactly as [`Store::write_copy`] names it;
/// `None` for any other name.
fn temp_owner(name: &str) -> Option<&str> {
    let (id, n) = name.strip_suffix(&format!(".{TEMP_EXT}"))?.rsplit_once('.')?;
    let counter = !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_digit());
    (counter && id_ok(id)).then_some(id)
}

fn read_copy(path: &Path) -> Result<CopyIn, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() > MAX_COPY_BYTES {
        return Err("the copy is too large".into());
    }
    let mut text = String::new();
    File::open(path).and_then(|f| f.take(MAX_COPY_BYTES + 1).read_to_string(&mut text)).map_err(|e| e.to_string())?;
    let copy: CopyIn = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if copy.version != FORMAT {
        return Err(format!("unknown copy version {}", copy.version));
    }
    if copy.map.root().is_none() {
        return Err("the map has no root".into());
    }
    Ok(copy)
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn remove_quietly(path: &Path) {
    if let Err(e) = remove_if_there(path) {
        log::warn!("recovery: {} could not be removed: {e}", path.display());
    }
}

/// The folder, readable by its owner only on Unix (the copies hold the user's maps).
fn private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn private_file(path: &Path, new: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    if new {
        options.create_new(true);
    } else {
        options.create(true).truncate(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// On Unix the rename is durable only once the folder is synced; Windows has no such step.
fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Err(e) = File::open(path).and_then(|dir| dir.sync_all()) {
        log::warn!("recovery: {} could not be synced: {e}", path.display());
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn scratch(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("localmindmap-recovery-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn map(title: &str) -> MindMap {
        MindMap::new(title, "Central")
    }

    fn names(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(root).expect("list").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_copy_survives_a_crash_and_a_fresh_session_finds_it() {
        let root = scratch("crash");
        let crashed = Store::open(root.clone()).expect("open");
        let original = PathBuf::from("C:/maps/plan.tmind");
        crashed.write(&map("Plan"), Some(&original), 1_700_000_000).expect("write");
        // Dropping without `close` is what a crash leaves: the process (and its lock) is gone.
        drop(crashed);

        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert!(scan.unreadable.is_empty());
        assert_eq!(scan.found.len(), 1);
        let found = &scan.found[0];
        assert_eq!(found.map.title(), "Plan");
        assert_eq!(found.path.as_deref(), Some(original.as_path()));
        assert_eq!(found.taken_at, 1_700_000_000);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_untitled_map_is_recovered_without_a_path() {
        let root = scratch("untitled");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Draft"), None, 5).expect("write");
        drop(crashed);
        let found = Store::open(root.clone()).expect("open").scan().found;
        assert_eq!(found.len(), 1);
        assert!(found[0].path.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_copy_of_a_running_window_is_left_alone() {
        let root = scratch("live");
        let live = Store::open(root.clone()).expect("open");
        live.write(&map("Live"), None, 1).expect("write");
        let mut other = Store::open(root.clone()).expect("open");
        let scan = other.scan();
        assert!(scan.found.is_empty(), "a running window's copy is not offered");
        assert!(scan.unreadable.is_empty());
        assert!(live.own_copy().exists(), "and it is not touched");
        drop(live);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_windows_starting_together_do_not_both_offer_a_copy() {
        let root = scratch("twice");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Once"), None, 1).expect("write");
        drop(crashed);
        let mut first = Store::open(root.clone()).expect("open");
        let mut second = Store::open(root.clone()).expect("open");
        assert_eq!(first.scan().found.len(), 1);
        assert!(second.scan().found.is_empty(), "the first window holds the copy while it asks");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unreadable_copy_is_set_aside_reported_once_and_never_deleted() {
        let root = scratch("corrupt");
        fs::create_dir_all(&root).expect("dir");
        fs::write(root.join("123-abc.recovery"), b"{ not json").expect("write");
        let mut store = Store::open(root.clone()).expect("open");
        let scan = store.scan();
        assert!(scan.found.is_empty());
        assert_eq!(scan.unreadable, vec![root.join("123-abc.recovery.unreadable")]);
        assert_eq!(fs::read(root.join("123-abc.recovery.unreadable")).expect("kept"), b"{ not json");
        assert!(!root.join("123-abc.recovery").exists());

        let again = Store::open(root.clone()).expect("open").scan();
        assert!(again.unreadable.is_empty(), "reported once");
        assert!(root.join("123-abc.recovery.unreadable").exists(), "still on disk");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_of_another_version_is_set_aside_too() {
        let root = scratch("version");
        fs::create_dir_all(&root).expect("dir");
        let text = serde_json::json!({"version": 99, "path": null, "takenAt": 1, "map": map("X")}).to_string();
        fs::write(root.join("9-f.recovery"), text).expect("write");
        let scan = Store::open(root.clone()).expect("open").scan();
        assert!(scan.found.is_empty());
        assert_eq!(scan.unreadable.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn writing_replaces_the_copy_and_leaves_no_temporary_file() {
        let root = scratch("write");
        let store = Store::open(root.clone()).expect("open");
        store.write(&map("One"), None, 1).expect("write");
        store.write(&map("Two"), None, 2).expect("write");
        let copies: Vec<String> = names(&root).into_iter().filter(|n| !n.ends_with(".lock")).collect();
        assert_eq!(copies.len(), 1, "{copies:?}");
        let text = fs::read_to_string(store.own_copy()).expect("read");
        assert!(text.contains("\"Two\""), "{text}");
        drop(store);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discarding_a_found_copy_deletes_it_and_its_lock() {
        let root = scratch("discard");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Gone"), None, 1).expect("write");
        drop(crashed);
        let mut store = Store::open(root.clone()).expect("open");
        let id = store.scan().found[0].id.clone();
        store.discard(&id).expect("discard");
        assert!(!root.join(format!("{id}.recovery")).exists());
        assert!(!root.join(format!("{id}.lock")).exists());
        assert!(store.discard("not-mine").is_err(), "only a copy this window found is deleted");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_released_copy_is_offered_again_later() {
        let root = scratch("release");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Later"), None, 1).expect("write");
        drop(crashed);
        let mut store = Store::open(root.clone()).expect("open");
        let id = store.scan().found[0].id.clone();
        store.release(&id);
        drop(store);
        assert_eq!(Store::open(root.clone()).expect("open").scan().found.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn closing_normally_leaves_nothing_behind() {
        let root = scratch("close");
        let store = Store::open(root.clone()).expect("open");
        store.write(&map("Bye"), None, 1).expect("write");
        store.close().expect("close");
        assert!(names(&root).is_empty(), "{:?}", names(&root));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clearing_removes_only_this_windows_copy() {
        let root = scratch("clear");
        let other = Store::open(root.clone()).expect("open");
        other.write(&map("Other"), None, 1).expect("write");
        let store = Store::open(root.clone()).expect("open");
        store.write(&map("Mine"), None, 1).expect("write");
        store.clear().expect("clear");
        assert!(!store.own_copy().exists());
        assert!(other.own_copy().exists());
        store.clear().expect("clearing twice is fine");
        drop((store, other));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_temporary_file_left_by_a_crash_mid_write_is_removed() {
        let root = scratch("orphan-temp");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Before"), None, 1).expect("write");
        let id = crashed.id.clone();
        // What a crash between the write of the temporary file and its rename leaves.
        fs::write(root.join(format!("{id}.3.tmp")), b"{ half a copy").expect("temp");
        drop(crashed);
        // A session whose lock file is gone too (its copy was settled, the temporary file was not).
        fs::write(root.join("77-ab.0.tmp"), b"{").expect("temp");

        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "the copy itself is still offered");
        assert!(!root.join(format!("{id}.3.tmp")).exists(), "{:?}", names(&root));
        assert!(!root.join("77-ab.0.tmp").exists(), "{:?}", names(&root));
        assert!(!root.join("77-ab.lock").exists(), "no lock file is left for a gone session: {:?}", names(&root));
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_temporary_file_of_a_running_window_is_left_alone() {
        let root = scratch("live-temp");
        let live = Store::open(root.clone()).expect("open");
        let theirs = root.join(format!("{}.5.tmp", live.id));
        fs::write(&theirs, b"{ being written").expect("temp");
        let mut other = Store::open(root.clone()).expect("open");
        let mine = root.join(format!("{}.0.tmp", other.id));
        fs::write(&mine, b"{ being written").expect("temp");
        other.scan();
        assert!(theirs.exists(), "another running window's write in progress: {:?}", names(&root));
        assert!(mine.exists(), "this window's own write in progress: {:?}", names(&root));
        drop((live, other));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn files_that_only_look_like_a_temporary_copy_are_left_alone() {
        let root = scratch("lookalike-temp");
        fs::create_dir_all(&root).expect("dir");
        let lookalikes =
            ["notes.tmp", "123-abc.tmp", "123-abc.x.tmp", "123-abc.1a.tmp", "123 abc.1.tmp", "123-abc.1.tmp.bak", "123-abc..tmp", ".1.tmp"];
        for name in lookalikes {
            fs::write(root.join(name), b"not ours").expect("write");
        }
        // A folder with the exact shape of the name is not a file this module wrote either.
        fs::create_dir_all(root.join("55-cd.2.tmp")).expect("dir");
        let mut store = Store::open(root.clone()).expect("open");
        store.scan();
        for name in lookalikes {
            assert!(root.join(name).exists(), "{name} was removed: {:?}", names(&root));
        }
        assert!(root.join("55-cd.2.tmp").is_dir());
        drop(store);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stale_lock_without_a_copy_is_tidied() {
        let root = scratch("stale");
        let clean = Store::open(root.clone()).expect("open");
        drop(clean);
        let mut store = Store::open(root.clone()).expect("open");
        assert!(store.scan().found.is_empty());
        assert_eq!(names(&root).len(), 1, "only this window's lock: {:?}", names(&root));
        let _ = fs::remove_dir_all(&root);
    }
}
