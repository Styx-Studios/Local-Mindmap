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
    crate::scratch::folder(tag).join("recovery")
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
    let left = crate::scratch::names_in(&root);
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

// ---- the end of a Windows session ---------------------------------------------------------------

use eframe::SessionEndPhase::{Cancelled, Ending, Query};

/// A window with its map in a file and its copies in `root`.
fn window_with_a_file(root: &Path) -> (LocalApp, PathBuf) {
    let file = crate::scratch::folder("session").join("map.tmind");
    let mut window = app(None);
    window.editor_mut().doc.save(&file).expect("the map's file");
    window.attach_recovery_for_test(root.to_path_buf());
    (window, file)
}

fn root_id(window: &LocalApp) -> String {
    window.editor.doc.root_id().expect("a root")
}

/// The map the next start opens with "Recover", read through the question itself; `None` when nothing is offered.
fn recovered(root: &Path) -> Option<localmindmap_model::MindMap> {
    let mut next = app(None);
    next.attach_recovery_for_test(root.to_path_buf());
    let mut h = harness(next);
    h.query_by_label("Recover")?.click();
    h.run_steps(3);
    assert!(h.state().editor.doc.dirty, "a recovered map is unsaved");
    Some(h.state().editor.doc.map.clone())
}

/// The process goes right after `Ending`, with or without the normal exit: the copy stays, and the map's file is as it
/// was.
#[test]
fn the_end_of_the_session_keeps_the_unsaved_map_for_the_next_start() {
    for (phases, exits) in [(&[Query, Ending][..], true), (&[Query, Ending], false), (&[Ending], true), (&[Query, Query, Ending, Ending], true)] {
        let root = scratch("session-end");
        let (mut window, file) = window_with_a_file(&root);
        let on_disk = std::fs::read(&file).expect("the file");
        let id = root_id(&window);
        window.editor_mut().add_child(&id);
        window.editor_mut().cancel_edit();
        let unsaved = window.editor.doc.map.clone();
        for phase in phases {
            window.before_the_session_ends(*phase);
        }
        if exits {
            window.shutdown_recovery();
        }
        drop(window);
        assert_eq!(std::fs::read(&file).expect("the file"), on_disk, "{phases:?}: the map's file was written");
        let mut back = recovered(&root).expect("a copy");
        // The recovery is a change of its own: the copy may have text that was in no map yet.
        assert!(back.updated_at > unsaved.updated_at, "{:?}", back.updated_at);
        back.updated_at = unsaved.updated_at;
        assert_eq!(back, unsaved, "{phases:?} {exits}");
    }
}

/// What is typed in a card or a note and not confirmed goes in the copy, over a clean map too; the window stays as it
/// is, in case the session does not end.
#[test]
fn the_end_of_the_session_keeps_what_is_still_in_a_field() {
    for dirty in [false, true] {
        let root = scratch("session-draft");
        let (mut window, file) = window_with_a_file(&root);
        let on_disk = std::fs::read(&file).expect("the file");
        let id = root_id(&window);
        if dirty {
            window.editor_mut().add_child(&id);
        }
        window.editor_mut().begin_edit(&id);
        window.editor_mut().editing.as_mut().expect("the field").draft = "typed in the card".into();
        window.editor_mut().open_note(&id);
        window.editor_mut().note.as_mut().expect("the note").draft = "typed in the note".into();
        let (map, can_undo) = (window.editor.doc.map.clone(), window.editor.can_undo());

        window.before_the_session_ends(Query);
        let editor = &window.editor;
        assert_eq!(editor.editing.as_ref().map(|editing| editing.draft.as_str()), Some("typed in the card"));
        assert_eq!(editor.note.as_ref().map(|note| note.draft.as_str()), Some("typed in the note"));
        assert_eq!((&editor.doc.map, editor.doc.dirty, editor.can_undo()), (&map, dirty, can_undo), "the document was touched");

        // The person typed on, between the question and the end.
        window.editor_mut().note.as_mut().expect("the note").draft.push_str(", and more");
        window.before_the_session_ends(Ending);
        window.shutdown_recovery();
        drop(window);
        assert_eq!(std::fs::read(&file).expect("the file"), on_disk);
        let back = recovered(&root).expect("a copy");
        let node = back.root().expect("a root");
        assert_eq!((node.text.as_str(), node.note.as_deref()), ("typed in the card", Some("typed in the note, and more")), "dirty: {dirty}");
    }
}

