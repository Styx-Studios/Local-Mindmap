//! Reading and writing the user's `.tmind` files.
//!
//! The format belongs to the user: it is the JSON the Electron LocalMind has been writing since
//! 0.1, and keeping it readable by both apps is the whole point of this crate. Two consequences:
//!
//! - a save writes a sibling file and renames it over the target, so an interrupted write leaves
//!   the previous file intact (the user's map is never half written);
//! - what this build does not understand is not thrown away: [`localmindmap_model`] carries unknown
//!   fields and writes them back, and this crate only decides layout of the bytes
//!   (`serde_json::to_string_pretty`, two spaces, no trailing newline: what the other app writes).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use std::path::{Path, PathBuf};

use localmindmap_model::MindMap;

pub mod held;

/// The extension of a mind map file, without the dot.
pub const EXTENSION: &str = "tmind";

/// The largest file that is read. A map is text a person typed; anything past this is not one, and
/// reading it would only stall the app.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Why a map could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file could not be read or written.
    Io(String),
    /// The bytes are not a mind map.
    Format(String),
    /// The file is larger than [`MAX_FILE_BYTES`].
    TooLarge,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(message) => write!(f, "{message}"),
            Error::Format(message) => write!(f, "{message}"),
            Error::TooLarge => write!(f, "the file is larger than {} MB", MAX_FILE_BYTES / (1024 * 1024)),
        }
    }
}

impl std::error::Error for Error {}

/// Parses a map from the text of a `.tmind`.
pub fn parse(text: &str) -> Result<MindMap, Error> {
    serde_json::from_str(text).map_err(|e| Error::Format(e.to_string()))
}

/// Reads a map from disk.
pub fn load(path: &Path) -> Result<MindMap, Error> {
    load_stamped(path).map(|(map, _)| map)
}

/// Reads a map from disk, with the [`Stamp`] of the bytes it was read from: what a later save
/// compares the file against ([`save_checked`]).
pub fn load_stamped(path: &Path) -> Result<(MindMap, Stamp), Error> {
    let size = std::fs::metadata(path).map_err(|e| Error::Io(e.to_string()))?.len();
    if size > MAX_FILE_BYTES {
        return Err(Error::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(|e| Error::Io(e.to_string()))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| Error::Format(e.to_string()))?;
    let map = parse(text)?;
    Ok((map, Stamp::of(&bytes)))
}

/// What a map file held when the app last read or wrote it: the length and a hash of its bytes.
///
/// A save compares the file against this before writing over it. The decision is by content, never
/// by the file's date: a sync client or a FAT volume puts dates on files that say nothing about
/// their content. The length only lets a different file be told apart without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub hash: u64,
}

impl Stamp {
    /// The stamp of `bytes`. The hash is FNV-1a (64 bits): stable across builds, so a stamp kept
    /// in a recovery copy still compares after an update, and an accidental match between two
    /// different files of the same length is about one in 2^64.
    pub fn of(bytes: &[u8]) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self { len: bytes.len() as u64, hash }
    }
}

/// The file on disk, against what the app last read or wrote there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disk {
    /// It holds what the app last read or wrote.
    Same,
    /// It holds something else: another program wrote it, or the app does not know what it held
    /// (no stamp).
    Changed,
    /// There is no file, and its folder is there: it was deleted or moved away.
    Gone,
}

/// Compares the file at `path` with `known`, the stamp of what the app last read or wrote there
/// (`None`: the app does not know, and a file that exists counts as changed). A file that cannot be
/// read, or whose folder is gone, is an error: the caller cannot tell, so it must not write over it
/// as if nothing happened.
pub fn disk_state(path: &Path, known: Option<Stamp>) -> Result<Disk, Error> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return gone_or_folder_missing(path, &e),
        Err(e) => return Err(Error::Io(e.to_string())),
    };
    let Some(known) = known else { return Ok(Disk::Changed) };
    if !meta.is_file() || meta.len() != known.len {
        return Ok(Disk::Changed);
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return gone_or_folder_missing(path, &e),
        Err(e) => return Err(Error::Io(e.to_string())),
    };
    Ok(if Stamp::of(&bytes) == known { Disk::Same } else { Disk::Changed })
}

/// A file that is not there: gone when its folder is, an error when the folder is gone too.
fn gone_or_folder_missing(path: &Path, error: &std::io::Error) -> Result<Disk, Error> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    if folder.is_dir() { Ok(Disk::Gone) } else { Err(Error::Io(error.to_string())) }
}

