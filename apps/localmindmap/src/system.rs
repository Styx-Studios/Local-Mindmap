//! What the app reaches of the computer of whoever uses it: the settings folder, the updater (its network, its
//! folders and its window lock), the folders and the keychain keys of the old name, and the saved AI connection.
//!
//! The tests get `double.rs` in the place of `real.rs`: the same functions, over temporary folders and memory. The
//! real ones are not even compiled there, so no test can write the person's settings, move their folders, read their
//! keychain or take the real `window.lock` (`system_tests.rs` refuses a way to the system anywhere else).

use std::ffi::OsString;
use std::path::PathBuf;

#[cfg(test)]
mod double;
#[cfg(not(test))]
mod real;

#[cfg(test)]
pub use double::{ai_store, config_dir, migrate_old_names, updater};
#[cfg(not(test))]
pub use real::{ai_store, config_dir, migrate_old_names, updater};

/// The platform's folder for the settings of every program, from the values of `APPDATA` and `XDG_CONFIG_HOME` and
/// the home folder: `%APPDATA%` on Windows, `~/Library/Application Support` on macOS, `$XDG_CONFIG_HOME` (when it is
/// absolute) or `~/.config` elsewhere. The app's own folder goes inside it.
fn config_under(appdata: Option<OsString>, xdg_config: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    if cfg!(windows) {
        appdata.map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home.map(|home| home.join("Library").join("Application Support"))
    } else {
        xdg_config.map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| home.map(|home| home.join(".config")))
    }
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
