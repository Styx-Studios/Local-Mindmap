//! The open map: its nodes, where it came from, whether it has unsaved changes, and what its file held
//! when this window last read or wrote it.

use std::path::{Path, PathBuf};

use localmindmap_io as map_io;
use localmindmap_model::MindMap;

/// One open map.
pub struct Document {
    pub map: MindMap,
    /// The file it came from, `None` until it is saved somewhere.
    pub path: Option<PathBuf>,
    /// Edits since the last save.
    pub dirty: bool,
    /// What `path` held when this window last read or wrote it: a save to `path` checks the file
    /// against it first ([`Document::save_checked`]). `None` for a map never saved, and for a
    /// recovered map whose copy did not keep it (then a file that exists counts as changed).
    pub disk: Option<map_io::Stamp>,
}

/// What [`Document::save_checked`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// The file held what this window last saw there; it now holds the map.
    Written,
    /// The file had been deleted or moved away; it was written again.
    Recreated,
    /// Another program changed the file: nothing was written, the map is as it was.
    Changed,
}

impl Document {
    /// A new, empty map.
    pub fn untitled(title: &str, root_text: &str) -> Self {
        Self { map: MindMap::new(title, root_text), path: None, dirty: false, disk: None }
    }

    /// Reads a map from disk. The path becomes the document's own only when the read worked.
    pub fn open(path: &Path) -> Result<Self, map_io::Error> {
        let (map, stamp) = map_io::load_stamped(path)?;
        Ok(Self { map, path: Some(path.to_path_buf()), dirty: false, disk: Some(stamp) })
    }

    /// Writes the map to `path`, which becomes the document's file, whatever the file holds now: the
    /// person chose that file (Save As) or chose to write over it (Overwrite).
    pub fn save(&mut self, path: &Path) -> Result<(), map_io::Error> {
        let stamp = map_io::save_stamped(&self.map, path)?;
        self.written(path, stamp);
        Ok(())
    }

    /// Writes the map to `path`, its own file, only when the file still holds what this window last
    /// read or wrote there, or is gone. A file another program changed is left as it is.
    pub fn save_checked(&mut self, path: &Path) -> Result<Saved, map_io::Error> {
        match map_io::save_checked(&self.map, path, self.disk)? {
            map_io::Checked::Written(stamp) => {
                self.written(path, stamp);
                Ok(Saved::Written)
            }
            map_io::Checked::Recreated(stamp) => {
                self.written(path, stamp);
                Ok(Saved::Recreated)
            }
            map_io::Checked::Changed => Ok(Saved::Changed),
        }
    }

    fn written(&mut self, path: &Path, stamp: map_io::Stamp) {
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        self.disk = Some(stamp);
    }

    /// Whether `path` is this map's own file (the one a plain Save checks before writing), however
    /// it is written: see [`same_file`].
    pub fn is_own_file(&self, path: &Path) -> bool {
        self.path.as_deref().is_some_and(|own| same_file(own, path))
    }

    /// The file name, or `untitled` for a map that was never saved.
    pub fn file_label(&self, untitled: &str) -> String {
        self.path.as_ref().and_then(|p| p.file_name()).map_or_else(|| untitled.to_string(), |name| name.to_string_lossy().into_owned())
    }

    /// The root's id, which is what a fresh selection points at.
    pub fn root_id(&self) -> Option<String> {
        self.map.root_id().map(str::to_string)
    }
}

