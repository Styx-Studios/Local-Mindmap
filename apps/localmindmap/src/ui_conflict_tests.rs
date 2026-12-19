//! Saving a map whose file another program changed (egui_kittest): the save writes nothing and asks -
//! "Save a copy…" (the keyboard's), "Overwrite" or "Cancel" - in a modal the map behind cannot be
//! reached through; a deleted file is written again and said; a file that cannot be checked is not
//! written. The same check guards the save before a close, a New map and an agent's `file.save`.
//!
//! Every test writes its maps in its own temporary folder; the pickers of a test window never show a
//! dialog (`Pickers`), and nothing here reads or writes the user's settings or files.

use std::path::{Path, PathBuf};

use craft_icons::ThemeMode;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::app::{LocalApp, Shell};
use crate::doc::Document;
use crate::prefs::Prefs;

const FIXTURE: &str = include_str!("../../../crates/io/tests/fixtures/sepse.tmind");
const MEDIUM: egui::Vec2 = egui::vec2(1100.0, 760.0);
const NARROW: egui::Vec2 = egui::vec2(900.0, 600.0);

/// A folder of one test, empty.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("localmindmap-conflict-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

/// The fixture map written to `dir/mapa.tmind` and opened from there, as File > Open does.
fn opened(dir: &Path, language: &str) -> (LocalApp, PathBuf) {
    let path = dir.join("mapa.tmind");
    let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    localmindmap_io::save(&map, &path).expect("the map is on disk");
    let doc = Document::open(&path).expect("the map opens");
    let app = LocalApp::for_test(
        craft_window::Frame::Desktop,
        Prefs { language: language.into(), theme: ThemeMode::Light.id().to_string(), check_updates_at_startup: true },
        doc,
        ThemeMode::Light,
    );
    (app, path)
}

fn harness(app: LocalApp, size: egui::Vec2) -> Harness<'static, LocalApp> {
    harness_with(app, size, false)
}

/// `tofu`: a glyph the fonts lack draws as a box instead of failing the test. A test build has the
/// CJK faces only when the craft-fonts checkout is there (`fonts.rs`); the box keeps the width of a
/// character, which is what the fit check needs.
fn harness_with(app: LocalApp, size: egui::Vec2, tofu: bool) -> Harness<'static, LocalApp> {
    let builder = Harness::builder().with_accessibility_check(true).with_size(size).with_step_dt(1.0 / 60.0);
    let builder = if tofu { builder.allow_missing_glyphs() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut LocalApp| {
            egui_extras::install_image_loaders(ui.ctx());
            crate::i18n::set_language(&app.language());
            app.theme().apply(ui.ctx());
            app.window_input_for_test(ui.ctx());
            app.draw_for_test(ui);
        },
        app,
    );
    crate::fonts::install(&h.ctx);
    h.run_steps(3);
    h
}

/// An edit in the window: the root's text, so the map has something unsaved.
fn edit(h: &mut Harness<'_, LocalApp>, text: &str) {
    let editor = h.state_mut().editor_mut();
    let root = editor.doc.root_id().expect("root");
    editor.doc.map.set_text(&root, text);
    editor.doc.dirty = true;
    h.run_steps(2);
}

/// Another program writes the file: the map plus one card of its own. Returns the bytes it wrote.
fn another_program_writes(path: &Path) -> Vec<u8> {
    let mut map = localmindmap_io::load(path).expect("the file is a map");
    let root = map.root_id().map(str::to_string).expect("root");
    map.add_child(&root, "written by another program", None);
    localmindmap_io::save(&map, path).expect("the other program writes");
    std::fs::read(path).expect("read")
}

fn ctrl(h: &mut Harness<'_, LocalApp>, key: egui::Key) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, key);
    h.run_steps(3);
}

fn key(h: &mut Harness<'_, LocalApp>, key: egui::Key) {
    h.key_press(key);
    h.run_steps(3);
}

fn root_text(h: &Harness<'_, LocalApp>) -> String {
    h.state().editor.doc.map.root().map(|n| n.text.clone()).unwrap_or_default()
}

fn texts_on_disk(path: &Path) -> Vec<String> {
    localmindmap_io::load(path).map(|m| m.nodes.into_iter().map(|n| n.text).collect()).unwrap_or_default()
}

/// The label of the widget with the keyboard, read from the accessibility tree.
fn focused_label(h: &Harness<'_, LocalApp>) -> Option<String> {
    let id = h.ctx.memory(|m| m.focused())?.accesskit_id();
    h.root().children_recursive().find(|n| n.accesskit_node().locate().0 == id).and_then(|n| n.accesskit_node().label())
}

/// The screen-reader node of the dialog: a dialog, named by its title.
fn dialog_named(h: &Harness<'_, LocalApp>, name: &str) -> bool {
    h.root()
        .children_recursive()
        .any(|n| n.accesskit_node().role() == egui::accesskit::Role::Dialog && n.accesskit_node().label().as_deref() == Some(name))
}

