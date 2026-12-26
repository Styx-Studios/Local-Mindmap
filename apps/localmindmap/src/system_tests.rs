//! The tests stay out of the system of whoever runs them: its settings, its old-named folders, its keychain, its
//! updates and its dialogs. Said of the text of the sources, so nothing of the system is read to prove it.

use std::path::{Path, PathBuf};

/// The one file that reaches the system, and the declaration that leaves it out of the test program.
const REAL: &str = "system/real.rs";
const LEFT_OUT: &str = "#[cfg(not(test))]\nmod real;";

/// The ways to the system, as they are written in Rust: the person's folders, the keychain, the saved AI connection,
/// the client that goes to the network, the native dialogs, and an updater, which has the person's folders unless told
/// otherwise.
const REACHES: [&str; 17] = [
    "\"APPDATA\"",
    "\"XDG_CONFIG_HOME\"",
    "\"HOME\"",
    "home_dir(",
    "ShellExecute",
    "xdg-open",
    "rfd::",
    "Updater::new(",
    "Paths::for_app(",
    "Paths::per_user(",
    "Connection::load_all(",
    "Connection::save_all(",
    ".stored_key(",
    ".import_key(",
    ".set_key(&self.app()",
    ".has_key(&self.app())",
    "LiveBackend::new(",
];

/// Where one of them is allowed outside [`REAL`], and why no test gets there.
const ALLOWED: [(&str, &str, &str); 9] = [
    ("system/double.rs", "Updater::new(", "the lines after it give it folders of the test's"),
    ("logging.rs", "\"APPDATA\"", "only a name to write in the place of a path"),
    ("logging.rs", "\"XDG_CONFIG_HOME\"", "only a name to write in the place of a path"),
    ("logging.rs", "home_dir(", "only a path to write as `~`"),
    ("pickers.rs", "rfd::", "described there; `run`, which shows it, is not compiled in the tests"),
    ("ai.rs", "Connection::load_all(", "behind `Store::User`, which no test names"),
    ("ai.rs", "Connection::save_all(", "behind `Store::User`, which no test names"),
    ("ai.rs", ".set_key(&self.app()", "behind `Store::User`, which no test names"),
    ("ai.rs", ".has_key(&self.app())", "behind `Store::User`, which no test names"),
];

/// What a test must not do by itself: start a program (it may only run itself again), open the channel or look for
/// the app with the person's token folder, name the person's AI store, and make a temporary folder that nobody
/// removes.
const NOT_IN_TESTS: [&str; 6] =
    ["Command::new(", "Control::start(", "establish_with_variable(", "reach_app_with_variable(", "Store::User", "temp_dir()"];

fn rs_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("a source folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rs_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

fn code(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().enumerate().map(|(n, line)| (n + 1, line)).filter(|(_, line)| !line.trim_start().starts_with("//"))
}

fn source(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name);
    std::fs::read_to_string(path).expect("a source file").replace('\r', "")
}

#[test]
fn the_code_that_reaches_the_system_is_not_in_the_test_program() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rs_files(&src, &mut files);
    let mut found = Vec::new();
    for path in &files {
        let name = path.strip_prefix(&src).expect("inside src").to_string_lossy().replace('\\', "/");
        // The file that may, and these lists.
        if name == REAL || name == "system_tests.rs" {
            continue;
        }
        let text = source(&name);
        for (n, line) in code(&text) {
            let allowed = |what: &str| {
                ALLOWED.iter().any(|(file, reach, _)| *file == name && *reach == what)
                    // The client of the app itself, out of the test program by the line above it.
                    || (name == "ai.rs" && what == "LiveBackend::new(" && text.lines().nth(n - 2).is_some_and(|l| l.trim() == "#[cfg(not(test))]"))
            };
            found.extend(REACHES.iter().filter(|what| line.contains(**what) && !allowed(what)).map(|what| format!("{name}:{n}: {what}")));
        }
        if name == "scratch.rs" {
            continue;
        }
        // The files of tests, and the tests at the end of the others.
        let file = name.rsplit('/').next().unwrap_or(&name);
        let whole = file.ends_with("_tests.rs") || file == "ui_guards.rs";
        let tests = if whole { text.as_str() } else { text.split_once("mod tests {").map_or("", |(_, tests)| tests) };
        for (_, line) in code(tests).filter(|(_, line)| !line.contains("Command::new(std::env::current_exe()")) {
            found.extend(NOT_IN_TESTS.iter().filter(|what| line.contains(**what)).map(|what| format!("the tests of {name}: {what}")));
        }
    }
    assert!(found.is_empty(), "reaches the system outside {REAL}:\n{}", found.join("\n"));

    let declared = source("system.rs");
    assert!(declared.contains(LEFT_OUT) && declared.matches("mod real;").count() == 1, "{REAL} is compiled in the tests");
    let double = source("system/double.rs");
    assert_eq!(
        (double.matches("Updater::new(").count(), double.matches(".with_paths(").count()),
        (1, 1),
        "the double's updater has the real folders"
    );
    assert!(double.contains("Store::Detached") && !double.contains("Store::User"), "the double reaches the person's AI connection");
    let pickers = source("pickers.rs");
    assert!(pickers.contains("#[cfg(not(test))]\n    fn run("), "the native dialog is compiled in the tests");
}