/// The same text a moment later is the same copy: the second phase, and the look of every 30 seconds, write nothing.
#[test]
fn a_copy_with_the_same_text_in_a_field_is_not_written_again() {
    let root = scratch("session-again");
    let (mut window, _) = window_with_a_file(&root);
    let id = root_id(&window);
    window.editor_mut().begin_edit(&id);
    window.editor_mut().editing.as_mut().expect("the field").draft = "typed in the card".into();
    window.editor_mut().open_note(&id);
    window.editor_mut().note.as_mut().expect("the note").draft = "typed in the note".into();
    let first = window.editor.map_with_drafts();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(window.editor.map_with_drafts(), first);

    window.before_the_session_ends(Query);
    let copy = window.own_copy_for_test().expect("a session");
    std::fs::remove_file(&copy).expect("the copy, gone to see whether it is written again");
    std::thread::sleep(std::time::Duration::from_millis(5));
    window.before_the_session_ends(Ending);
    assert!(!copy.exists(), "written again");
}

/// A card whose text was cleared keeps the one it has, as when Enter confirms it.
#[test]
fn an_empty_card_is_not_a_change_at_the_end_of_the_session() {
    let root = scratch("session-empty");
    let (mut window, _) = window_with_a_file(&root);
    let id = root_id(&window);
    window.editor_mut().begin_edit(&id);
    window.editor_mut().editing.as_mut().expect("the field").draft = "  ".into();
    window.before_the_session_ends(Query);
    window.before_the_session_ends(Ending);
    assert_eq!(copies(&root), Vec::<String>::new());
    window.shutdown_recovery();
    assert_eq!(recovered(&root), None);
}

/// Nothing unsaved: nothing is written, and nothing is offered.
#[test]
fn the_end_of_the_session_writes_nothing_for_a_saved_map() {
    let root = scratch("session-clean");
    let (mut window, _) = window_with_a_file(&root);
    window.before_the_session_ends(Query);
    window.before_the_session_ends(Ending);
    assert_eq!(copies(&root), Vec::<String>::new());
    window.shutdown_recovery();
    let left = crate::scratch::names_in(&root);
    assert!(left.is_empty(), "{left:?}");
}

/// The session goes on after all: the person keeps the window, and a normal close later deletes the copy as always.
#[test]
fn a_session_that_does_not_end_changes_nothing() {
    let root = scratch("session-cancelled");
    let (mut window, _) = window_with_a_file(&root);
    let id = root_id(&window);
    window.editor_mut().open_note(&id);
    window.editor_mut().note.as_mut().expect("the note").draft = "half a note".into();
    window.before_the_session_ends(Query);
    assert_eq!(copies(&root).len(), 1);
    window.before_the_session_ends(Cancelled);
    assert_eq!(window.editor.note.as_ref().map(|note| note.draft.as_str()), Some("half a note"));
    window.shutdown_recovery();
    assert_eq!(copies(&root), Vec::<String>::new());
}

/// Nowhere to write, or a folder that is gone: it goes to the log, and nothing panics.
#[test]
fn a_copy_that_cannot_be_written_does_not_stop_the_end_of_the_session() {
    let mut without = app(None);
    without.editor_mut().doc.dirty = true;
    without.before_the_session_ends(Query);
    without.before_the_session_ends(Ending);
    without.shutdown_recovery();

    let root = scratch("session-refused");
    let (mut window, _) = window_with_a_file(&root);
    let id = root_id(&window);
    window.editor_mut().add_child(&id);
    // A folder in the place of the copy.
    let copy = window.own_copy_for_test().expect("a session");
    std::fs::create_dir_all(copy.join("in the way")).expect("a folder");
    window.before_the_session_ends(Query);
    window.before_the_session_ends(Ending);
    assert!(copy.is_dir(), "the copy was written after all");
    window.shutdown_recovery();
}

