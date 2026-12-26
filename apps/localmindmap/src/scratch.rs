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
