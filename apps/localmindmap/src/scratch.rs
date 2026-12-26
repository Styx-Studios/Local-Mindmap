//! The temporary folders of the tests, removed when the test ends, also when it fails.
//!
//! Each test runs in a thread of its own, and everything it makes is under one folder of that thread,
//! `%TEMP%/localmindmap-test-<process>-<n>`, which goes with the thread. (With `--test-threads=1` all of them run in
//! the main thread, whose folder may stay.)

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        // A thread of the app may still be closing a file.
        for _ in 0..20 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
            }
        }
        eprintln!("left behind: {}", self.0.display());
    }
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn next() -> usize {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

thread_local! {
    static ROOT: Root = Root(new_root());
}

fn new_root() -> PathBuf {
    loop {
        let root = std::env::temp_dir().join(format!("localmindmap-test-{}-{}", std::process::id(), next()));
        match std::fs::create_dir(&root) {
            Ok(()) => return root,
            // Left by an earlier run whose process had the same number.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("{}: {error}", root.display()),
        }
    }
}

/// An empty folder that no other call gets.
pub fn folder(name: &str) -> PathBuf {
    let folder = ROOT.with(|root| root.0.join(format!("{name}-{}", next())));
    std::fs::create_dir_all(&folder).expect("a folder for the test");
    folder
}

/// The names in `folder`, in order, without what another program leaves there for an instant.
///
/// Right after `1-a.recovery` is deleted, a `1-A.RECOVERY.tmp` may be there for some milliseconds. Nothing here writes a
/// name like that (a security program that looks at deleted files is the likely author), so one is waited for, and one
/// that stays is listed. Every other name is listed at once.
pub fn names_in(folder: &std::path::Path) -> Vec<String> {
    let since = std::time::Instant::now();
    loop {
        let list = std::fs::read_dir(folder).expect("the folder");
        let mut names: Vec<String> = list.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        let passing = names.iter().any(|name| is_anothers(name));
        if !passing || since.elapsed() > std::time::Duration::from_secs(10) {
            names.sort();
            return names;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Nobody else may even read the file.
#[cfg(windows)]
pub const SHARE_NOTHING: u32 = 0;
/// Nobody else may delete the file or put another in its place.
#[cfg(windows)]
pub const SHARE_READ_AND_WRITE: u32 = 1 | 2;

/// What `act` gives while another program holds `path` for a moment, as an antivirus does with a file just written.
///
/// The app waits half a second for such a file. `None`: the computer was so busy that the holder itself was late, so
/// what `act` gave says nothing about that wait, and the caller does it all again.
#[cfg(windows)]
pub fn while_held<T>(path: &std::path::Path, share: u32, act: impl FnOnce() -> T) -> Option<T> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let held = std::fs::File::options().read(true).share_mode(share).open(path).expect("held");
    let refused = if share == SHARE_NOTHING { std::fs::File::open(path).is_err() } else { std::fs::remove_file(path).is_err() };
    assert!(refused, "the file is not held");
    let since = Instant::now();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        drop(held);
        since.elapsed()
    });
    let given = act();
    let on_time = holder.join().expect("the holder") < Duration::from_millis(300);
    on_time.then_some(given)
}

fn is_anothers(name: &str) -> bool {
    name.strip_suffix(".tmp").is_some_and(|name| name.contains(char::is_uppercase) && !name.contains(char::is_lowercase))
}

#[test]
fn only_the_copy_of_a_deleted_file_is_anothers() {
    assert!(is_anothers("51052-18F4D73CA930F44C-64.RECOVERY.tmp") && is_anothers("64636-18F4D7411D0D3F20-21.11.TMP.tmp"));
    for ours in ["51052-18f4d73ca930f44c-64.recovery", "51052-18f4d73ca930f44c-64.11.tmp", "51052-1834573293073443-64.11.tmp", "MAPA.tmind"] {
        assert!(!is_anothers(ours), "{ours}");
    }
}

/// The same name twice is two folders, in one test and in tests that run together.
#[test]
fn every_call_has_a_folder_of_its_own() {
    let mut all: Vec<PathBuf> = (0..8).map(|_| std::thread::spawn(|| folder("same"))).map(|t| t.join().expect("a folder")).collect();
    all.extend([folder("same"), folder("same")]);
    let different: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(different.len(), all.len());
}

/// What a test makes goes with it, also when it fails.
#[test]
fn what_a_test_makes_goes_with_it() {
    let (tell, told) = std::sync::mpsc::channel();
    let failed = std::thread::spawn(move || {
        let made = folder("gone");
        std::fs::write(made.join("a.txt"), b"x").expect("a file");
        tell.send(made).expect("the test listens");
        panic!("a test that fails (expected in the output)");
    });
    assert!(failed.join().is_err());
    let left = told.recv().expect("the folder's name");
    assert!(!left.exists(), "{}", left.display());
}
