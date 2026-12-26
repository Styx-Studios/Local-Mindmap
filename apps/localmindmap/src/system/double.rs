//! What the tests get in the place of the system (see `system.rs`).

use std::path::PathBuf;
use std::sync::Arc;

use craft_update::Paths;
use craft_update::updater::Updater;

use crate::ai::Store;
use crate::scratch;

thread_local! {
    /// One per test: what a test saves, it reads back.
    static CONFIG: PathBuf = scratch::folder("config");
}

pub fn config_dir() -> Option<PathBuf> {
    Some(CONFIG.with(Clone::clone))
}

/// An updater with folders of its own, and no network: a check fails.
pub fn updater() -> Updater {
    Updater::new(&crate::suite_entry::APP, env!("CARGO_PKG_VERSION"))
        .with_paths(Paths::under(&scratch::folder("updater")))
        .with_source(Arc::new(|| Err("a test has no network".into())))
}

/// Nowhere: nothing is read, and a save stays in memory.
pub fn ai_store() -> Store {
    Store::Detached
}

/// Nothing: the tests of `legacy.rs` move folders of their own.
pub fn migrate_old_names() {}