/// What [`save_checked`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The file held what the app last saw there, and now holds the map.
    Written(Stamp),
    /// The file was gone (deleted or moved away) and was written again with the map.
    Recreated(Stamp),
    /// The file changed on disk: nothing was written.
    Changed,
}

/// The bytes a save writes: pretty JSON, two spaces, exactly the shape the other app produces.
pub fn to_json(map: &MindMap) -> Result<String, Error> {
    serde_json::to_string_pretty(map).map_err(|e| Error::Format(e.to_string()))
}

/// Writes the map to `path` through a sibling file and a rename, whatever the file holds now.
pub fn save(map: &MindMap, path: &Path) -> Result<(), Error> {
    save_stamped(map, path).map(|_| ())
}

/// [`save`], returning the [`Stamp`] of what was written.
pub fn save_stamped(map: &MindMap, path: &Path) -> Result<Stamp, Error> {
    let text = to_json(map)?;
    save_text(&text, path)?;
    Ok(Stamp::of(text.as_bytes()))
}

/// Writes the map to `path` only if the file still holds what the app last read or wrote there
/// (`known`; see [`disk_state`]), or is gone. The new bytes go to the sibling file first and the
/// file is compared right before the rename, so the window in which another program's write can
/// still be replaced is the time between that read and the rename.
pub fn save_checked(map: &MindMap, path: &Path, known: Option<Stamp>) -> Result<Checked, Error> {
    let text = to_json(map)?;
    let temp = write_temp(text.as_bytes(), path)?;
    let state = match disk_state(path, known) {
        Ok(state) => state,
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            return Err(e);
        }
    };
    if state == Disk::Changed {
        let _ = std::fs::remove_file(&temp);
        return Ok(Checked::Changed);
    }
    commit(&temp, path)?;
    let stamp = Stamp::of(text.as_bytes());
    Ok(if state == Disk::Gone { Checked::Recreated(stamp) } else { Checked::Written(stamp) })
}

/// Writes `text` to `path` through a sibling file and a rename.
pub fn save_text(text: &str, path: &Path) -> Result<(), Error> {
    save_bytes(text.as_bytes(), path)
}

/// Writes `bytes` to `path` through a sibling file and a rename. Both a map and an export go through
/// here, so an interrupted write never leaves half a file.
pub fn save_bytes(bytes: &[u8], path: &Path) -> Result<(), Error> {
    let temp = write_temp(bytes, path)?;
    commit(&temp, path)
}

/// Writes `bytes` to the sibling file a save renames over `path`, and returns it. The bytes are on the disk before the
/// rename: with the new name in place and the contents still in the system's cache, a power cut would leave the
/// person's file empty.
fn write_temp(bytes: &[u8], path: &Path) -> Result<PathBuf, Error> {
    let temp = temp_sibling(path);
    let written = std::fs::File::create(&temp).and_then(|mut file| {
        std::io::Write::write_all(&mut file, bytes)?;
        sync(&file)
    });
    match written {
        Ok(()) => Ok(temp),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(Error::Io(e.to_string()))
        }
    }
}

/// Puts what was written to `file` on the disk. A file system without that (some network folders, and folders that a
/// program mounts) is no reason to refuse the save: the bytes are written, and only the care against a power cut is
/// missing. Any other error is an error: a full disk may show up only here.
pub fn sync(file: &std::fs::File) -> std::io::Result<()> {
    file.sync_all().or_else(|e| if has_no_sync(&e) { Ok(()) } else { Err(e) })
}

/// Whether the error says that the file system has no sync, not that the sync failed.
fn has_no_sync(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidInput, Unsupported};
    // Windows' own two ways to say it, which Rust gives no name to.
    const ERROR_INVALID_FUNCTION: i32 = 1;
    const ERROR_NOT_SUPPORTED: i32 = 50;
    matches!(error.kind(), Unsupported | InvalidInput)
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED)))
}

/// Renames the sibling file over `path`. `rename` replaces an existing file on both Windows
/// (MoveFileEx with MOVEFILE_REPLACE_EXISTING) and Unix, and it is the only step the user can
/// perceive either way. A file another program holds for a moment is waited for ([`held`]).
fn commit(temp: &Path, path: &Path) -> Result<(), Error> {
    match held::rename(temp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            // Waited for too: what holds the new file is often what stopped the rename. The error to tell is the rename's.
            let _ = held::remove_file(temp);
            Err(Error::Io(e.to_string()))
        }
    }
}

