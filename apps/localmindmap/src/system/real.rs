//! The system itself. Not compiled in the tests (see `system.rs`).

use std::path::PathBuf;

use craft_update::updater::Updater;
use local_ai::{App as AiApp, Connection};

use crate::ai::{AI_APP_URL, Store};
use crate::legacy::{self, AI_APP, AI_LEGACY_APP_ID};
use crate::suite_entry::APP;

/// The AI identity under the old name.
const AI_LEGACY_APP: AiApp = AiApp { id: AI_LEGACY_APP_ID, url: AI_APP_URL };

/// The platform's folder for settings (the app's own goes inside it), following the environment and a redirected
/// Windows profile.
pub fn config_dir() -> Option<PathBuf> {
    super::config_under(std::env::var_os("APPDATA"), std::env::var_os("XDG_CONFIG_HOME"), std::env::home_dir())
}

/// The updater of the app: GitHub, and the person's folder of downloads with its `window.lock`.
pub fn updater() -> Updater {
    Updater::new(&APP, env!("CARGO_PKG_VERSION"))
}

/// The person's saved AI connection and the OS keychain.
pub fn ai_store() -> Store {
    Store::User
}

/// Moves every old-named folder to its new name, then copies the keychain keys. Called before anything reads those
/// folders; never fails (what can't be moved is reported and tried again next start).
pub fn migrate_old_names() {
    for new in legacy::current_dirs() {
        legacy::migrate_from_old_name(&new);
    }
    // The connections file moved with its folder; the keys live in the keychain, under the old service name.
    copy_legacy_keys();
}

/// Copies the API keys saved under the old keychain service to the current one, once. The old entries are never
/// deleted (there is no `clear_key` here on purpose: a copy that fails costs the user one paste, a delete that
/// shouldn't have happened costs the key).
fn copy_legacy_keys() {
    let Some(marker) = legacy::keys_marker_for(local_ai::store::test_dir(), crate::prefs::path()) else { return };
    // The one-shot rule lives in `copy_keys_once`; this is only so a finished copy stops opening the connections file
    // on every start.
    if marker.is_file() {
        return;
    }
    let all = connections_for_keys();
    let copied = legacy::copy_keys_once(
        &marker,
        &all,
        |c| c.stored_key(&AI_APP).map(|key| !key.is_empty()),
        // Read as stored and imported without a destination: `key` would bind the old entry to the address the file
        // has now, and `set_key` would bind the copy to it. `local-ai` releases an imported key only to the preset of
        // the connection's own provider (or this machine for a custom one), so a hand-edited connections file never
        // decides where it goes.
        |c| c.stored_key(&AI_LEGACY_APP),
        |c, key| c.import_key(&AI_APP, key),
    );
    if copied > 0 {
        log::info!("copied {copied} API key(s) from the Local Mind keychain entry to the Local Mindmap one");
    }
}

/// The saved connections, read under the new name; when that store is empty (the folder could not be moved, or
/// nothing was ever saved) the old one is read instead, so its keys are copied all the same.
fn connections_for_keys() -> Vec<Connection> {
    match Connection::load_all(&AI_APP) {
        Ok(all) if !all.is_empty() => all,
        Ok(_) => load_legacy_connections(),
        Err(e) => {
            log::warn!("legacy AI keys: the connections under `{}` can't be read ({e}); trying the old folder", AI_APP.id);
            load_legacy_connections()
        }
    }
}

/// The connections still filed under the old app id.
fn load_legacy_connections() -> Vec<Connection> {
    match Connection::load_all(&AI_LEGACY_APP) {
        Ok(all) => all,
        Err(e) => {
            log::warn!("legacy AI keys: the old connections can't be read ({e}); no key is copied");
            Vec::new()
        }
    }
}
