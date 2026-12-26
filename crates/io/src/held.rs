//! File operations that another program can stop for a moment.
//!
//! On Windows an antivirus, an indexer or a sync client opens a file as soon as it is written, and while it holds it
//! a rename over it, a deletion or a read can be refused. It lets go within milliseconds, so a refusal is worth two or
//! three more tries before it is an error. Nothing is tried again elsewhere, where an open file stops none of these.

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

/// The waits between the tries.
const WAITS: [Duration; 3] = [Duration::from_millis(50), Duration::from_millis(150), Duration::from_millis(300)];

/// Renames `from` to `to`, replacing what is there.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| std::fs::rename(from, to), std::thread::sleep)
}

/// Deletes the file `path`.
pub fn remove_file(path: &Path) -> io::Result<()> {
    patiently(|| std::fs::remove_file(path), std::thread::sleep)
}

/// Opens `path` to read it.
pub fn open(path: &Path) -> io::Result<File> {
    patiently(|| File::open(path), std::thread::sleep)
}

fn patiently<T>(mut act: impl FnMut() -> io::Result<T>, sleep: impl Fn(Duration)) -> io::Result<T> {
    for wait in WAITS {
        match act() {
            Err(e) if is_held(&e) => sleep(wait),
            done => return done,
        }
    }
    act()
}

/// Whether the error is what Windows answers for a file that another program has open: a sharing violation, or (for a
/// rename over it) an access denied, which a missing permission gives as well.
fn is_held(error: &io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    cfg!(windows) && (error.kind() == io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Another error, or a try that works, waits for nothing.
    #[test]
    fn only_a_held_file_is_tried_again() {
        let tries = Cell::new(0);
        let missing = patiently(
            || {
                tries.set(tries.get() + 1);
                Err::<(), _>(io::Error::from(io::ErrorKind::NotFound))
            },
            |_| panic!("nothing to wait for"),
        );
        assert_eq!((missing.map_err(|e| e.kind()), tries.get()), (Err(io::ErrorKind::NotFound), 1));
        assert_eq!(patiently(|| Ok(7), |_| panic!("nothing to wait for")).expect("works"), 7);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_stays_held_is_an_error_in_the_end() {
        let (tries, waited) = (Cell::new(0), Cell::new(Duration::ZERO));
        let held = patiently(
            || {
                tries.set(tries.get() + 1);
                Err::<(), _>(io::Error::from_raw_os_error(32))
            },
            |wait| waited.set(waited.get() + wait),
        );
        assert_eq!(held.expect_err("still held").raw_os_error(), Some(32));
        assert_eq!((tries.get(), waited.get()), (WAITS.len() + 1, WAITS.iter().sum()));
    }

    /// The system's own answers: a file held as an antivirus may hold it (nobody else may rename or delete it, or not
    /// even read it), let go during the first wait.
    #[cfg(windows)]
    #[test]
    fn a_file_let_go_in_a_moment_is_replaced_deleted_and_read() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_AND_WRITE: u32 = 1 | 2;
        const SHARE_NOTHING: u32 = 0;
        let dir = crate::tests::scratch("held");
        let (held, new) = (dir.join("held.txt"), dir.join("new.txt"));
        std::fs::write(&held, "old").expect("a file");
        std::fs::write(&new, "new").expect("a file");
        let hold = |share: u32| Cell::new(Some(File::options().read(true).share_mode(share).open(&held).expect("held")));
        // Each of them had to wait, or this proves nothing.
        let waited = |holder: Cell<Option<File>>| assert!(holder.take().is_none(), "nothing was refused");

        let holder = hold(SHARE_READ_AND_WRITE);
        patiently(|| std::fs::rename(&new, &held), |_| drop(holder.take())).expect("replaced");
        waited(holder);
        let holder = hold(SHARE_NOTHING);
        assert_eq!(patiently(|| std::fs::read_to_string(&held), |_| drop(holder.take())).expect("read"), "new");
        waited(holder);
        let holder = hold(SHARE_READ_AND_WRITE);
        patiently(|| std::fs::remove_file(&held), |_| drop(holder.take())).expect("deleted");
        waited(holder);
        assert!(!held.exists());
    }
}