/// The temporary file a save writes before renaming it over the target: same directory (same
/// volume, so the rename is atomic) and a name no other instance will pick.
fn temp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_else(|| std::ffi::OsStr::new("map"));
    let mut temp = name.to_os_string();
    temp.push(format!(".{}.tmp", std::process::id()));
    path.with_file_name(temp)
}

/// The path a save dialog starts from: `<dir>/<title>.tmind`, with a title that is safe to write
/// on Windows and Linux.
pub fn suggested_name(title: &str) -> String {
    let cleaned: String = title.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { ' ' }).collect();
    let cleaned = cleaned.trim();
    let stem = if cleaned.is_empty() { "map" } else { cleaned };
    format!("{stem}.{EXTENSION}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use localmindmap_model::Side;

    fn sample() -> MindMap {
        let mut map = MindMap::new("Mapa", "Central");
        let root = map.root_id().map(str::to_string).unwrap_or_default();
        map.add_child(&root, "Ramo", Some(Side::Right));
        map.set_note(&root, Some("contexto".into()));
        map
    }

    /// Only "there is no such thing here" lets a save go on; a disk that is full or broken does not.
    #[test]
    fn only_a_missing_sync_is_forgiven() {
        use std::io::{Error, ErrorKind};
        assert!(has_no_sync(&ErrorKind::Unsupported.into()) && has_no_sync(&ErrorKind::InvalidInput.into()));
        for kind in [ErrorKind::StorageFull, ErrorKind::PermissionDenied, ErrorKind::Other, ErrorKind::TimedOut] {
            assert!(!has_no_sync(&kind.into()), "{kind:?}");
        }
        if cfg!(windows) {
            // Invalid function, not supported; then disk full, write fault, an I/O error of the device.
            assert!([1, 50].into_iter().all(|code| has_no_sync(&Error::from_raw_os_error(code))));
            assert!(![112, 29, 1117].into_iter().any(|code| has_no_sync(&Error::from_raw_os_error(code))));
        }
    }

    #[test]
    fn a_map_survives_a_round_trip() {
        let map = sample();
        let text = to_json(&map).expect("serialize");
        let back = parse(&text).expect("parse");
        assert_eq!(map, back);
    }

    /// The other app writes `parentId`, `createdAt`, `updatedAt` and `fontSize`: the file has to
    /// read with those exact names, not with Rust's snake_case.
    #[test]
    fn the_file_keys_are_camel_case() {
        let text = to_json(&sample()).expect("serialize");
        assert!(text.contains("\"parentId\""), "{text}");
        assert!(text.contains("\"createdAt\""), "{text}");
        assert!(text.contains("\"updatedAt\""), "{text}");
        assert!(!text.contains("parent_id"), "{text}");
    }

    /// Fields a newer build wrote are carried, not dropped: opening and saving a map must not be a
    /// lossy operation.
    #[test]
    fn unknown_fields_survive_a_round_trip() {
        let text = r#"{
          "id": "m1", "title": "t", "createdAt": 1, "updatedAt": 2,
          "nodes": [{ "id": "r", "text": "R", "parentId": null, "sticker": "star" }],
          "collaborators": ["ana"]
        }"#;
        let map = parse(text).expect("parse");
        let back = to_json(&map).expect("serialize");
        assert!(back.contains("\"sticker\": \"star\""), "{back}");
        assert!(back.contains("\"collaborators\""), "{back}");
    }

    /// A file with all the optional node fields absent opens: `collapsed`, `color`, `note`,
    /// `width`, `fontSize` and `side` are exactly that, optional.
    #[test]
    fn a_minimal_file_opens() {
        let text = r#"{"id":"m","title":"t","createdAt":0,"updatedAt":0,
                       "nodes":[{"id":"r","text":"R","parentId":null}]}"#;
        let map = parse(text).expect("parse");
        let root = map.root().expect("root");
        assert_eq!(root.text, "R");
        assert_eq!(root.collapsed, None);
        assert_eq!(root.side, None);
    }

    /// `side` is written exactly as the other app wrote it (`"left"`, `"up"`, .).
    #[test]
    fn the_side_is_written_in_lowercase() {
        let mut map = sample();
        let root = map.root_id().map(str::to_string).unwrap_or_default();
        map.add_child(&root, "Cima", Some(Side::Up));
        let text = to_json(&map).expect("serialize");
        assert!(text.contains("\"side\": \"up\""), "{text}");
    }

    /// A file that is not a map reports why instead of opening an empty canvas.
    #[test]
    fn a_broken_file_is_an_error() {
        assert!(matches!(parse("não é json"), Err(Error::Format(_))));
        assert!(matches!(parse("{\"nodes\": 3}"), Err(Error::Format(_))));
    }

    #[test]
    fn save_writes_and_replaces_the_file() {
        let dir = scratch("replace");
        let path = dir.join("mapa.tmind");
        let map = sample();
        save(&map, &path).expect("first save");
        let mut changed = map.clone();
        changed.title = Some("Outro".into());
        save(&changed, &path).expect("second save");
        let loaded = load(&path).expect("load");
        assert_eq!(loaded.title.as_deref(), Some("Outro"));
        // No temporary file is left behind on the happy path.
        let leftovers = temp_files(&dir);
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scratch folder of one test, removed when the test ends, also when it fails.
    pub(crate) struct Scratch(PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for Scratch {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Err(e) = std::fs::remove_dir_all(&self.0)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("left behind: {} ({e})", self.0.display());
            }
        }
    }

    /// One for each call, also of the same name in the same process: `cargo test` runs the tests of a program together.
    pub(crate) fn scratch(tag: &str) -> Scratch {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("localmindmap-io-{tag}-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Scratch(dir),
                // Left by an earlier run whose process had the same number.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{}: {e}", dir.display()),
            }
        }
    }

    #[test]
    fn every_scratch_folder_is_another_one() {
        let (one, other) = (scratch("twice"), scratch("twice"));
        assert!(one.is_dir() && other.is_dir() && one.0 != other.0);
    }

    /// The temporary files of a save. (Not a `MAPA.TMIND.tmp`, all in capitals: a security program may show one for an
    /// instant beside a file that is deleted.)
    fn temp_files(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.strip_suffix(".tmp").is_some_and(|name| name.contains(char::is_lowercase)))
            .collect()
    }

    /// The stamp of a load is the stamp of the bytes on disk, and a save's stamp is what it wrote.
    #[test]
    fn load_and_save_stamp_the_bytes_of_the_file() {
        let dir = scratch("stamp");
        let path = dir.join("mapa.tmind");
        let written = save_stamped(&sample(), &path).expect("save");
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!(written, Stamp::of(&bytes));
        let (_, read) = load_stamped(&path).expect("load");
        assert_eq!(read, written);
        assert_ne!(Stamp::of(b"abc"), Stamp::of(b"abd"), "one byte apart, two stamps");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The file holds what the app last saw there: the save writes.
    #[test]
    fn a_checked_save_writes_over_an_unchanged_file() {
        let dir = scratch("same");
        let path = dir.join("mapa.tmind");
        let known = save_stamped(&sample(), &path).expect("first save");
        let mut changed = sample();
        changed.title = Some("Outro".into());
        let outcome = save_checked(&changed, &path, Some(known)).expect("checked save");
        let loaded = load(&path).expect("load");
        assert_eq!(loaded.title.as_deref(), Some("Outro"));
        assert_eq!(outcome, Checked::Written(Stamp::of(&std::fs::read(&path).expect("read"))));
        assert!(temp_files(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another program wrote the file after the app read it: nothing is written, and the other
    /// program's bytes stay exactly as they are (same length too: the content decides).
    #[test]
    fn a_checked_save_does_not_write_over_a_file_changed_on_disk() {
        let dir = scratch("changed");
        let path = dir.join("mapa.tmind");
        let known = save_stamped(&sample(), &path).expect("first save");
        let mut theirs = std::fs::read(&path).expect("read");
        let last = theirs.len() - 2;
        theirs[last] = if theirs[last] == b' ' { b'\t' } else { b' ' };
        std::fs::write(&path, &theirs).expect("the other program writes");
        assert_eq!(disk_state(&path, Some(known)), Ok(Disk::Changed), "same length, other bytes");

        let mut mine = sample();
        mine.title = Some("Mine".into());
        assert_eq!(save_checked(&mine, &path, Some(known)), Ok(Checked::Changed));
        assert_eq!(std::fs::read(&path).expect("read"), theirs, "the other program's file was replaced");
        assert!(temp_files(&dir).is_empty(), "a refused save left its temporary file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file the app knows nothing about (no stamp) counts as changed: it is never written over
    /// unasked.
    #[test]
    fn a_file_without_a_stamp_counts_as_changed() {
        let dir = scratch("unknown");
        let path = dir.join("mapa.tmind");
        std::fs::write(&path, "{}").expect("write");
        assert_eq!(disk_state(&path, None), Ok(Disk::Changed));
        assert_eq!(save_checked(&sample(), &path, None), Ok(Checked::Changed));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "{}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file deleted or moved away while the map was open is written again, and the save says so.
    #[test]
    fn a_checked_save_writes_a_deleted_file_again() {
        let dir = scratch("gone");
        let path = dir.join("mapa.tmind");
        let known = save_stamped(&sample(), &path).expect("first save");
        std::fs::remove_file(&path).expect("deleted by another program");
        assert_eq!(disk_state(&path, Some(known)), Ok(Disk::Gone));
        let outcome = save_checked(&sample(), &path, Some(known)).expect("checked save");
        assert!(matches!(outcome, Checked::Recreated(_)), "{outcome:?}");
        assert!(load(&path).is_ok(), "the file is back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The folder is gone too: the app cannot tell what happened, so it is an error, not a save.
    #[test]
    fn a_checked_save_into_a_folder_that_is_gone_is_an_error() {
        let dir = scratch("folder");
        let path = dir.join("sub").join("mapa.tmind");
        std::fs::create_dir_all(dir.join("sub")).expect("sub");
        let known = save_stamped(&sample(), &path).expect("first save");
        std::fs::remove_dir_all(dir.join("sub")).expect("the folder goes");
        assert!(matches!(disk_state(&path, Some(known)), Err(Error::Io(_))));
        assert!(matches!(save_checked(&sample(), &path, Some(known)), Err(Error::Io(_))));
        assert!(!dir.join("sub").exists(), "the folder was created again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file without `createdAt` (or `updatedAt`, `id`, `title`) opens, and saving it back adds
    /// none of them: the app does not invent a date or a name the file never had.
    #[test]
    fn a_file_without_the_map_fields_opens_and_saves_without_them() {
        let text = r#"{"nodes":[{"id":"r","text":"R","parentId":null}]}"#;
        let map = parse(text).expect("a map without createdAt, updatedAt, id and title opens");
        assert_eq!((map.created_at, map.updated_at), (None, None));
        assert_eq!((map.id.as_deref(), map.title.as_deref()), (None, None));
        let back = to_json(&map).expect("serialize");
        let value: serde_json::Value = serde_json::from_str(&back).expect("json");
        let keys: Vec<&String> = value.as_object().expect("object").keys().collect();
        assert_eq!(keys, ["nodes"], "saving added a field the file did not have: {back}");
        assert_eq!(parse(&back).expect("parse"), map, "the round trip is exact");
    }

    /// An explicit `null` in the file comes back as `null`: the round trip loses no field.
    #[test]
    fn an_explicit_null_survives_a_round_trip() {
        let text = r#"{"id":"m","title":null,"createdAt":null,"nodes":[{"id":"r","text":"R","parentId":null}]}"#;
        let map = parse(text).expect("parse");
        let back: serde_json::Value = serde_json::from_str(&to_json(&map).expect("serialize")).expect("json");
        let original: serde_json::Value = serde_json::from_str(text).expect("json");
        assert_eq!(back, original, "the explicit nulls were dropped");
    }

    /// Each of the map's `id`, `title`, `createdAt` and `updatedAt` is optional on its own: a file
    /// without it opens, and saving it back adds nothing and keeps the others as they were.
    #[test]
    fn each_map_field_is_optional_on_its_own() {
        let full = r#"{"id":"m","title":"t","createdAt":1,"updatedAt":2,"nodes":[{"id":"r","text":"R","parentId":null}]}"#;
        let value: serde_json::Value = serde_json::from_str(full).expect("json");
        for missing in ["id", "title", "createdAt", "updatedAt"] {
            let mut cut = value.clone();
            cut.as_object_mut().expect("object").remove(missing);
            let text = serde_json::to_string(&cut).expect("json");
            let map = parse(&text).unwrap_or_else(|e| panic!("without {missing}: {e}"));
            let back: serde_json::Value = serde_json::from_str(&to_json(&map).expect("serialize")).expect("json");
            assert_eq!(back, cut, "without {missing}, the save is not the file");
        }
    }

    #[test]
    fn a_suggested_name_is_safe_on_both_platforms() {
        assert_eq!(suggested_name("Meu mapa"), "Meu mapa.tmind");
        assert_eq!(suggested_name("a/b:c*?"), "a b c.tmind");
        assert_eq!(suggested_name(""), "map.tmind");
    }
}
