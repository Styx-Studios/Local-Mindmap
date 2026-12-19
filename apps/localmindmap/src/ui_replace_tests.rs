//! Replacing the open map (New map, Open, a dropped file) while it has unsaved changes: the same
//! prompt as closing the window asks first, and only Save (that wrote the file) or Don't save lets
//! the new map in. A clean map is replaced at once.

use std::path::PathBuf;

use craft_icons::ThemeMode;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::LocalApp;
use crate::doc::Document;
use crate::prefs::Prefs;

const FIXTURE: &str = include_str!("../../../crates/io/tests/fixtures/sepse.tmind");

fn app(path: Option<PathBuf>, dirty: bool) -> LocalApp {
    let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    let doc = Document { map, path, dirty, disk: None };
    LocalApp::for_test(
        craft_window::Frame::Desktop,
        Prefs { language: "en".into(), theme: ThemeMode::Light.id().to_string(), check_updates_at_startup: true },
        doc,
        ThemeMode::Light,
    )
}

fn harness(app: LocalApp) -> Harness<'static, LocalApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 760.0)).with_step_dt(1.0 / 60.0).build_ui_state(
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

fn command(h: &mut Harness<'_, LocalApp>, id: &str) {
    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, id);
    h.run_steps(3);
}

fn nodes(h: &Harness<'_, LocalApp>) -> usize {
    h.state().editor.doc.map.nodes.len()
}

/// A file dropped on the window, as the windowing layer hands it over.
#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// A scratch file of this test (removed at the end).
fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("localmindmap-replace-{}-{name}.tmind", std::process::id()))
}

#[test]
fn a_clean_map_is_replaced_without_a_prompt() {
    let mut h = harness(app(None, false));
    let before = nodes(&h);
    command(&mut h, "file.new");
    assert!(!h.state().replace_confirming(), "a clean map asked before New map");
    assert_ne!(nodes(&h), before, "New map did not replace a clean map");
}

#[test]
fn new_map_on_a_dirty_map_asks_and_cancel_keeps_it() {
    let mut h = harness(app(None, true));
    let before = nodes(&h);
    command(&mut h, "file.new");
    assert!(h.state().replace_confirming(), "New map replaced unsaved changes without asking");
    assert_eq!(nodes(&h), before, "the map changed before the answer");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().replace_confirming());
    assert_eq!(nodes(&h), before, "Cancel replaced the map");
    assert!(h.state().editor.doc.dirty, "Cancel lost the unsaved mark");
}

