//! Crash recovery in the window (egui_kittest): the copy a crashed window left is offered at start,
//! Recover opens it unsaved with its original file, Discard deletes it, Esc keeps it for later; and
//! this window's own copy follows the map (written while dirty, gone once saved or closed).
//!
//! Every test points the recovery folder at its own temporary directory: nothing here reads or
//! writes the user's folders.

use std::path::{Path, PathBuf};

use craft_icons::ThemeMode;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::LocalApp;
use crate::doc::Document;
use crate::prefs::Prefs;
use crate::recovery::Store;

const FIXTURE: &str = include_str!("../../../crates/io/tests/fixtures/sepse.tmind");

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("localmindmap-ui-recovery-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn app(path: Option<PathBuf>) -> LocalApp {
    let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    LocalApp::for_test(
        craft_window::Frame::Desktop,
        Prefs { language: "en".into(), theme: ThemeMode::Light.id().to_string(), check_updates_at_startup: true },
        Document { map, path, dirty: false, disk: None },
        ThemeMode::Light,
    )
}

fn harness(app: LocalApp) -> Harness<'static, LocalApp> {
    let mut h = Harness::builder().with_accessibility_check(true).with_size(egui::vec2(1100.0, 760.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut LocalApp| {
            crate::i18n::set_language(&app.language());
            app.theme().apply(ui.ctx());
            app.window_input_for_test(ui.ctx());
            app.draw_for_test(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// What a window that crashed leaves in `root`: a copy of `title`, from `path`, and no running owner.
fn crashed_window(root: &Path, title: &str, path: Option<&Path>) -> String {
    let store = Store::open(root.to_path_buf()).expect("a session");
    let mut map = localmindmap_model::MindMap::new(title, "Lost work");
    let id = map.root_id().map(str::to_string).expect("root");
    map.add_child(&id, "an idea that was never saved", None);
    store.write(&map, path, crate::recovery::now_secs().saturating_sub(300)).expect("the copy");
    let copy =
        std::fs::read_dir(root).expect("list").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.ends_with(".recovery"));
    // Dropped without closing: the process is gone, its lock with it.
    drop(store);
    copy.expect("a copy was written")
}

fn copies(root: &Path) -> Vec<String> {
    std::fs::read_dir(root)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".recovery")).collect())
        .unwrap_or_default()
}

#[test]
fn recover_opens_the_lost_map_unsaved_with_its_file() {
    let root = scratch("recover");
    let original = root.join("plan.tmind");
    let crashed = crashed_window(&root, "Lost plan", Some(&original));
    let mut window = app(None);
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window);

    assert!(h.query_by_label_contains("closed unexpectedly").is_some(), "the copy is offered at start");
    assert!(h.query_by_label_contains("plan.tmind").is_some(), "the dialog names the map");
    h.get_by_label("Recover").click();
    h.run_steps(3);

    let doc = &h.state().editor.doc;
    assert_eq!(doc.map.title(), "Lost plan");
    assert!(doc.map.nodes.iter().any(|n| n.text == "an idea that was never saved"));
    assert!(doc.dirty, "a recovered map is unsaved");
    assert_eq!(doc.path.as_deref(), Some(original.as_path()), "Ctrl+S saves where the map used to be");
    assert!(h.query_by_label_contains("closed unexpectedly").is_none(), "the dialog closed");
    let left = copies(&root);
    assert!(!left.contains(&crashed), "the old copy is gone: {left:?}");
    assert_eq!(left.len(), 1, "this window keeps its own copy of the recovered map: {left:?}");

    // Saving puts the map back in its file and the copy goes.
    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, "file.save");
    h.run_steps(3);
    assert!(!h.state().editor.doc.dirty);
    assert_eq!(localmindmap_io::load(&original).expect("saved").title(), "Lost plan");
    assert!(copies(&root).is_empty(), "a saved map has no copy");
    h.state_mut().shutdown_recovery();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn discard_deletes_the_copy_and_keeps_the_open_map() {
    let root = scratch("discard");
    crashed_window(&root, "Throwaway", None);
    let mut window = app(None);
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window);
    assert!(h.query_by_label_contains("Recover the unsaved map An untitled map?").is_some(), "an untitled copy says so");
    let before = h.state().editor.doc.map.title.clone();

    h.get_by_label("Discard").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("closed unexpectedly").is_none());
    assert!(copies(&root).is_empty(), "Discard deleted the copy");
    assert_eq!(h.state().editor.doc.map.title, before, "the open map is untouched");
    assert!(!h.state().editor.doc.dirty);
    h.state_mut().shutdown_recovery();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn escape_keeps_the_copy_for_the_next_start() {
    let root = scratch("later");
    let crashed = crashed_window(&root, "Later", None);
    let mut window = app(None);
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label_contains("closed unexpectedly").is_none(), "Esc closes the dialog");
    assert_eq!(copies(&root), vec![crashed], "and the copy is still there");
    h.state_mut().shutdown_recovery();

    let mut next = app(None);
    next.attach_recovery_for_test(root.clone());
    let h = harness(next);
    assert!(h.query_by_label_contains("closed unexpectedly").is_some(), "offered again at the next start");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_edit_writes_a_copy_and_a_normal_close_leaves_nothing() {
    let root = scratch("edit");
    let mut window = app(None);
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window);
    assert!(copies(&root).is_empty(), "a clean map has no copy");

    let id = h.state().editor.doc.root_id().expect("root");
    h.state_mut().editor_mut().add_child(&id);
    h.run_steps(3);
    assert!(h.state().editor.doc.dirty);
    assert_eq!(copies(&root).len(), 1, "the first change is copied at once");

    h.state_mut().shutdown_recovery();
    let left: Vec<_> = std::fs::read_dir(&root).expect("list").flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "a normal close leaves nothing: {left:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dont_save_on_new_map_removes_the_copy() {
    let root = scratch("dontsave");
    let mut window = app(None);
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window);
    let id = h.state().editor.doc.root_id().expect("root");
    h.state_mut().editor_mut().add_child(&id);
    h.run_steps(3);
    assert_eq!(copies(&root).len(), 1);

    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, "file.new");
    h.run_steps(3);
    h.get_by_label("Don't save").click();
    h.run_steps(3);
    assert!(copies(&root).is_empty(), "the discarded map's copy is gone");
    h.state_mut().shutdown_recovery();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_unreadable_copy_is_reported_and_kept() {
    let root = scratch("unreadable");
    std::fs::create_dir_all(&root).expect("dir");
    std::fs::write(root.join("1-dead.recovery"), b"\0\0 not a map").expect("write");
    let mut window = app(None);
    window.attach_recovery_for_test(root.clone());
    let h = harness(window);
    assert!(h.query_by_label_contains("could not be read").is_some(), "the user is told");
    assert!(h.query_by_label_contains("closed unexpectedly").is_none(), "nothing to recover is offered");
    assert!(root.join("1-dead.recovery.unreadable").exists(), "the bytes are kept");
    let _ = std::fs::remove_dir_all(&root);
}