/// Everything that is private to one file and leads to the person's AI store is behind `Store::User`; only
/// `system/real.rs` gives that value.
#[test]
fn only_the_system_gives_the_persons_ai_store() {
    let ai = source("ai.rs");
    for (n, line) in code(&ai) {
        let gives = ["= Store::User;", "(Store::User)", "store: Store::User"].iter().any(|give| line.contains(give));
        assert!(!gives, "ai.rs:{n} turns the person's store on by itself");
    }
    assert!(source(REAL).contains("Store::User"));
    assert_eq!(super::ai_store(), crate::ai::Store::Detached);
}

/// The tests that run the program itself do it in one place, away from every folder of the person's.
#[test]
fn the_program_runs_isolated_in_the_tests() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files = Vec::new();
    rs_files(&tests, &mut files);
    assert!(!files.is_empty());
    for path in files {
        let text = std::fs::read_to_string(&path).expect("a test file");
        let started = code(&text).filter(|(_, line)| line.contains("Command::new(")).count();
        assert!(started <= 1, "{}: the program is started in more than one place", path.display());
        for variable in [
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_DATA_HOME",
            "LOCAL_AI_TEST_DIR",
            "LOCALMINDMAP_RECOVERY_DIR",
            "CRAFT_UPDATE_TEST_DIR",
        ] {
            assert!(started == 0 || text.contains(&format!("\"{variable}\"")), "{}: {variable} is the person's", path.display());
        }
    }
}

/// The settings stay where every version has kept them (these are the folders of the 1.6.13).
#[test]
fn the_settings_folder_is_where_it_has_always_been() {
    let folder = |appdata: Option<&str>, xdg: Option<&str>, home: Option<&str>| {
        super::config_under(appdata.map(Into::into), xdg.map(Into::into), home.map(Into::into))
    };
    if cfg!(windows) {
        let roaming = "C:/Users/someone/AppData/Roaming";
        assert_eq!(folder(Some(roaming), Some("/xdg"), Some("C:/Users/someone")).as_deref(), Some(Path::new(roaming)));
        assert_eq!(folder(None, Some("/xdg"), Some("C:/Users/someone")), None);
    } else if cfg!(target_os = "macos") {
        assert_eq!(folder(None, None, Some("/Users/someone")).as_deref(), Some(Path::new("/Users/someone/Library/Application Support")));
    } else {
        assert_eq!(folder(None, Some("/xdg"), Some("/home/someone")).as_deref(), Some(Path::new("/xdg")));
        assert_eq!(folder(None, Some("relative"), Some("/home/someone")).as_deref(), Some(Path::new("/home/someone/.config")));
        assert_eq!(folder(None, None, Some("/home/someone")).as_deref(), Some(Path::new("/home/someone/.config")));
        assert_eq!(folder(None, None, None), None);
    }
    // Each variable goes to its own place.
    let call = r#"super::config_under(std::env::var_os("APPDATA"), std::env::var_os("XDG_CONFIG_HOME"), std::env::home_dir())"#;
    assert!(source(REAL).contains(call), "{REAL}");
}

/// The migration of the old name in the real program: the folders first, then the keys, and the keys by the one-shot
/// rule (the pieces are tested in `legacy.rs`, on folders of the tests).
#[test]
fn the_real_migration_moves_the_folders_and_then_copies_the_keys() {
    let real = source(REAL);
    let body = real.split_once("pub fn migrate_old_names() {").expect("the migration").1;
    let place = |what: &str| body.find(what).unwrap_or_else(|| panic!("the migration lost `{what}`"));
    assert!(place("legacy::current_dirs()") < place("legacy::migrate_from_old_name(&new);"));
    assert!(place("legacy::migrate_from_old_name(&new);") < place("copy_legacy_keys();"));
    assert!(place("legacy::copy_keys_once(") < place("c.import_key(&AI_APP, key)"));
}

/// The updater of a test takes its window lock in a folder of the test's.
#[test]
fn the_updater_of_a_test_has_no_network_and_folders_of_its_own() {
    let mut updater = super::updater();
    let ctx = egui::Context::default();
    updater.check_now(&ctx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while *updater.status() == craft_update::updater::Status::Checking {
        assert!(std::time::Instant::now() < deadline, "the check did not end");
        std::thread::sleep(std::time::Duration::from_millis(5));
        updater.tick(&ctx);
    }
    let craft_update::updater::Status::Failed(why) = updater.status() else { panic!("{:?}", updater.status()) };
    assert!(why.contains("a test has no network"), "{why}");
}