#[test]
fn ctrl_n_on_a_dirty_map_asks_and_dont_save_replaces_it() {
    let mut h = harness(app(None, true));
    let before = nodes(&h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    h.run_steps(3);
    assert!(h.state().replace_confirming(), "Ctrl+N replaced unsaved changes without asking");
    h.get_by_label("Don't save").click();
    h.run_steps(3);
    assert!(!h.state().replace_confirming());
    assert_ne!(nodes(&h), before, "Don't save kept the old map");
    assert!(!h.state().editor.doc.dirty, "the new map starts clean");
}

#[test]
fn save_writes_the_map_then_replaces_it() {
    let path = scratch("save");
    let mut h = harness(app(Some(path.clone()), true));
    let before = nodes(&h);
    command(&mut h, "file.new");
    // The toolbar has a Save too: the prompt's is the last one drawn.
    h.get_all_by_label("Save").last().expect("the prompt's Save").click();
    h.run_steps(3);
    let saved = std::fs::read_to_string(&path).ok();
    let _ = std::fs::remove_file(&path);
    let saved = localmindmap_io::parse(&saved.expect("Save wrote the file")).expect("the saved map opens");
    assert_eq!(saved.nodes.len(), before, "the file holds the old map");
    assert_ne!(nodes(&h), before, "after the save, New map did not replace the map");
    assert!(!h.state().replace_confirming());
}

#[test]
fn a_file_dropped_on_a_dirty_map_asks_first() {
    let dropped = scratch("dropped");
    let mut small = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    let root = small.root_id().map(str::to_string).expect("root");
    small.add_child(&root, "only in the dropped file", None);
    localmindmap_io::save(&small, &dropped).expect("the dropped file is written");

    let mut h = harness(app(None, true));
    let before = nodes(&h);
    h.input_mut().dropped_files.push(std::sync::Arc::new(Dropped(dropped.clone())));
    h.run_steps(3);
    assert!(h.state().replace_confirming(), "a dropped file replaced unsaved changes without asking");
    assert_eq!(nodes(&h), before);
    h.get_by_label("Don't save").click();
    h.run_steps(3);
    let _ = std::fs::remove_file(&dropped);
    assert!(h.state().editor.doc.map.nodes.iter().any(|n| n.text == "only in the dropped file"), "Don't save did not open the dropped file");
}

/// Ctrl+O on the unsaved map, "Don't save", and the picker is asked for: returns how many pickers
/// the window has asked for so far.
fn open_without_saving(h: &mut Harness<'_, LocalApp>, what: &str) -> usize {
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.run_steps(3);
    assert!(h.state().replace_confirming(), "{what}: Open on the unsaved map did not ask");
    h.get_by_label("Don't save").click();
    h.run_steps(3);
    assert!(!h.state().replace_confirming(), "{what}: Don't save did not answer");
    h.state().pickers_for_test().asked_for_test().len()
}

/// After an open that failed - a truncated file, an empty one, one that is not a map, one that is
/// gone - and after a picker that was cancelled, the map is still unsaved and the next Open asks again:
/// "Don't save" answers every time and the picker opens. The window keeps no state that swallows the
/// answer. (In the 1.6.9 run the click on "Don't save" was lost after a failed open; that click never
/// reached the app: see the report of step 133. New map after an error answers too.)
#[test]
fn dont_save_answers_after_a_failed_or_cancelled_open() {
    let gone = scratch("gone-before-it-opened");
    let _ = std::fs::remove_file(&gone);
    let cases: [(&str, Option<&[u8]>); 4] = [
        ("truncated", Some(b"{\"id\":\"m\",\"title\":\"t\",\"nodes\":[{\"id\":\"r\",\"te")),
        ("empty", Some(b"")),
        ("not a map", Some(b"this is not a map")),
        ("gone", None),
    ];
    for (what, bytes) in cases {
        let broken = if let Some(bytes) = bytes {
            let path = scratch(&what.replace(' ', "-"));
            std::fs::write(&path, bytes).expect("the broken file");
            path
        } else {
            gone.clone()
        };
        let mut h = harness(app(None, true));
        let before = nodes(&h);
        assert_eq!(open_without_saving(&mut h, what), 1);
        h.state().pickers_for_test().answer_for_test(Some(broken.clone()));
        h.run_steps(3);
        assert!(h.state().error.as_deref().is_some_and(|e| e.starts_with("the map could not be opened")), "{what}: {:?}", h.state().error);
        assert!(h.state().editor.doc.dirty && nodes(&h) == before, "{what}: the failed open touched the map");

        assert_eq!(open_without_saving(&mut h, what), 2, "{what}: the picker did not open after the failed open");
        // Cancelled in the picker: the next Open still asks and still answers.
        h.state().pickers_for_test().answer_for_test(None);
        h.run_steps(3);
        assert_eq!(open_without_saving(&mut h, what), 3, "{what}: the picker did not open after a cancelled one");
        h.state().pickers_for_test().answer_for_test(None);
        h.run_steps(3);

        // New map after the error: Don't save lets the new map in.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
        h.run_steps(3);
        assert!(h.state().replace_confirming(), "{what}: New map did not ask");
        h.get_by_label("Don't save").click();
        h.run_steps(3);
        assert!(!h.state().replace_confirming() && !h.state().editor.doc.dirty, "{what}: Don't save did not let the new map in");
        let _ = std::fs::remove_file(&broken);
    }
}

/// Save As asked twice while the first picker is still open: the second ask must not drop what the
/// first one was for, so its answer saves - it never opens the picked file in place of the map.
#[test]
fn save_as_twice_with_a_picker_open_still_saves() {
    let other = scratch("save-as-twice-other");
    let mut other_map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    let root = other_map.root_id().map(str::to_string).expect("root");
    other_map.set_text(&root, "OTHER FILE");
    localmindmap_io::save(&other_map, &other).expect("other");
    let mut h = harness(app(None, true));
    let mine = h.state().editor.doc.map.root().map(|n| n.text.clone()).expect("root");
    for _ in 0..2 {
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S);
        h.run_steps(3);
    }
    h.state().pickers_for_test().answer_for_test(Some(other.clone()));
    h.run_steps(3);
    let root_text = h.state().editor.doc.map.root().map(|n| n.text.clone()).unwrap_or_default();
    let saved = localmindmap_io::load(&other).ok().and_then(|m| m.root().map(|n| n.text.clone()));
    let _ = std::fs::remove_file(&other);
    assert_eq!(root_text, mine, "the unsaved map was replaced by the picked file");
    assert_eq!(saved.as_deref(), Some(mine.as_str()), "the answer did not save");
}