/// Whether `a` and `b` name the same file, by what they resolve to rather than how they are written:
/// letter case (on Windows, where it does not tell files apart), `.`/`..`, a relative path, the `\\?\`
/// prefix, a link. A file that does not exist is told by its resolved folder and its name. When even
/// the folder cannot be resolved, the paths are compared as written.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (identity(a), identity(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// The resolved form of `path` that [`same_file`] compares.
fn identity(path: &Path) -> Option<String> {
    let full = match std::fs::canonicalize(path) {
        Ok(full) => full,
        Err(_) => {
            let name = path.file_name()?;
            let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
            std::fs::canonicalize(folder).ok()?.join(name)
        }
    };
    let text = full.to_string_lossy().into_owned();
    Some(if cfg!(windows) { text.to_lowercase() } else { text })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("localmindmap-doc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn a_new_map_is_untitled_and_clean() {
        let doc = Document::untitled("Novo mapa", "Central");
        assert!(doc.path.is_none());
        assert!(!doc.dirty);
        assert_eq!(doc.file_label("Sem título"), "Sem título");
        assert_eq!(doc.root_id(), doc.map.root_id().map(str::to_string));
    }

    #[test]
    fn opening_and_saving_round_trips_through_the_file() {
        let dir = scratch("roundtrip");
        let path = dir.join("mapa.tmind");
        let mut doc = Document::untitled("Mapa", "Central");
        doc.save(&path).expect("save");
        assert!(!doc.dirty);
        assert_eq!(doc.file_label("x"), "mapa.tmind");

        let opened = Document::open(&path).expect("open");
        assert_eq!(opened.map.title(), "Mapa");
        assert!(opened.is_own_file(&path));
        assert_eq!(opened.path.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Open, then another program writes the file: the checked save leaves it alone and the map stays
    /// unsaved. A plain save (Overwrite) writes, and the next checked save goes through again.
    #[test]
    fn a_checked_save_leaves_a_file_another_program_changed() {
        let dir = scratch("changed");
        let path = dir.join("mapa.tmind");
        Document::untitled("Mapa", "Central").save(&path).expect("save");
        let mut doc = Document::open(&path).expect("open");
        assert!(doc.disk.is_some(), "the open remembers what the file held");
        doc.map.title = Some("Mine".into());
        doc.dirty = true;
        std::fs::write(&path, "theirs").expect("another program writes");

        assert_eq!(doc.save_checked(&path), Ok(Saved::Changed));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "theirs");
        assert!(doc.dirty, "nothing was saved");

        doc.save(&path).expect("overwrite");
        assert!(!doc.dirty);
        doc.dirty = true;
        assert_eq!(doc.save_checked(&path), Ok(Saved::Written), "after the overwrite, the file is the map's again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_checked_save_writes_a_deleted_file_again() {
        let dir = scratch("gone");
        let path = dir.join("mapa.tmind");
        Document::untitled("Mapa", "Central").save(&path).expect("save");
        let mut doc = Document::open(&path).expect("open");
        std::fs::remove_file(&path).expect("deleted");
        assert_eq!(doc.save_checked(&path), Ok(Saved::Recreated));
        assert!(Document::open(&path).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The map's own file is told by what it is, not by how its path is written.
    #[test]
    fn the_own_file_is_the_same_file_whatever_the_spelling() {
        let dir = scratch("spelling");
        let path = dir.join("mapa.tmind");
        Document::untitled("Mapa", "Central").save(&path).expect("save");
        let doc = Document::open(&path).expect("open");
        assert!(doc.is_own_file(&dir.join(".").join("mapa.tmind")));
        std::fs::create_dir_all(dir.join("sub")).expect("sub");
        assert!(doc.is_own_file(&dir.join("sub").join("..").join("mapa.tmind")));
        if cfg!(windows) {
            assert!(doc.is_own_file(&dir.join("MAPA.TMIND")));
        }
        assert!(!doc.is_own_file(&dir.join("other.tmind")));
        // Gone from disk: still told apart by its folder and name.
        std::fs::remove_file(&path).expect("deleted");
        assert!(doc.is_own_file(&dir.join(".").join("mapa.tmind")));
        assert!(!doc.is_own_file(&dir.join("other.tmind")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_a_file_that_is_not_a_map_reports_the_error() {
        let dir = scratch("broken");
        let path = dir.join("quebrado.tmind");
        std::fs::write(&path, "não é json").expect("write");
        assert!(Document::open(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