/// Another program wrote the file while the map was open: Ctrl+S writes nothing and asks.
#[test]
fn saving_over_a_file_another_program_changed_asks_and_writes_nothing() {
    let dir = scratch("asks");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);

    ctrl(&mut h, egui::Key::S);

    assert!(h.state().conflict_open(), "the save did not ask");
    assert_eq!(std::fs::read(&path).expect("read"), theirs, "the save wrote over the other program's file");
    assert!(h.state().editor.doc.dirty, "the map is still unsaved");
    assert!(dialog_named(&h, "The file changed on disk"), "the dialog is a named dialog for a screen reader");
    assert!(h.query_by_label_contains("mapa.tmind was changed by another program").is_some(), "the dialog names the file");
    for button in ["Save a copy…", "Overwrite", "Cancel"] {
        assert!(h.query_by_label(button).is_some(), "the dialog offers {button}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Overwrite is the person's explicit choice: the map is written, and the next save goes through
/// without asking (the file is the map's again).
#[test]
fn overwrite_writes_the_map_over_the_other_version() {
    let dir = scratch("overwrite");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    h.get_by_label("Overwrite").click();
    h.run_steps(3);

    assert!(!h.state().conflict_open());
    let on_disk = texts_on_disk(&path);
    assert!(on_disk.contains(&"Mine".to_string()) && !on_disk.contains(&"written by another program".to_string()), "{on_disk:?}");
    assert!(!h.state().editor.doc.dirty);

    edit(&mut h, "Mine again");
    ctrl(&mut h, egui::Key::S);
    assert!(!h.state().conflict_open(), "after the overwrite the file is the map's: no question");
    assert!(texts_on_disk(&path).contains(&"Mine again".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cancel and Esc change nothing: the file is the other program's, the map keeps its edits, and the
/// next save asks again.
#[test]
fn cancel_and_esc_change_nothing() {
    let dir = scratch("cancel");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);

    ctrl(&mut h, egui::Key::S);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().conflict_open(), "Cancel did not close the dialog");
    assert_eq!(std::fs::read(&path).expect("read"), theirs);
    assert!(h.state().editor.doc.dirty && root_text(&h) == "Mine", "Cancel lost the edit");

    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open(), "the next save did not ask again");
    key(&mut h, egui::Key::Escape);
    assert!(!h.state().conflict_open(), "Esc did not cancel");
    assert_eq!(std::fs::read(&path).expect("read"), theirs, "Esc wrote the file");
    assert!(h.state().editor.doc.dirty);
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Save a copy…" has the keyboard when the dialog opens: Enter opens Save As, the copy gets the
/// map, the other program's file stays as it is, and the map is the copy from then on.
#[test]
fn save_a_copy_has_the_keyboard_and_the_map_becomes_the_copy() {
    let dir = scratch("copy");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    assert_eq!(focused_label(&h).as_deref(), Some("Save a copy…"), "the safe button does not have the keyboard");

    key(&mut h, egui::Key::Enter);
    assert!(!h.state().conflict_open());
    assert_eq!(h.state().pickers_for_test().asked_for_test(), ["Save the mind map"], "Enter did not open Save As");
    let copy = dir.join("copia.tmind");
    h.state().pickers_for_test().answer_for_test(Some(copy.clone()));
    h.run_steps(3);

    assert_eq!(std::fs::read(&path).expect("read"), theirs, "the other program's file changed");
    assert!(texts_on_disk(&copy).contains(&"Mine".to_string()), "the copy does not hold the map");
    assert_eq!(h.state().editor.doc.path.as_deref(), Some(copy.as_path()), "the map is not the copy");
    assert!(!h.state().editor.doc.dirty);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Tab and Shift+Tab go round the three buttons only; Space answers with the focused one.
#[test]
fn tab_stays_on_the_dialog_buttons() {
    let dir = scratch("tab");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);

    let buttons = ["Save a copy…", "Overwrite", "Cancel"];
    let mut seen = Vec::new();
    for _ in 0..6 {
        key(&mut h, egui::Key::Tab);
        let label = focused_label(&h).unwrap_or_default();
        assert!(buttons.contains(&label.as_str()), "Tab left the dialog for {label:?}");
        seen.push(label);
    }
    assert!(buttons.iter().all(|b| seen.iter().any(|s| s == b)), "Tab did not reach every button: {seen:?}");
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    h.run_steps(3);
    let back = focused_label(&h).unwrap_or_default();
    assert!(buttons.contains(&back.as_str()), "Shift+Tab left the dialog for {back:?}");

    // Round to Cancel, then Space answers with it.
    for _ in 0..3 {
        if focused_label(&h).as_deref() == Some("Cancel") {
            break;
        }
        key(&mut h, egui::Key::Tab);
    }
    assert_eq!(focused_label(&h).as_deref(), Some("Cancel"));
    key(&mut h, egui::Key::Space);
    assert!(!h.state().conflict_open(), "Space on Cancel did not answer");
    assert_eq!(std::fs::read(&path).expect("read"), theirs);
    let _ = std::fs::remove_dir_all(&dir);
}

/// While the dialog is up: the map takes no key, a second Ctrl+S puts up no second dialog, and the
/// window's shortcuts (the palette, New map) wait.
#[test]
fn nothing_behind_the_dialog_takes_a_key() {
    let dir = scratch("keys");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let selected = h.state().editor.selected.clone();
    let before = h.state().editor.doc.map.nodes.len();
    let theirs = another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);

    for pressed in [egui::Key::Tab, egui::Key::ArrowDown, egui::Key::Backspace, egui::Key::Delete] {
        // The keyboard off the buttons, as after a click on the backdrop: the map's Tab would create a card.
        h.ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap_or(egui::Id::NULL)));
        key(&mut h, pressed);
        let editor = &h.state().editor;
        assert_eq!(editor.doc.map.nodes.len(), before, "{pressed:?} changed the map behind the dialog");
        assert_eq!(editor.selected, selected, "{pressed:?} moved the selection behind the dialog");
        assert!(editor.editing.is_none(), "{pressed:?} opened a text field behind the dialog");
        assert!(h.state().conflict_open(), "{pressed:?} closed the dialog");
    }
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open());
    assert_eq!(std::fs::read(&path).expect("read"), theirs, "the second Ctrl+S wrote");
    ctrl(&mut h, egui::Key::K);
    assert!(!h.state().palette_open(), "Ctrl+K opened the palette behind the dialog");
    ctrl(&mut h, egui::Key::N);
    assert!(!h.state().replace_confirming(), "Ctrl+N put a second question up");
    assert_eq!(root_text(&h), "Mine");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The centre of the card of `node` on screen.
