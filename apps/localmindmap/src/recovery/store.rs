//! The recovery folder on disk.
//!
//! Every window that runs holds one *session*: a lock file `<id>.lock`, locked exclusively for as long
//! as the process lives, and, while its map has unsaved changes, a copy `<id>.recovery`. The operating
//! system drops the lock when the process ends, however it ends, so a copy whose lock can be taken
//! belongs to a window that is gone (a crash, a power cut, a killed process), and a copy whose lock is
//! held belongs to a window still running and is left alone. A process id alone would not do: ids are
//! reused, and a live process with the old id would hide a copy forever.
//!
//! The lock file is made under a name the scan does not take for a lock (`<id>.lock.new`), locked, and
//! only then renamed to `<id>.lock`, so no other window ever sees the lock of a running window unlocked.
//!
//! A copy is written to a temporary file with a unique name (`<id>.<n>.tmp`), synced to disk and
//! renamed over the previous copy, so a crash during the write leaves the previous copy whole. A crash
//! after the sync and before the rename leaves the newest copy in the temporary file: once its session
//! is gone, the scan reads it and, when it is newer than the copy (or there is no readable copy),
//! renames it over the copy and offers it. Only a temporary file that is not whole JSON (cut by the
//! crash) or that is older than a readable copy is deleted. The writes of a session are ordered by its
//! counter (`<n>`, which the copy keeps as `seq`), not by the clock; a copy from 1.6.11, without the
//! counter, is weighed by its time. A copy that cannot be read is renamed
//! aside (`<id>.recovery.unreadable`, or `.unreadable.<k>` when that name is taken: never over an
//! earlier one) and reported once, never deleted: it may still hold the user's work.
//!
//! A file that another program holds for a moment (an antivirus reading what was just written) is waited for
//! ([`localmindmap_io::held`]): refused at once, a good copy would be set aside as unreadable, and the copy or the lock
//! of a window that closed normally would stay behind.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use localmindmap_io::{Stamp, held};
use localmindmap_model::MindMap;
use serde::{Deserialize, Serialize};