/// That there is no copy is said once, not at every try, until a copy is written again; then a new failure is news.
#[test]
fn a_copy_that_cannot_be_written_is_told_once() {
    let root = scratch("told-once");
    let (mut window, _) = window_with_a_file(&root);
    let id = root_id(&window);
    let (ctx, start) = (egui::Context::default(), std::time::Instant::now());
    let copy = window.own_copy_for_test().expect("a session");
    let in_the_way = copy.join("in the way");
    // The looks of the frames, those between two tries included. Returns what was said.
    let look = |window: &mut LocalApp, tries: std::ops::Range<u32>| {
        for n in tries {
            for seconds in [0, 1, 15] {
                window.keep_recovery_copy(&ctx, start + crate::recovery::INTERVAL * n + std::time::Duration::from_secs(seconds));
            }
        }
        window.error.take()
    };
    std::fs::create_dir_all(&in_the_way).expect("a folder in the place of the copy");
    window.editor_mut().add_child(&id);
    let said = look(&mut window, 0..4).expect("a word about it");
    assert_eq!(said.matches("Unsaved changes are not being backed up").count(), 1, "{said}");
    assert_eq!(look(&mut window, 4..6), None);

    std::fs::remove_dir_all(&copy).expect("the folder goes");
    assert_eq!(look(&mut window, 6..7), None);
    assert!(copy.is_file());
    std::fs::remove_file(&copy).expect("the copy");
    std::fs::create_dir_all(&in_the_way).expect("a folder again");
    window.editor_mut().add_child(&id);
    assert!(look(&mut window, 7..9).is_some(), "a new failure was not told");
}

/// A saved map needs no copy: what fails for the changes made after it is news again. (The save took the old word off
/// the screen.)
#[test]
fn a_copy_that_cannot_be_written_is_told_again_after_a_save() {
    let root = scratch("told-after-save");
    let (mut window, file) = window_with_a_file(&root);
    let id = root_id(&window);
    let (ctx, start) = (egui::Context::default(), std::time::Instant::now());
    let copy = window.own_copy_for_test().expect("a session");
    std::fs::create_dir_all(copy.join("in the way")).expect("a folder in the place of the copy");
    window.editor_mut().add_child(&id);
    window.keep_recovery_copy(&ctx, start);
    assert!(window.error.take().is_some());

    window.editor_mut().cancel_edit();
    window.editor_mut().doc.save(&file).expect("saved");
    window.keep_recovery_copy(&ctx, start + crate::recovery::INTERVAL);
    assert_eq!(window.error, None);
    window.editor_mut().add_child(&id);
    window.keep_recovery_copy(&ctx, start + crate::recovery::INTERVAL * 2);
    assert!(window.error.take().is_some(), "nothing was said of the changes after the save");
}

/// While the person types, the copy of every 30 seconds has it too, and it goes when it is confirmed and saved.
#[test]
fn the_copy_of_every_interval_has_what_is_still_in_a_field() {
    let root = scratch("tick-draft");
    let (window, _) = window_with_a_file(&root);
    let mut h = harness(window);
    assert!(copies(&root).is_empty());
    let id = root_id(h.state());
    h.state_mut().editor_mut().open_note(&id);
    h.run_steps(3);
    assert!(copies(&root).is_empty(), "an open note with nothing typed is no change");
    h.state_mut().editor_mut().note.as_mut().expect("the note").draft = "half a note".into();
    h.run_steps(3);
    let copy = h.state().own_copy_for_test().expect("a session");
    assert!(std::fs::read_to_string(copy).expect("a copy").contains("half a note"));
    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, "file.save");
    h.run_steps(3);
    assert!(copies(&root).is_empty());
}