fn card_center(h: &Harness<'_, LocalApp>, node: &str) -> egui::Pos2 {
    let editor = &h.state().editor;
    let node = editor.doc.map.node(node).expect("the node");
    let layout = localmindmap_layout::layout_tree(&editor.doc.map.nodes);
    let at = *layout.positions.get(&node.id).expect("placed");
    let size = localmindmap_layout::node_size(node);
    crate::canvas::card_rect(&editor.view, editor.rect, at, (size.w, size.h)).center()
}

/// `events` in ONE frame. `Harness::event` runs one frame per event, which would put the frame-N
/// click of these tests in frame N+1, where the dialog's modal layer already blocks it, so a test
/// built on it passes with or without the protection it is meant to check.
fn one_frame(h: &mut Harness<'_, LocalApp>, events: Vec<egui::Event>) {
    h.input_mut().events.extend(events);
    h.run_steps(1);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(2);
}

/// Ctrl+S as the window gets it: the modifier held, the key pressed and released.
fn ctrl_s_events() -> Vec<egui::Event> {
    vec![
        egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
        press(egui::Key::S, true, egui::Modifiers::COMMAND),
        press(egui::Key::S, false, egui::Modifiers::COMMAND),
    ]
}

fn press(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
}

fn click_events(pos: egui::Pos2) -> [egui::Event; 3] {
    let none = egui::Modifiers::NONE;
    [
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: none },
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: none },
    ]
}