/// The extension of a copy.
const COPY_EXT: &str = "recovery";
/// The extension of a session's lock file.
const LOCK_EXT: &str = "lock";
/// The extension of the temporary file a copy is written to: `<id>.<n>.tmp`.
const TEMP_EXT: &str = "tmp";
/// What a lock file is called until it is locked: `<id>.lock` + this.
const LOCK_NEW: &str = ".new";
/// A `<id>.lock.new` older than this, and not locked, was left by a window that died while it opened.
const LOCK_NEW_STALE: std::time::Duration = std::time::Duration::from_secs(60);
/// What an unreadable copy is renamed to: `<id>.recovery` + this (+ `.<k>` when the name is taken).
const UNREADABLE: &str = ".unreadable";
/// How many unreadable copies of one session are kept aside before the next one stays put.
const MAX_ASIDE: u32 = 100;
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
    /// The session's write counter, the `<n>` of the temporary file this copy was written to: what
    /// orders the writes of a session (the clock can go back). An addition to format 1: a reader that
    /// does not know it ignores it (1.6.11 has no `deny_unknown_fields`).
    seq: u64,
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
    /// Absent in a copy written by 1.6.11 or earlier.
    #[serde(default)]
    seq: Option<u64>,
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
        // Locked before it takes the name a scan looks for: a scan in between would take the lock,
        // see a gone session and delete the file. The lock lives on the open file, so it survives the
        // rename (Windows opens files shareable for delete, which a rename needs; on Unix `flock`
        // belongs to the file, not the name).
        let new = root.join(format!("{id}.{LOCK_EXT}{LOCK_NEW}"));
        let own = private_file(&new, true)?;
        let locked = own.try_lock().map_err(io::Error::other).and_then(|()| held::rename(&new, &root.join(format!("{id}.{LOCK_EXT}"))));
        if let Err(e) = locked {
            drop(own);
            remove_quietly(&new);
            return Err(e);
        }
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
        let mut temps: BTreeMap<String, Vec<(u64, PathBuf)>> = BTreeMap::new();
        let mut half_locks = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some(id) = name.strip_suffix(&format!(".{COPY_EXT}")).filter(|id| id_ok(id)) {
                copies.push(id.to_string());
            } else if let Some(id) = name.strip_suffix(&format!(".{LOCK_EXT}")).filter(|id| id_ok(id)) {
                locks.push(id.to_string());
            } else if let Some((id, n)) = temp_owner(name) {
                temps.entry(id.to_string()).or_default().push((n, entry.path()));
            } else if name.strip_suffix(&format!(".{LOCK_EXT}{LOCK_NEW}")).is_some_and(session_id) {
                half_locks.push(entry.path());
            }
        }
        // The temporary files first, while their session's lock is held: one may hold the newest
        // copy, which then takes the copy's place before the copies are read.
        let mut taken = BTreeMap::new();
        for (id, files) in temps {
            if id == self.id || self.held.contains_key(&id) {
                continue;
            }
            let Some(lock) = self.take_lock(&id) else { continue };
            if self.settle_temps(&id, files, &mut scan) && !copies.contains(&id) {
                copies.push(id.clone());
            }
            taken.insert(id, lock);
        }
        for id in copies {
            if id == self.id || self.held.contains_key(&id) {
                continue;
            }
            let Some(lock) = taken.remove(&id).or_else(|| self.take_lock(&id)) else { continue };
            let path = self.copy_path(&id);
            match read_copy(&path) {
                // Gone since the folder was listed (another window settled it).
                Err(Unread::Missing) => {}
                Ok(copy) => {
                    self.held.insert(id.clone(), lock);
                    let disk = copy.disk.map(|d| Stamp { len: d.len, hash: d.hash });
                    scan.found.push(Found { id, path: copy.path, disk, taken_at: copy.taken_at, map: copy.map });
                }
                Err(e) => {
                    if let Some(aside) = self.set_aside(&path, &e) {
                        drop(lock);
                        remove_quietly(&self.lock_path(&id));
                        scan.unreadable.push(aside);
                    } else {
                        // Left where it is, it is reported again at the next start: better than lost.
                        scan.unreadable.push(path);
                    }
                }
            }
        }
        // Sessions whose temporary files were all settled and that have no copy keep no lock file
        // (taking the lock created one when the session had none left).
        for (id, lock) in taken {
            drop(lock);
            if !self.copy_path(&id).exists() {
                remove_quietly(&self.lock_path(&id));
            }
        }
        // A window that died between making its lock file and renaming it leaves `<id>.lock.new`.
        // A window opening right now holds that file for an instant, locked or about to be: only an
        // old one that is free is removed.
        for path in half_locks {
            let old = fs::symlink_metadata(&path).ok().filter(fs::Metadata::is_file).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok());
            if !old.is_some_and(|age| age > LOCK_NEW_STALE) {
                continue;
            }
            let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else { continue };
            if file.try_lock().is_ok() {
                drop(file);
                remove_quietly(&path);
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

    /// Settles the temporary files of the gone session `id` (its lock is held): the newest whole one
    /// (the latest `<n>`) takes the copy's place when there is no readable copy or it was written after
    /// the copy (its `<n>` past the copy's `seq`; by `taken_at` for a copy without one); the whole ones
    /// older than the copy that stays are deleted;
    /// the ones cut by a crash are deleted. Returns whether a temporary file became the copy.
    fn settle_temps(&self, id: &str, files: Vec<(u64, PathBuf)>, scan: &mut Scan) -> bool {
        let mut whole = Vec::new();
        for (n, path) in files {
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                continue;
            }
            match read_copy(&path) {
                Ok(copy) => whole.push((n, copy.taken_at, path)),
                // Cut short by the crash: the copy before it is whole, nothing of the user's is lost.
                Err(Unread::Cut(_)) => remove_quietly(&path),
                // Whole but not one this version reads (another version, too large): not guessed at.
                Err(e) => log::warn!("recovery: {} could not be read ({e}); it is left where it is", path.display()),
            }
        }
        // The session's counter orders its writes; the clock may have gone back between two of them.
        whole.sort_by_key(|(n, _, _)| *n);
        let Some((newest, newest_at, newest_path)) = whole.pop() else { return false };
        let copy_path = self.copy_path(id);
        let promote = match read_copy(&copy_path) {
            Ok(copy) => match copy.seq {
                Some(seq) => newest > seq,
                // A copy from 1.6.11 or earlier has no counter: the clock is all there is.
                None => copy.taken_at <= newest_at,
            },
            Err(Unread::Missing) => true,
            Err(e) => {
                // The unreadable copy keeps what it always had: set aside and reported, never deleted.
                let Some(aside) = self.set_aside(&copy_path, &e) else { return false };
                scan.unreadable.push(aside);
                true
            }
        };
        if promote {
            if let Err(e) = held::rename(&newest_path, &copy_path) {
                log::warn!("recovery: {} could not take the copy's place: {e}", newest_path.display());
                return false;
            }
            sync_dir(&self.root);
        } else {
            whole.push((newest, newest_at, newest_path));
        }
        // What is left is older than the copy now in place.
        for (_, _, path) in whole {
            remove_quietly(&path);
        }
        promote
    }

    /// Renames the unreadable copy at `path` to `<path>.unreadable`; `None` when it stays put.
    fn set_aside(&self, path: &Path, why: &Unread) -> Option<PathBuf> {
        log::warn!("recovery: {} could not be read ({why}); it is kept aside", path.display());
        // `<copy>.unreadable`, or `<copy>.unreadable.<k>` when an earlier one holds that name: a copy
        // set aside before is never replaced.
        for k in 0..MAX_ASIDE {
            let mut aside = path.to_path_buf().into_os_string();
            aside.push(UNREADABLE);
            if k > 0 {
                aside.push(format!(".{k}"));
            }
            let aside = PathBuf::from(aside);
            match move_no_replace(path, &aside) {
                Ok(()) => return Some(aside),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    log::warn!("recovery: {} could not be renamed aside: {e}", path.display());
                    return None;
                }
            }
        }
        log::warn!("recovery: {} could not be renamed aside: {MAX_ASIDE} copies are set aside already", path.display());
        None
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
        static N: AtomicU64 = AtomicU64::new(0);
        let seq = N.fetch_add(1, Ordering::Relaxed);
        let copy = CopyOut { version: FORMAT, pid: std::process::id(), path, disk, taken_at, seq, map };
        let bytes = serde_json::to_vec(&copy).map_err(io::Error::other)?;
        let temp = self.root.join(format!("{}.{seq}.{TEMP_EXT}", self.id));
        let written = (|| {
            let mut file = private_file(&temp, true)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            held::rename(&temp, &self.copy_path(&self.id))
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

/// The shape of an id [`new_id`] makes: decimal process id, lowercase hex time, decimal counter.
fn session_id(id: &str) -> bool {
    let mut parts = id.split('-');
    let dec = |p: &str| !p.is_empty() && p.len() <= 20 && p.bytes().all(|b| b.is_ascii_digit());
    let hex = |p: &str| !p.is_empty() && p.len() <= 32 && p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let shape =
        matches!((parts.next(), parts.next(), parts.next(), parts.next()), (Some(pid), Some(time), Some(n), None) if dec(pid) && hex(time) && dec(n));
    shape && id_ok(id)
}

/// The session and the counter of a temporary copy, named `<id>.<n>.tmp` exactly as
/// [`Store::write_copy`] names it; `None` for any other name.
fn temp_owner(name: &str) -> Option<(&str, u64)> {
    let (id, n) = name.strip_suffix(&format!(".{TEMP_EXT}"))?.rsplit_once('.')?;
    let n = n.bytes().all(|b| b.is_ascii_digit()).then(|| n.parse().ok()).flatten()?;
    session_id(id).then_some((id, n))
}

/// Why a copy was not read.
#[derive(Debug)]
enum Unread {
    /// There is no file.
    Missing,
    /// The bytes are not whole JSON: a write cut short.
    Cut(String),
    /// Anything else: not a regular file, too large, another version, a map without a root, an
    /// error reading it.
    Other(String),
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unread::Missing => f.write_str("there is no file"),
            Unread::Cut(e) | Unread::Other(e) => f.write_str(e),
        }
    }
}

