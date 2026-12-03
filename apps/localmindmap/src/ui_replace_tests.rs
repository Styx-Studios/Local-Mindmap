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
    let doc = Document { map, path, dirty };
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