/// A click or a key that arrives in the same frame as the save that finds the file changed does not
/// reach the map: the click on another card does not select it (Ctrl+S), and the Tab typed with the
/// toolbar's Save creates no card. The events of each case go in ONE frame (`one_frame`).
///
/// What it guards: the map drawn held in that frame (`page`: disabled, keys suspended); without it the
/// click selects the card and the test fails. What it does not: the frame's keys being dropped
/// (`raise_conflict`) - the hold already keeps them from the map, so the test passes without that.
#[test]
fn the_frame_that_asks_gives_the_map_nothing() {
    let dir = scratch("frame");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    another_program_writes(&path);
    let children: Vec<String> = {
        let map = &h.state().editor.doc.map;
        let root = map.root_id().expect("root").to_string();
        map.children(&root).iter().map(|n| n.id.clone()).collect()
    };
    let (first, second) = (children[0].clone(), children[1].clone());
    for event in click_events(card_center(&h, &first)) {
        h.event(event);
    }
    h.run_steps(3);
    assert_eq!(h.state().editor.selected.as_deref(), Some(first.as_str()), "the click selects the card");

    // Ctrl+S and a click on another card, one frame.
    let other = card_center(&h, &second);
    h.event(egui::Event::PointerMoved(other));
    h.run_steps(1);
    let mut events = ctrl_s_events();
    events.extend(click_events(other).into_iter().skip(1));
    one_frame(&mut h, events);
    assert!(h.state().conflict_open(), "Ctrl+S did not ask");
    assert_eq!(h.state().editor.selected.as_deref(), Some(first.as_str()), "the click of the same frame selected a card");
    key(&mut h, egui::Key::Escape);
    assert!(!h.state().conflict_open());

    // The toolbar's Save and a Tab, one frame: the Tab would create a child of the selected card.
    let before = h.state().editor.doc.map.nodes.len();
    let save = h.get_by_label("Save").rect().center();
    h.event(egui::Event::PointerMoved(save));
    h.run_steps(1);
    let mut events: Vec<egui::Event> = click_events(save).into_iter().skip(1).collect();
    events.extend([press(egui::Key::Tab, true, egui::Modifiers::NONE), press(egui::Key::Tab, false, egui::Modifiers::NONE)]);
    one_frame(&mut h, events);
    assert!(h.state().conflict_open(), "the toolbar's Save did not ask");
    let editor = &h.state().editor;
    assert_eq!(editor.doc.map.nodes.len(), before, "the Tab of the same frame created a card");
    assert!(editor.editing.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The palette reads Enter wherever the focus is: its Save that finds the file changed closes it, so
/// the Enter that ran the command does not also answer the dialog.
#[test]
fn the_palettes_save_closes_the_palette() {
    let dir = scratch("palette");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);
    h.state_mut().show_for_test(Shell::Palette);
    h.run_steps(2);
    h.event(egui::Event::Text("file.save".into()));
    h.run_steps(2);
    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, "file.save");
    h.run_steps(3);
    assert!(h.state().conflict_open());
    assert!(!h.state().palette_open(), "the palette stayed open over the dialog");
    key(&mut h, egui::Key::ArrowDown);
    assert!(h.state().conflict_open(), "an arrow answered the dialog");
    assert!(h.state().pickers_for_test().asked_for_test().is_empty());
    assert_eq!(std::fs::read(&path).expect("read"), theirs);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Closing the window: Save in the unsaved-changes prompt finds the file changed and asks; Cancel
/// keeps the window open with the edits, and a close asked again meanwhile puts no second dialog up.
/// Overwrite then lets the close through, after writing.
#[test]
fn a_close_waits_for_the_answer() {
    let dir = scratch("close");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);
    let ctx = h.ctx.clone();
    h.state_mut().os_close_request_for_test(&ctx);
    h.run_steps(3);
    assert!(h.state().close_confirming(), "the unsaved-changes prompt is up");
    h.get_all_by_label("Save").last().expect("the prompt's Save").click();
    h.run_steps(3);
    assert!(h.state().conflict_open(), "Save before the close did not check the file");
    assert!(!h.state().close_confirming(), "two dialogs");

    h.state_mut().os_close_request_for_test(&ctx);
    h.run_steps(3);
    assert!(!h.state().close_confirming(), "a second close put the unsaved prompt over the dialog");
    assert!(h.state().conflict_open());

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().close_allowed_for_test(), "Cancel let the close through");
    assert_eq!(std::fs::read(&path).expect("read"), theirs);
    assert!(h.state().editor.doc.dirty);

    // Asked again: the same prompt, and this time Overwrite.
    h.state_mut().os_close_request_for_test(&ctx);
    h.run_steps(3);
    assert!(h.state().close_confirming(), "the close is not stuck");
    h.get_all_by_label("Save").last().expect("the prompt's Save").click();
    h.run_steps(3);
    h.get_by_label("Overwrite").click();
    h.run_steps(3);
    assert!(h.state().close_allowed_for_test(), "the close did not go on after the overwrite");
    assert!(texts_on_disk(&path).contains(&"Mine".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// New map with unsaved edits: Save finds the file changed and asks; Cancel keeps the map as it is,
/// Overwrite writes it and lets the new map in.
#[test]
fn a_new_map_waits_for_the_answer() {
    let dir = scratch("new");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);
    ctrl(&mut h, egui::Key::N);
    assert!(h.state().replace_confirming());
    h.get_all_by_label("Save").last().expect("the prompt's Save").click();
    h.run_steps(3);
    assert!(h.state().conflict_open());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(root_text(&h), "Mine", "Cancel let the new map in");
    assert!(h.state().editor.doc.dirty);
    assert_eq!(std::fs::read(&path).expect("read"), theirs);

    ctrl(&mut h, egui::Key::N);
    h.get_all_by_label("Save").last().expect("the prompt's Save").click();
    h.run_steps(3);
    h.get_by_label("Overwrite").click();
    h.run_steps(3);
    assert!(texts_on_disk(&path).contains(&"Mine".to_string()));
    assert_ne!(root_text(&h), "Mine", "the new map did not come in after the overwrite");
    assert!(h.state().editor.doc.path.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The file was deleted (or moved away) while the map was open: the save writes it again, with no
/// question, and says so in the message strip.
#[test]
fn a_deleted_file_is_written_again_and_said() {
    let dir = scratch("deleted");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    std::fs::remove_file(&path).expect("deleted by another program");
    ctrl(&mut h, egui::Key::S);
    assert!(!h.state().conflict_open());
    assert!(texts_on_disk(&path).contains(&"Mine".to_string()), "the file was not written again");
    assert!(h.query_by_label_contains("mapa.tmind was no longer on disk").is_some(), "the save did not say it");
    assert!(h.state().error.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The file's folder is gone: the app cannot tell what happened, so it writes nothing and says why
/// in the error strip.
#[test]
fn a_file_that_cannot_be_checked_is_not_written() {
    let dir = scratch("folder");
    std::fs::create_dir_all(dir.join("sub")).expect("sub");
    let (app, path) = opened(&dir.join("sub"), "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    std::fs::remove_dir_all(dir.join("sub")).expect("the folder goes");
    ctrl(&mut h, egui::Key::S);
    assert!(!h.state().conflict_open());
    assert!(!path.exists(), "the save wrote");
    assert!(h.state().error.as_deref().is_some_and(|e| e.starts_with("the map could not be saved")), "{:?}", h.state().error);
    assert!(h.state().editor.doc.dirty);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The dialog dismissed, the keyboard goes back to where it was: the map's canvas, after a click on
/// a card.
#[test]
fn the_keyboard_goes_back_to_the_map() {
    let dir = scratch("focus");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    let canvas = h.state().editor.map_widgets()[0];
    h.ctx.memory_mut(|m| m.request_focus(canvas));
    h.run_steps(2);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(canvas));
    edit(&mut h, "Mine");
    another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    assert_ne!(h.ctx.memory(|m| m.focused()), Some(canvas), "the dialog did not take the keyboard");
    key(&mut h, egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(canvas), "the keyboard did not go back to the map");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The AI's answers wait while the dialog is up (they would change the map being decided about), and
/// the control channel refuses what changes the map or its file; reading still answers.
#[test]
fn the_ai_and_agents_wait_behind_the_dialog() {
    let dir = scratch("agents");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().editor.hold_map, "the AI's answers are not held");
    let before = h.state().editor.doc.map.nodes.len();
    let ctx = h.ctx.clone();
    let refused = h.state_mut().live_exec_for_test(&ctx, "edit.child", &json!({"text": "from an agent"}));
    assert!(refused.as_ref().is_err_and(|e| e.contains("waits")), "{refused:?}");
    let refused = h.state_mut().live_exec_for_test(&ctx, "file.save", &json!({"overwrite": true}));
    assert!(refused.is_err(), "an agent's save went through behind the dialog");
    assert!(h.state_mut().live_exec_for_test(&ctx, "doc.inspect", &json!({})).is_ok(), "reading is refused");
    assert_eq!(h.state().editor.doc.map.nodes.len(), before);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().editor.hold_map, "the AI stays held after the dialog");
    assert!(h.state_mut().live_exec_for_test(&ctx, "edit.child", &json!({"text": "from an agent"})).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent's `file.save` checks the map's own file as the window does: refused, with the file left
/// as it is, unless it says `overwrite`. `file.save_as` names its file and writes.
#[test]
fn an_agents_save_checks_the_file_too() {
    let dir = scratch("agent-save");
    let path = dir.join("mapa.tmind");
    let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    localmindmap_io::save(&map, &path).expect("on disk");
    let mut session = crate::automation::session::Session::new(None);
    let shown = path.display().to_string();
    session.exec("file.open", &json!({"path": shown})).expect("open");
    session.exec("edit.child", &json!({"text": "from the agent"})).expect("edit");
    let theirs = another_program_writes(&path);

    let refused = session.exec("file.save", &json!({}));
    assert!(refused.as_ref().is_err_and(|e| e.contains("changed on disk")), "{refused:?}");
    assert_eq!(std::fs::read(&path).expect("read"), theirs, "the refused save wrote");
    let written = session.exec("file.save", &json!({"overwrite": true})).expect("overwrite");
    assert_eq!(written["state"]["dirty"], json!(false));
    assert!(texts_on_disk(&path).contains(&"from the agent".to_string()));

    std::fs::remove_file(&path).expect("deleted");
    session.exec("edit.child", &json!({"text": "again"})).expect("edit");
    let recreated = session.exec("file.save", &json!({})).expect("a deleted file is written again");
    assert_eq!(recreated["recreated"], json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A recovered map saves to its original file through the same check, against what the crashed
/// window had read there: changed since, the save asks.
#[test]
fn a_recovered_map_checks_its_original_file() {
    let dir = scratch("recovered");
    let root = dir.join("recovery");
    let original = dir.join("plan.tmind");
    let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    localmindmap_io::save(&map, &original).expect("on disk");
    let (_, stamp) = localmindmap_io::load_stamped(&original).expect("read");
    let store = crate::recovery::Store::open(root.clone()).expect("a session");
    let mut lost = map.clone();
    let id = lost.root_id().map(str::to_string).expect("root");
    lost.add_child(&id, "never saved", None);
    store.write_copy(&lost, Some(&original), Some(stamp), crate::recovery::now_secs()).expect("the copy");
    drop(store);
    let theirs = another_program_writes(&original);

    let mut window = LocalApp::for_test(
        craft_window::Frame::Desktop,
        Prefs { language: "en".into(), theme: ThemeMode::Light.id().to_string(), check_updates_at_startup: true },
        crate::edit::new_document(),
        ThemeMode::Light,
    );
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window, MEDIUM);
    h.get_by_label("Recover").click();
    h.run_steps(3);
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open(), "the recovered map wrote over a file changed since the crash");
    assert_eq!(std::fs::read(&original).expect("read"), theirs);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    h.state_mut().shutdown_recovery();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The dialog fits the window's minimum width and the medium one, in every language of the catalog
/// (the long labels), both themes and both frames.
#[test]
fn the_dialog_fits_in_every_language() {
    for frame in [craft_window::Frame::Desktop, craft_window::Frame::App(craft_window::Layout::default())] {
        for (language, variant) in ["en", "pt-br", "es", "ja"].into_iter().flat_map(|l| [(l, Shell::Conflict), (l, Shell::ConflictUnknown)]) {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                for size in [NARROW, MEDIUM] {
                    // Built in English and switched after the first frame, the way a person changes it in Settings.
                    let app = LocalApp::for_test(
                        frame.clone(),
                        Prefs { language: "en".into(), theme: mode.id().to_string(), check_updates_at_startup: true },
                        crate::edit::new_document(),
                        mode,
                    );
                    let mut h = harness_with(app, size, true);
                    h.state_mut().set_language_for_test(language);
                    h.state_mut().show_for_test(variant);
                    h.run_steps(4);
                    let dialog = h
                        .root()
                        .children_recursive()
                        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Dialog)
                        .expect("the dialog is in the tree");
                    let label = dialog.accesskit_node().label().unwrap_or_default();
                    assert!(!label.is_empty(), "{language}: the dialog has no name");
                    for node in dialog.children_recursive() {
                        let Some(rect) = node.accesskit_node().bounding_box() else { continue };
                        assert!(
                            rect.x0 >= -0.5 && rect.x1 <= f64::from(size.x) + 0.5 && rect.y0 >= -0.5 && rect.y1 <= f64::from(size.y) + 0.5,
                            "{language} {size:?}: {:?} {:?} leaves the window: {rect:?}",
                            node.accesskit_node().role(),
                            node.accesskit_node().label(),
                        );
                    }
                    let buttons = dialog.children_recursive().filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).count();
                    assert_eq!(buttons, 3, "{language}: the dialog has its three buttons");
                }
            }
        }
    }
}

/// The updater closing to install while the dialog is up: the close is dropped (the dialog asks for a
/// decision first), and after Cancel the next close from the updater asks as usual - nothing stuck.
#[test]
fn the_updaters_close_behind_the_dialog_leaves_nothing_stuck() {
    let dir = scratch("updater");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    let ctx = h.ctx.clone();
    h.state_mut().request_close_for_test(&ctx);
    h.run_steps(3);
    assert!(h.state().conflict_open() && !h.state().close_confirming(), "the close put a second question up");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().conflict_open() && !h.state().close_confirming() && !h.state().close_allowed_for_test());

    h.state_mut().request_close_for_test(&ctx);
    h.run_steps(3);
    assert!(h.state().close_confirming(), "the next close did not ask: the guard is stuck");
    h.get_by_label("Don't save").click();
    h.run_steps(3);
    assert!(h.state().close_allowed_for_test(), "Don't save did not let the close through");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The older questions are modal too: with the unsaved-changes prompt or the recovery question up,
/// the window's shortcuts (save, open, new map, the palette) wait.
#[test]
fn the_window_shortcuts_wait_behind_the_other_questions() {
    for what in [Shell::Unsaved, Shell::Recover] {
        let dir = scratch(&format!("{what:?}").to_lowercase());
        let (app, path) = opened(&dir, "en");
        let mut h = harness(app, MEDIUM);
        edit(&mut h, "Mine");
        let before = std::fs::read(&path).expect("read");
        h.state_mut().show_for_test(what);
        h.run_steps(3);
        for pressed in [egui::Key::S, egui::Key::O, egui::Key::N, egui::Key::K] {
            ctrl(&mut h, pressed);
        }
        assert_eq!(std::fs::read(&path).expect("read"), before, "{what:?}: Ctrl+S saved behind the question");
        assert!(!h.state().palette_open(), "{what:?}: Ctrl+K opened the palette behind the question");
        assert!(!h.state().replace_confirming(), "{what:?}: Ctrl+N or Ctrl+O put a second question up");
        assert!(h.state().pickers_for_test().asked_for_test().is_empty(), "{what:?}: a picker opened behind the question");
        assert_eq!(root_text(&h), "Mine");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// An agent's `file.save` naming the map's own file in another spelling - other letter case (on
/// Windows, where the names are the same file), the `\\?\` prefix, a relative path - is still the
/// map's own file: the save checks it and is refused.
#[test]
fn an_agents_save_with_another_spelling_of_the_file_still_checks_it() {
    let dir = scratch("spelling");
    let path = dir.join("mapa.tmind");
    let mut spellings: Vec<String> = relative_to_here(&path).into_iter().collect();
    if cfg!(windows) {
        spellings.push(dir.join("MAPA.tmind").display().to_string());
        spellings.push(format!("\\\\?\\{}", path.display()));
    }
    for spelling in spellings {
        let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
        localmindmap_io::save(&map, &path).expect("on disk");
        let mut session = crate::automation::session::Session::new(None);
        session.exec("file.open", &json!({"path": path.display().to_string()})).expect("open");
        session.exec("edit.child", &json!({"text": "from the agent"})).expect("edit");
        let theirs = another_program_writes(&path);
        let outcome = session.exec("file.save", &json!({"path": spelling}));
        assert!(outcome.as_ref().is_err_and(|e| e.contains("changed on disk")), "{spelling}: {outcome:?}");
        assert_eq!(std::fs::read(&path).expect("read"), theirs, "{spelling}: the other program's file was replaced");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `path` relative to the current directory, when both are on one volume.
fn relative_to_here(path: &Path) -> Option<String> {
    let here = std::env::current_dir().ok()?;
    let (here, there): (Vec<_>, Vec<_>) = (here.components().collect(), path.components().collect());
    if here.first() != there.first() {
        return None;
    }
    let common = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
    let mut relative = PathBuf::new();
    for _ in common..here.len() {
        relative.push("..");
    }
    for part in &there[common..] {
        relative.push(part);
    }
    Some(relative.display().to_string())
}

/// A Save As picker is already open (the system picker does not block the window) when "Save a
/// copy…" is chosen: no second picker can open, so the dialog stays and says so, and the first
/// picker's answer - waiting behind the dialog - then does what it was asked for (Save As), never
/// opening the picked file in place of the unsaved map.
#[test]
fn save_a_copy_with_a_picker_already_open_keeps_the_dialog() {
    let dir = scratch("copy-busy");
    let (app, path) = opened(&dir, "en");
    let other = dir.join("other.tmind");
    let mut other_map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    let root = other_map.root_id().map(str::to_string).expect("root");
    other_map.set_text(&root, "OTHER FILE");
    localmindmap_io::save(&other_map, &other).expect("other");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "MY UNSAVED WORK");
    another_program_writes(&path);

    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S);
    h.run_steps(3);
    assert_eq!(h.state().pickers_for_test().asked_for_test().len(), 1, "the Save As picker");
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open());
    h.get_by_label("Save a copy…").click();
    h.run_steps(3);
    assert!(h.state().conflict_open(), "the dialog went with no picker to answer it");
    assert!(h.query_by_label_contains("A file dialog is already open").is_some(), "the dialog does not say why");

    h.state().pickers_for_test().answer_for_test(Some(other.clone()));
    h.run_steps(3);
    assert_eq!(root_text(&h), "MY UNSAVED WORK", "the answer was used behind the dialog");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(root_text(&h), "MY UNSAVED WORK", "the unsaved map was replaced by the picked file");
    let other_root = localmindmap_io::load(&other).ok().and_then(|m| m.root().map(|n| n.text.clone()));
    assert_eq!(other_root.as_deref(), Some("MY UNSAVED WORK"), "the Save As answer did not save");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A key typed in a card and not confirmed yet is part of what Save saves: Ctrl+S confirms the draft
/// first. With the file changed on disk the draft is in the map the dialog asks about, and nothing
/// is confirmed behind the dialog afterwards.
#[test]
fn save_confirms_the_draft_of_a_card_first() {
    for changed in [false, true] {
        let dir = scratch(if changed { "draft-changed" } else { "draft" });
        let (app, path) = opened(&dir, "en");
        let mut h = harness(app, MEDIUM);
        let root = h.state().editor.doc.root_id().expect("root");
        h.state_mut().editor_mut().begin_edit(&root);
        h.run_steps(3);
        h.event(egui::Event::Text("DRAFT".into()));
        h.run_steps(3);
        if changed {
            another_program_writes(&path);
        }
        ctrl(&mut h, egui::Key::S);
        assert!(h.state().editor.editing.is_none(), "changed={changed}: the card is still being edited");
        assert!(root_text(&h).contains("DRAFT"), "changed={changed}: the draft is not in the map");
        if changed {
            assert!(h.state().conflict_open());
            assert!(h.state().editor.doc.dirty);
            assert!(!texts_on_disk(&path).iter().any(|t| t.contains("DRAFT")));
        } else {
            assert!(texts_on_disk(&path).iter().any(|t| t.contains("DRAFT")), "Ctrl+S saved without the draft");
            assert!(!h.state().editor.doc.dirty);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A click on the toolbar in the same frame as the Ctrl+S that finds the file changed does nothing
/// behind the dialog: no second question, no picker. The press and the release go in the frame of the
/// Ctrl+S (`one_frame`); the pointer is moved there a frame before, as a real mouse is.
///
/// What it guards: the toolbar drawn disabled behind the dialog (`page`); without it New map puts a
/// second question up and the test fails. What it does not: the menus and the top bar's buttons,
/// disabled the same way; it clicks only the toolbar.
#[test]
fn the_frame_that_asks_gives_the_bars_nothing() {
    for button in ["New map", "Save As…", "Open…"] {
        let dir = scratch("bars");
        let (app, path) = opened(&dir, "en");
        let mut h = harness(app, MEDIUM);
        edit(&mut h, "Mine");
        another_program_writes(&path);
        let at = h.get_all_by_label(button).next().expect("the toolbar's button").rect().center();
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(1);
        // The click alone does act (so the check below means something): a question or a picker.
        for event in click_events(at).into_iter().skip(1) {
            h.event(event);
        }
        h.run_steps(3);
        let acted = h.state().replace_confirming() || !h.state().pickers_for_test().asked_for_test().is_empty();
        assert!(acted, "{button}: the click alone did nothing");
        if h.state().replace_confirming() {
            h.get_by_label("Cancel").click();
            h.run_steps(3);
        }
        h.state().pickers_for_test().answer_for_test(None);
        h.state().pickers_for_test().clear_asked_for_test();
        h.run_steps(3);
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(1);
        let mut events = ctrl_s_events();
        events.extend(click_events(at).into_iter().skip(1));
        one_frame(&mut h, events);
        assert!(h.state().conflict_open(), "{button}: Ctrl+S did not ask");
        assert!(!h.state().replace_confirming(), "{button}: a second question waits behind the dialog");
        assert!(h.state().pickers_for_test().asked_for_test().is_empty(), "{button}: a picker opened behind the dialog");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A map recovered from a copy that did not keep what its file held: the app cannot tell whether
/// another program changed the file, and the dialog says that, not that it changed.
#[test]
fn a_recovered_map_without_a_stamp_says_it_cannot_tell() {
    let dir = scratch("no-stamp");
    let root = dir.join("recovery");
    let original = dir.join("plan.tmind");
    let map = localmindmap_io::parse(FIXTURE).expect("the fixture opens");
    localmindmap_io::save(&map, &original).expect("on disk");
    let store = crate::recovery::Store::open(root.clone()).expect("a session");
    store.write(&map, Some(&original), crate::recovery::now_secs()).expect("a copy without a stamp");
    drop(store);
    let mut window = LocalApp::for_test(
        craft_window::Frame::Desktop,
        Prefs { language: "en".into(), theme: ThemeMode::Light.id().to_string(), check_updates_at_startup: true },
        crate::edit::new_document(),
        ThemeMode::Light,
    );
    window.attach_recovery_for_test(root.clone());
    let mut h = harness(window, MEDIUM);
    h.get_by_label("Recover").click();
    h.run_steps(3);
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open());
    assert!(h.query_by_label_contains("cannot tell").is_some(), "the dialog says the file changed, which the app does not know");
    assert!(h.query_by_label_contains("was changed by another program").is_none());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    h.state_mut().shutdown_recovery();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Exports go on through the control channel while the dialog is up: they change neither the map
/// nor its file.
#[test]
fn an_agents_export_goes_on_behind_the_dialog() {
    let dir = scratch("export");
    let (app, path) = opened(&dir, "en");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    let ctx = h.ctx.clone();
    let out = dir.join("out.md");
    let exported = h.state_mut().live_exec_for_test(&ctx, "file.export.0", &json!({"path": out.display().to_string()}));
    assert!(exported.is_ok(), "{exported:?}");
    assert!(out.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Save As picker was finished while the dialog was up (its answer waits behind it): "Save a
/// copy…" writes the copy there, and the dialog goes. It does not claim a picker is still open.
#[test]
fn a_finished_save_as_answers_save_a_copy() {
    let dir = scratch("finished-save-as");
    let (app, path) = opened(&dir, "en");
    let copy = dir.join("copy.tmind");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    let theirs = another_program_writes(&path);
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S);
    h.run_steps(3);
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open());
    h.state().pickers_for_test().answer_for_test(Some(copy.clone()));
    h.run_steps(3);
    h.get_by_label("Save a copy…").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("A file dialog is already open").is_none(), "no picker is open");
    assert!(!h.state().conflict_open(), "the waiting answer was the copy's");
    assert_eq!(texts_on_disk(&copy).first().map(String::as_str), Some("Mine"));
    assert_eq!(std::fs::read(&path).expect("read"), theirs, "the other program's file stays");
    assert!(h.state().pickers_for_test().asked_for_test().len() == 1, "a second picker opened");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An export picker finished behind the dialog is written as it would have been, and "Save a copy…"
/// then opens its own picker.
#[test]
fn a_finished_export_is_written_and_save_a_copy_asks() {
    let dir = scratch("finished-export");
    let (app, path) = opened(&dir, "en");
    let out = dir.join("out.md");
    let mut h = harness(app, MEDIUM);
    edit(&mut h, "Mine");
    another_program_writes(&path);
    let ctx = h.ctx.clone();
    assert!(h.state_mut().ask_export_for_test(&ctx, crate::edit::ExportKind::Markdown));
    h.run_steps(2);
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open());
    h.state().pickers_for_test().clear_asked_for_test();
    h.state().pickers_for_test().answer_for_test(Some(out.clone()));
    h.run_steps(3);
    h.get_by_label("Save a copy…").click();
    h.run_steps(3);
    assert!(std::fs::read_to_string(&out).is_ok_and(|text| text.contains("Mine")), "the export was not written");
    assert!(!h.state().conflict_open());
    assert_eq!(h.state().pickers_for_test().asked_for_test().len(), 1, "Save a copy did not ask where");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A map picked in the Open window while the dialog was up waits: "Save a copy…" says so, and
/// after Cancel the edited map is not replaced without asking.
#[test]
fn a_map_picked_to_open_waits_for_the_dialog() {
    let dir = scratch("open-waits");
    let (app, path) = opened(&dir, "en");
    let other = dir.join("other.tmind");
    localmindmap_io::save(&localmindmap_io::parse(FIXTURE).expect("fixture"), &other).expect("other map");
    let mut h = harness(app, MEDIUM);
    ctrl(&mut h, egui::Key::O);
    assert_eq!(h.state().pickers_for_test().asked_for_test().len(), 1, "a clean map opens the picker at once");
    edit(&mut h, "Mine");
    another_program_writes(&path);
    ctrl(&mut h, egui::Key::S);
    assert!(h.state().conflict_open());
    h.state().pickers_for_test().answer_for_test(Some(other.clone()));
    h.run_steps(3);
    h.get_by_label("Save a copy…").click();
    h.run_steps(3);
    assert!(h.state().conflict_open(), "the dialog went with the picked map unanswered");
    assert!(h.query_by_label_contains("The map you picked to open").is_some(), "the dialog does not say why");
    assert!(h.query_by_label_contains("A file dialog is already open").is_none());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().conflict_open());
    assert_eq!(root_text(&h), "Mine", "the edited map was replaced without asking");
    assert!(h.state().replace_confirming(), "the picked map does not ask about the unsaved one");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Open picker's answer finds the map edited while the picker was open: it asks, as a dropped
/// file does, and the edits stay until the answer.
#[test]
fn an_open_answer_over_an_edited_map_asks_first() {
    let dir = scratch("open-dirty");
    let (app, _path) = opened(&dir, "en");
    let other = dir.join("other.tmind");
    let mut map = localmindmap_io::parse(FIXTURE).expect("fixture");
    let root = map.root_id().map(str::to_string).expect("root");
    map.set_text(&root, "Other");
    localmindmap_io::save(&map, &other).expect("other map");
    let mut h = harness(app, MEDIUM);
    ctrl(&mut h, egui::Key::O);
    edit(&mut h, "Mine");
    h.state().pickers_for_test().answer_for_test(Some(other.clone()));
    h.run_steps(3);
    assert_eq!(root_text(&h), "Mine", "the edits were dropped without asking");
    assert!(h.state().replace_confirming());
    h.get_by_label("Don't save").click();
    h.run_steps(3);
    assert_eq!(root_text(&h), "Other");
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Don't save" before the Open picker already answered for the edits it saw: the map picked then
/// opens without a second question. An edit made after it asks again.
#[test]
fn dont_save_before_open_is_not_asked_twice() {
    for edit_again in [false, true] {
        let dir = scratch(if edit_again { "open-discard-again" } else { "open-discard" });
        let (app, _path) = opened(&dir, "en");
        let other = dir.join("other.tmind");
        let mut map = localmindmap_io::parse(FIXTURE).expect("fixture");
        let root = map.root_id().map(str::to_string).expect("root");
        map.set_text(&root, "Other");
        localmindmap_io::save(&map, &other).expect("other map");
        let mut h = harness(app, MEDIUM);
        edit(&mut h, "Mine");
        ctrl(&mut h, egui::Key::O);
        h.get_by_label("Don't save").click();
        h.run_steps(3);
        assert_eq!(h.state().pickers_for_test().asked_for_test().len(), 1);
        if edit_again {
            edit(&mut h, "Mine again");
        }
        h.state().pickers_for_test().answer_for_test(Some(other.clone()));
        h.run_steps(3);
        assert_eq!(h.state().replace_confirming(), edit_again, "edit_again={edit_again}");
        let expected = if edit_again { "Mine again" } else { "Other" };
        assert_eq!(root_text(&h), expected);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// An agent's export cannot be written over the map's own file, however the path is spelled: the
/// map file would become a Markdown or an image the window still calls its map.
#[test]
fn an_agents_export_over_the_maps_own_file_is_refused() {
    let dir = scratch("export-own");
    let (app, path) = opened(&dir, "en");
    let before = std::fs::read(&path).expect("read");
    let mut h = harness(app, MEDIUM);
    let ctx = h.ctx.clone();
    let mut spellings = vec![path.display().to_string()];
    spellings.extend(relative_to_here(&path));
    if cfg!(windows) {
        spellings.push(path.display().to_string().to_uppercase());
    }
    for spelling in spellings {
        let answer = h.state_mut().live_exec_for_test(&ctx, "file.export.0", &json!({"path": spelling}));
        let error = answer.expect_err(&spelling);
        assert!(error.contains("the map's own file"), "{spelling}: {error}");
        assert_eq!(std::fs::read(&path).expect("read"), before, "{spelling}: the map file was written");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