fn read_copy(path: &Path) -> Result<CopyIn, Unread> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Unread::Missing),
        Err(e) => return Err(Unread::Other(e.to_string())),
    };
    if !meta.is_file() {
        return Err(Unread::Other("not a regular file".into()));
    }
    if meta.len() > MAX_COPY_BYTES {
        return Err(Unread::Other("the copy is too large".into()));
    }
    let mut bytes = Vec::new();
    held::open(path).and_then(|f| f.take(MAX_COPY_BYTES + 1).read_to_end(&mut bytes)).map_err(|e| Unread::Other(e.to_string()))?;
    // Bytes, not text: a write cut inside a character is a cut write too, not a reading error.
    let copy: CopyIn = serde_json::from_slice(&bytes).map_err(|e| match e.classify() {
        serde_json::error::Category::Syntax | serde_json::error::Category::Eof => Unread::Cut(e.to_string()),
        serde_json::error::Category::Data | serde_json::error::Category::Io => Unread::Other(e.to_string()),
    })?;
    if copy.version != FORMAT {
        return Err(Unread::Other(format!("unknown copy version {}", copy.version)));
    }
    if copy.map.root().is_none() {
        return Err(Unread::Other("the map has no root".into()));
    }
    Ok(copy)
}

/// Moves `from` to `to`, failing with `AlreadyExists` when `to` exists (a rename replaces it). A hard
/// link refuses an existing name atomically; where the file system has none, the check comes first.
fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(from, to) {
        // The old name has to go too; when it cannot (another program holds the file without sharing
        // it for delete), the new name goes back, so the next start does not add one more.
        Ok(()) => held::remove_file(from).inspect_err(|_| {
            if let Err(e) = fs::remove_file(to) {
                log::warn!("recovery: {} could not be undone: {e}; the copy now has two names", to.display());
            }
        }),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if fs::symlink_metadata(to).is_ok() => Err(io::ErrorKind::AlreadyExists.into()),
        Err(_) => held::rename(from, to),
    }
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match held::remove_file(path) {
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
pub(crate) fn private_dir(path: &Path) -> io::Result<()> {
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
        crate::scratch::folder(tag).join("recovery")
    }

    fn map(title: &str) -> MindMap {
        MindMap::new(title, "Central")
    }

    fn names(root: &Path) -> Vec<String> {
        crate::scratch::names_in(root)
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

    /// An antivirus or an indexer opens the files of the session for a moment, right after they are written: the copy is
    /// replaced and the session closed all the same.
    #[cfg(windows)]
    #[test]
    fn a_file_held_for_a_moment_stops_neither_the_copy_nor_the_close() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_AND_WRITE: u32 = 1 | 2;
        let root = scratch("held");
        let store = Store::open(root.clone()).expect("open");
        store.write(&map("One"), None, 1).expect("write");
        // Well under the half second that a file is waited for.
        let hold = |path: PathBuf| {
            let held = File::options().read(true).share_mode(SHARE_READ_AND_WRITE).open(&path).expect("held");
            assert!(fs::remove_file(&path).is_err(), "the file is not held");
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(80));
                drop(held);
            })
        };
        let holder = hold(store.own_copy());
        store.write(&map("Two"), None, 2).expect("written over a copy that was held");
        holder.join().expect("the holder");
        let holder = hold(store.own_copy());
        store.close().expect("closed with a copy that was held");
        holder.join().expect("the holder");
        assert_eq!(names(&root), Vec::<String>::new());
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

    /// See `scratch::names_in`: the name another program gives for an instant to a file that is deleted is not a copy,
    /// a lock or a temporary file of this folder. (On Windows its id in capitals would open the same lock.)
    #[test]
    fn a_scan_leaves_the_names_of_another_program_alone() {
        let root = scratch("anothers");
        let mut store = Store::open(root.clone()).expect("open");
        let theirs = ["51052-18F4D73CA930F44C-64.RECOVERY.tmp", "64636-18F4D7411D0D3F20-21.11.TMP.tmp", "59432-18F4D784B8E28584-18.LOCK.tmp"];
        for name in theirs {
            fs::write(root.join(name), "theirs").expect("write");
        }
        let scan = store.scan();
        assert!(scan.found.is_empty() && scan.unreadable.is_empty(), "{scan:?}");
        for name in theirs {
            assert_eq!(fs::read_to_string(root.join(name)).expect("still there"), "theirs");
        }
        store.close().expect("close");
        let left: Vec<_> = fs::read_dir(&root).expect("list").flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), theirs.len(), "no lock was made for them: {left:?}");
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
        fs::write(root.join("77-1ab-0.0.tmp"), b"{").expect("temp");

        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "the copy itself is still offered");
        assert_eq!(scan.found[0].map.title(), "Before");
        assert!(!root.join(format!("{id}.3.tmp")).exists(), "{:?}", names(&root));
        assert!(!root.join("77-1ab-0.0.tmp").exists(), "{:?}", names(&root));
        assert!(!root.join("77-1ab-0.lock").exists(), "no lock file is left for a gone session: {:?}", names(&root));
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
        let lookalikes = [
            "notes.tmp",
            "123-abc.tmp",
            "123-abc.x.tmp",
            "123-abc.1a.tmp",
            "123 abc.1.tmp",
            "123-abc.1.tmp.bak",
            "123-abc..tmp",
            ".1.tmp",
            "notes.1.tmp",
            "backup.2.tmp",
            "123-abc.1.tmp",
            "12-ABC-0.1.tmp",
            "12-abc-0-1.1.tmp",
            "-abc-0.1.tmp",
        ];
        for name in lookalikes {
            fs::write(root.join(name), b"not ours").expect("write");
        }
        // A folder with the exact shape of the name is not a file this module wrote either.
        fs::create_dir_all(root.join("55-cd-0.2.tmp")).expect("dir");
        let mut store = Store::open(root.clone()).expect("open");
        store.scan();
        for name in lookalikes {
            assert!(root.join(name).exists(), "{name} was removed: {:?}", names(&root));
        }
        assert!(root.join("55-cd-0.2.tmp").is_dir());
        drop(store);
        let _ = fs::remove_dir_all(&root);
    }

    /// Turns the copy `store` just wrote into the temporary file `<id>.<n>.tmp`: what a crash after
    /// the temporary file was synced and before its rename leaves.
    /// The name is the one the write gave it: the counter the copy records (`seq`).
    fn as_temp(store: &Store) -> PathBuf {
        static FALLBACK: AtomicU64 = AtomicU64::new(0);
        let json: serde_json::Value = serde_json::from_slice(&fs::read(store.own_copy()).expect("read")).expect("json");
        let n = json["seq"].as_u64().unwrap_or_else(|| FALLBACK.fetch_add(1, Ordering::Relaxed));
        let temp = store.root.join(format!("{}.{n}.tmp", store.id));
        fs::rename(store.own_copy(), &temp).expect("rename");
        temp
    }

    #[test]
    fn a_complete_temporary_file_is_offered_when_it_is_the_only_copy() {
        let root = scratch("temp-only");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Only here"), None, 7).expect("write");
        let temp = as_temp(&crashed);
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "{:?}", names(&root));
        assert_eq!(scan.found[0].map.title(), "Only here");
        assert_eq!(scan.found[0].taken_at, 7);
        assert!(!temp.exists(), "promoted to the copy: {:?}", names(&root));
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_temporary_file_newer_than_the_copy_is_the_one_offered() {
        let root = scratch("temp-newer");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Copy"), None, 10).expect("write");
        let copy = fs::read(crashed.own_copy()).expect("read");
        crashed.write(&map("Middle"), None, 20).expect("write");
        as_temp(&crashed);
        crashed.write(&map("Newest"), None, 20).expect("write");
        as_temp(&crashed);
        fs::write(crashed.own_copy(), copy).expect("the copy before both");
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "{:?}", names(&root));
        assert_eq!(scan.found[0].map.title(), "Newest", "the last write wins");
        let left: Vec<String> = names(&root).into_iter().filter(|n| n.ends_with(".tmp")).collect();
        assert!(left.is_empty(), "the older complete temporary file goes: {left:?}");
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_last_write_wins_when_the_clock_went_back() {
        let root = scratch("temp-clock-back");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Before"), None, 50).expect("write");
        let copy = fs::read(crashed.own_copy()).expect("read");
        // The clock was set back between the two writes; the second one crashed before its rename.
        crashed.write(&map("Last"), None, 40).expect("write");
        let temp = as_temp(&crashed);
        fs::write(crashed.own_copy(), copy).expect("the copy before it");
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "{:?}", names(&root));
        assert_eq!(scan.found[0].map.title(), "Last");
        assert!(!temp.exists());
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_old_leftover_of_the_same_second_does_not_replace_the_copy() {
        let root = scratch("temp-same-second");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Old"), None, 7).expect("write");
        // A temporary file whose rename and removal both failed, and a later write in the same second.
        let temp = as_temp(&crashed);
        crashed.write(&map("New"), None, 7).expect("write");
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "{:?}", names(&root));
        assert_eq!(scan.found[0].map.title(), "New");
        assert!(!temp.exists(), "{:?}", names(&root));
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_written_without_a_counter_is_still_weighed_by_its_time() {
        let root = scratch("temp-no-seq");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Temp"), None, 9).expect("write");
        let temp = as_temp(&crashed);
        // A copy as 1.6.11 wrote it: no `seq`.
        let old = serde_json::json!({"version": 1, "pid": 1, "path": null, "takenAt": 8, "map": map("Copy of 1.6.11")});
        fs::write(crashed.own_copy(), old.to_string()).expect("write");
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "{:?}", names(&root));
        assert_eq!(scan.found[0].map.title(), "Temp", "later by the clock");
        assert!(!temp.exists());
        drop(fresh);
        // And the other way: a newer copy without a counter keeps its place.
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Older temp"), None, 3).expect("write");
        let temp = as_temp(&crashed);
        let old = serde_json::json!({"version": 1, "pid": 1, "path": null, "takenAt": 8, "map": map("Newer copy")});
        fs::write(crashed.own_copy(), old.to_string()).expect("write");
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let titles: Vec<String> = fresh.scan().found.iter().map(|f| f.map.title().to_string()).collect();
        assert!(titles.contains(&"Newer copy".to_string()), "{titles:?}");
        assert!(!temp.exists());
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    /// Another program (an antivirus) holds the unreadable copy open without sharing it for delete:
    /// it cannot be moved, and no start may pile up more names for it.
    #[cfg(windows)]
    #[test]
    fn a_copy_held_open_is_not_given_a_new_name_at_every_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch("unreadable-held");
        fs::create_dir_all(&root).expect("dir");
        let copy = root.join("123-abc.recovery");
        fs::write(&copy, b"{ held").expect("write");
        // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE.
        let holder = OpenOptions::new().read(true).share_mode(0x1 | 0x2).open(&copy).expect("hold");
        for _ in 0..2 {
            let scan = Store::open(root.clone()).expect("open").scan();
            assert_eq!(scan.unreadable.len(), 1, "still reported: {:?}", names(&root));
        }
        drop(holder);
        let aside: Vec<String> = names(&root).into_iter().filter(|n| n.contains(".unreadable")).collect();
        assert!(aside.len() <= 1, "{:?}", names(&root));
        assert_eq!(fs::read(&copy).ok().or_else(|| aside.first().and_then(|n| fs::read(root.join(n)).ok())).as_deref(), Some(&b"{ held"[..]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_set_aside_never_replaces_one_set_aside_before() {
        let root = scratch("unreadable-twice");
        fs::create_dir_all(&root).expect("dir");
        fs::write(root.join("123-abc.recovery.unreadable"), b"first").expect("write");
        fs::write(root.join("123-abc.recovery"), b"{ second").expect("write");
        let scan = Store::open(root.clone()).expect("open").scan();
        assert_eq!(fs::read(root.join("123-abc.recovery.unreadable")).expect("kept"), b"first");
        assert_eq!(scan.unreadable, vec![root.join("123-abc.recovery.unreadable.1")]);
        assert_eq!(fs::read(root.join("123-abc.recovery.unreadable.1")).expect("kept"), b"{ second");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_temporary_file_older_than_the_copy_goes_and_the_copy_is_offered() {
        let root = scratch("temp-older");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Older"), None, 1).expect("write");
        let temp = as_temp(&crashed);
        crashed.write(&map("Newer"), None, 5).expect("write");
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1);
        assert_eq!(scan.found[0].map.title(), "Newer");
        assert!(!temp.exists(), "{:?}", names(&root));
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_readable_temporary_file_beside_an_unreadable_copy_is_offered() {
        let root = scratch("temp-beside-unreadable");
        let crashed = Store::open(root.clone()).expect("open");
        crashed.write(&map("Readable"), None, 3).expect("write");
        let temp = as_temp(&crashed);
        fs::write(crashed.own_copy(), b"{ not json").expect("write");
        let copy = crashed.own_copy();
        drop(crashed);
        let mut fresh = Store::open(root.clone()).expect("open");
        let scan = fresh.scan();
        assert_eq!(scan.found.len(), 1, "{:?}", names(&root));
        assert_eq!(scan.found[0].map.title(), "Readable");
        let mut aside = copy.into_os_string();
        aside.push(".unreadable");
        let aside = PathBuf::from(aside);
        assert_eq!(scan.unreadable, vec![aside.clone()], "the unreadable copy is still set aside and reported");
        assert_eq!(fs::read(&aside).expect("kept"), b"{ not json");
        assert!(!temp.exists());
        drop(fresh);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_lock_is_in_place_and_held_as_soon_as_a_session_opens() {
        let root = scratch("lock-new");
        let store = Store::open(root.clone()).expect("open");
        assert_eq!(names(&root), vec![format!("{}.lock", store.id)], "no half-made lock is left");
        let other = Store::open(root.clone()).expect("open");
        assert!(other.take_lock(&store.id).is_none(), "the renamed lock file is still locked");
        drop((store, other));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_half_made_lock_is_tidied_only_when_it_is_old_and_free() {
        let root = scratch("lock-new-left");
        fs::create_dir_all(&root).expect("dir");
        let fresh = root.join("12-ab-0.lock.new");
        fs::write(&fresh, b"").expect("write");
        let old = root.join("13-cd-0.lock.new");
        let file = File::create(&old).expect("create");
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(600)).expect("age");
        drop(file);
        let lookalike = root.join("notes.lock.new");
        fs::write(&lookalike, b"").expect("write");
        let mut store = Store::open(root.clone()).expect("open");
        store.scan();
        assert!(fresh.exists(), "a session may be opening right now: {:?}", names(&root));
        assert!(!old.exists(), "{:?}", names(&root));
        assert!(lookalike.exists());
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
