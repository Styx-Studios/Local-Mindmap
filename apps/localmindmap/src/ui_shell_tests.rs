//! What is in front of the map has the keyboard, and what is in progress is not cut: the keys and the dropped files
//! behind a card or a dialog, the text still in a field when the map is saved or closed, the work an update waits for,
//! the settings that could not be written.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use craft_icons::ThemeMode;
use craft_mcp::control_auth::testing::TestTokenDir;
use craft_update::updater::Action;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::{LocalApp, Shell};
use crate::doc::Document;
use crate::prefs::Prefs;

const FIXTURE: &str = include_str!("../../../crates/io/tests/fixtures/sepse.tmind");

/// The app over a map that is in `file`, with changes that are not when `dirty`.
fn app(file: &Path, dirty: bool) -> LocalApp {
    let mut doc = Document { map: localmindmap_io::parse(FIXTURE).expect("the fixture opens"), path: None, dirty: false, disk: None };
    doc.save(file).expect("the map's file");
    doc.dirty = dirty;
    LocalApp::for_test(
        craft_window::Frame::Desktop,
        Prefs { language: "en".into(), theme: ThemeMode::Light.id().to_string(), check_updates_at_startup: true },
        doc,
        ThemeMode::Light,
    )
}

fn map_file() -> PathBuf {
    crate::scratch::folder("shell").join("map.tmind")
}

fn harness_under(app: LocalApp, another_modal: bool) -> Harness<'static, LocalApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 760.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut LocalApp| {
            crate::i18n::set_language(&app.language());
            app.theme().apply(ui.ctx());
            app.window_input_for_test(ui.ctx());
            app.draw_for_test(ui);
            if another_modal {
                egui::Modal::new(egui::Id::unique("another modal")).show(ui.ctx(), |ui| ui.label("another"));
            }
        },
        app,
    );
    h.run_steps(3);
    h
}

fn harness(app: LocalApp) -> Harness<'static, LocalApp> {
    harness_under(app, false)
}

fn press(h: &mut Harness<'_, LocalApp>, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn write(h: &mut Harness<'_, LocalApp>, text: &str) {
    h.input_mut().events.push(egui::Event::Text(text.into()));
    h.run_steps(2);
}

/// What the keys below change: the map, its file, the selection, the question of an unsaved map, the pickers asked for
/// and the palette.
#[derive(Debug, PartialEq)]
struct Seen {
    map: String,
    saved: String,
    selected: Option<String>,
    replacing: bool,
    pickers: usize,
    palette: bool,
}

fn seen(h: &Harness<'_, LocalApp>) -> Seen {
    let app = h.state();
    Seen {
        map: localmindmap_io::to_json(&app.editor.doc.map).expect("the map"),
        saved: std::fs::read_to_string(app.editor.doc.path.as_deref().expect("its file")).expect("its file"),
        selected: app.editor.selected.clone(),
        replacing: app.replace_confirming(),
        pickers: app.pickers_for_test().asked_for_test().len(),
        palette: app.palette_open(),
    }
}

const FILE_KEYS: [(Key, Modifiers); 5] = [
    (Key::N, Modifiers::COMMAND),
    (Key::O, Modifiers::COMMAND),
    (Key::S, Modifiers::COMMAND),
    (Key::S, Modifiers::COMMAND.plus(Modifiers::SHIFT)),
    (Key::K, Modifiers::COMMAND),
];
const MAP_KEYS: [(Key, Modifiers); 7] = [
    (Key::Tab, Modifiers::NONE),
    (Key::Enter, Modifiers::NONE),
    (Key::Delete, Modifiers::NONE),
    (Key::Space, Modifiers::NONE),
    (Key::ArrowDown, Modifiers::NONE),
    (Key::ArrowUp, Modifiers::ALT),
    (Key::Z, Modifiers::COMMAND),
];

/// A window with an unsaved map, its last change made in the editor (there is something to undo), and a card in the
/// middle of its branch selected.
fn busy_window(another_modal: bool) -> Harness<'static, LocalApp> {
    let mut window = app(&map_file(), false);
    let editor = window.editor_mut();
    let root = editor.doc.root_id().expect("a root");
    let branches: Vec<String> = editor.doc.map.nodes.iter().filter(|n| n.parent_id.as_deref() == Some(root.as_str())).map(|n| n.id.clone()).collect();
    editor.begin_edit(&root);
    editor.editing.as_mut().expect("the field").draft = "changed".into();
    editor.commit_edit();
    editor.selected = branches.get(1).cloned();
    assert!(editor.selected.is_some() && editor.is_unsaved());
    harness_under(window, another_modal)
}

/// With nothing in front each of them does something: the tests below prove nothing otherwise.
#[test]
fn the_keys_act_on_the_window_with_nothing_in_front() {
    for (key, modifiers) in FILE_KEYS.into_iter().chain(MAP_KEYS) {
        let mut h = busy_window(false);
        let before = seen(&h);
        press(&mut h, key, modifiers);
        assert_ne!(seen(&h), before, "{modifiers:?} {key:?} did nothing");
    }
}

fn update_card(h: &mut Harness<'_, LocalApp>) {
    h.state_mut().offer_update_for_test();
    h.run_steps(3);
    assert!(h.state().update_prompt_open());
}

fn front(h: &mut Harness<'_, LocalApp>, what: Shell) {
    h.state_mut().show_for_test(what);
    h.run_steps(3);
}

#[test]
fn no_key_reaches_the_window_or_the_map_behind_a_card_or_a_dialog() {
    type Open = fn(&mut Harness<'_, LocalApp>);
    // Whether the front also answers Enter and Space itself (its button has the focus).
    let fronts: [(&str, Open, bool); 6] = [
        ("the update card", update_card, false),
        ("the settings", |h| front(h, Shell::Settings), false),
        ("the about", |h| front(h, Shell::About), false),
        ("the question of the close", |h| front(h, Shell::Unsaved), true),
        ("a copy to recover", |h| front(h, Shell::Recover), true),
        ("the file that changed", |h| front(h, Shell::Conflict), true),
    ];
    for (what, open, answers) in fronts {
        for (key, modifiers) in FILE_KEYS.into_iter().chain(MAP_KEYS) {
            if answers && matches!(key, Key::Enter | Key::Space) {
                continue;
            }
            let mut h = busy_window(false);
            open(&mut h);
            let before = seen(&h);
            press(&mut h, key, modifiers);
            assert_eq!(seen(&h), before, "{modifiers:?} {key:?} acted behind {what}");
        }
    }
}

/// A modal that is not the app's: nothing but the app's own care keeps the keys from the map (`craft-update` does it
/// by itself for its card).
#[test]
fn no_key_reaches_the_map_behind_another_modal() {
    for (key, modifiers) in FILE_KEYS.into_iter().chain(MAP_KEYS) {
        let mut h = busy_window(true);
        let before = seen(&h);
        press(&mut h, key, modifiers);
        assert_eq!(seen(&h), before, "{modifiers:?} {key:?} acted behind a modal");
    }
}

/// The settings are a window, which the app closes on Esc by itself; not the Esc of a modal over it.
#[test]
fn esc_does_not_close_the_settings_behind_another_modal() {
    let mut h = busy_window(true);
    front(&mut h, Shell::Settings);
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().settings_or_about_open());
}

/// The palette's own keys are its own; the others don't act on what is behind it.
#[test]
fn no_file_key_acts_behind_the_palette_and_ctrl_k_closes_it() {
    for (key, modifiers) in FILE_KEYS.into_iter().filter(|(key, _)| *key != Key::K) {
        let mut h = busy_window(false);
        front(&mut h, Shell::Palette);
        let before = seen(&h);
        press(&mut h, key, modifiers);
        assert_eq!(seen(&h), before, "{modifiers:?} {key:?} acted behind the palette");
    }
    let mut h = busy_window(false);
    press(&mut h, Key::K, Modifiers::COMMAND);
    assert!(h.state().palette_open());
    press(&mut h, Key::K, Modifiers::COMMAND);
    assert!(!h.state().palette_open());
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn a_file_dropped_behind_a_card_opens_nothing() {
    let other = map_file();
    localmindmap_io::save(&localmindmap_model::MindMap::new("Other", "Other"), &other).expect("the other map");
    let title = |h: &Harness<'_, LocalApp>| h.state().editor.doc.map.title().to_owned();
    for what in ["nothing", "the update card", "the settings", "the palette", "a note"] {
        let mut h = harness(app(&map_file(), false));
        match what {
            "the update card" => update_card(&mut h),
            "the settings" => front(&mut h, Shell::Settings),
            "the palette" => front(&mut h, Shell::Palette),
            "a note" => {
                let root = h.state().editor.doc.root_id().expect("a root");
                h.state_mut().editor_mut().open_note(&root);
                h.run_steps(3);
            }
            _ => {}
        }
        h.input_mut().dropped_files.push(std::sync::Arc::new(Dropped(other.clone())));
        h.run_steps(3);
        assert_eq!(title(&h) == "Other", what == "nothing", "dropped behind {what}");
    }
}

/// A card that comes up over the open palette has the keyboard: `Esc` closes the card and leaves the palette.
#[test]
fn the_update_card_takes_the_keys_from_the_palette_and_the_settings() {
    let mut h = busy_window(false);
    front(&mut h, Shell::Palette);
    update_card(&mut h);
    let before = seen(&h);
    press(&mut h, Key::K, Modifiers::COMMAND);
    assert_eq!(seen(&h), before, "Ctrl+K acted behind the card");
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!h.state().update_prompt_open() && h.state().palette_open());

    let mut h = busy_window(false);
    front(&mut h, Shell::Settings);
    update_card(&mut h);
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!h.state().update_prompt_open() && h.state().settings_or_about_open());
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!h.state().settings_or_about_open());
}

/// A card that comes up while the person types takes the typing, and what was typed before is not lost.
#[test]
fn a_field_behind_the_update_card_takes_no_text_and_loses_none() {
    for note in [false, true] {
        let mut h = harness(app(&map_file(), false));
        if note {
            type_in_the_note(&mut h, "before");
        } else {
            type_in_the_card(&mut h, "before");
        }
        update_card(&mut h);
        write(&mut h, "after");
        press(&mut h, Key::Enter, Modifiers::NONE);
        let map = h.state().editor.map_with_drafts();
        let node = map.root().expect("a root");
        let typed = if note { node.note.as_deref().unwrap_or_default() } else { node.text.as_str() };
        assert_eq!(typed, "before", "a note: {note}");
    }
}

/// The Settings and the About are windows beside the map, not over it: the card's field, which has the keyboard, keeps
/// its Enter and its Esc, and the window stays open.
#[test]
fn a_card_keeps_its_enter_and_esc_beside_the_settings_and_the_about() {
    for window in [Shell::Settings, Shell::About] {
        for (key, confirmed) in [(Key::Enter, true), (Key::Escape, false)] {
            let mut h = harness(app(&map_file(), false));
            let before = h.state().editor.doc.map.root().expect("a root").text.clone();
            front(&mut h, window);
            type_in_the_card(&mut h, "typed");
            press(&mut h, key, Modifiers::NONE);
            let expected = if confirmed { "typed" } else { before.as_str() };
            assert_eq!(h.state().editor.doc.map.root().expect("a root").text, expected, "{key:?}");
            assert!(h.state().editor.editing.is_none(), "{key:?} left the field open");
            assert!(h.state().settings_or_about_open(), "{key:?} was the field's, and closed the window too");
        }
    }
}

/// The same for the card menu's Esc.
#[test]
fn the_card_menu_keeps_its_esc_beside_the_settings_and_the_about() {
    for window in [Shell::Settings, Shell::About] {
        let mut h = harness(app(&map_file(), false));
        front(&mut h, window);
        open_the_card_menu(&mut h);
        press(&mut h, Key::Escape, Modifiers::NONE);
        assert!(h.state().editor.menu.is_none(), "Esc left the menu open");
        assert!(h.state().settings_or_about_open(), "the menu's Esc closed the window too");
        press(&mut h, Key::Escape, Modifiers::NONE);
        assert!(!h.state().settings_or_about_open());
    }
}

/// A modal takes the keyboard, and the Esc or the Enter that answers it says nothing about the text behind it: it is
/// neither confirmed nor given up, and the person goes on typing where they were.
#[test]
fn a_modal_neither_confirms_nor_gives_up_the_text_of_a_card() {
    type Open = fn(&mut Harness<'_, LocalApp>);
    let fronts: [(&str, Open); 2] = [
        ("the update card", update_card),
        ("the question of the close", |h| {
            let ctx = h.ctx.clone();
            h.state_mut().request_close_for_test(&ctx);
            h.run_steps(3);
            assert!(h.state().close_confirming());
        }),
    ];
    for (what, open) in fronts {
        let mut h = harness(app(&map_file(), false));
        let before = h.state().editor.doc.map.clone();
        type_in_the_card(&mut h, "typed");
        open(&mut h);
        press(&mut h, Key::Escape, Modifiers::NONE);
        // The question has no Esc of its own; egui takes the focus from every widget all the same.
        if h.state().close_confirming() {
            h.get_by_label("Cancel").click();
            h.run_steps(3);
        }
        assert!(!h.state().update_prompt_open() && !h.state().close_confirming(), "{what} is still there");
        assert_eq!(h.state().editor.doc.map, before, "{what} put the text in the map");
        assert_eq!(h.state().editor.editing.as_ref().map(|editing| editing.draft.as_str()), Some("typed"), "{what}");
        assert!(h.ctx.text_edit_focused(), "the field has the keyboard back after {what}");
        // After the text, not over it.
        write(&mut h, " on");
        assert_eq!(h.state().editor.editing.as_ref().map(|editing| editing.draft.as_str()), Some("typed on"), "{what}");
        press(&mut h, Key::Escape, Modifiers::NONE);
        assert!(h.state().editor.editing.is_none() && h.state().editor.doc.map == before, "the text was given up after {what}");
    }

    let mut h = harness(app(&map_file(), false));
    open_the_card_menu(&mut h);
    update_card(&mut h);
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!h.state().update_prompt_open() && h.state().editor.menu.is_some(), "one Esc closed the card and the menu");
}

/// A key held down over a modal is the modal's until it is let go: its repeats neither give up nor confirm the text
/// behind it, nor write in it.
#[test]
fn a_key_held_over_a_modal_does_nothing_to_the_text_of_a_card() {
    type Open = fn(&mut Harness<'_, LocalApp>);
    let fronts: [(&str, Key, Open); 3] = [
        ("the update card", Key::Escape, update_card),
        ("a copy to recover", Key::Escape, |h| front(h, Shell::Recover)),
        ("the question of the close", Key::Enter, |h| {
            let ctx = h.ctx.clone();
            h.state_mut().request_close_for_test(&ctx);
            h.run_steps(3);
            h.get_by_label("Cancel").focus();
            h.run_steps(2);
        }),
    ];
    for (what, key, open) in fronts {
        let mut h = harness(app(&map_file(), false));
        let before = h.state().editor.doc.map.clone();
        type_in_the_card(&mut h, "typed");
        open(&mut h);
        let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        // egui itself tells the repeats: a key that is down goes down again.
        for _ in 0..12 {
            h.input_mut().events.push(event(true));
            h.run_steps(1);
        }
        assert!(!h.state().update_prompt_open() && h.query_by_label("Recover").is_none() && !h.state().close_confirming(), "{what} is still there");
        h.input_mut().events.push(event(false));
        h.run_steps(3);
        assert_eq!(h.state().editor.editing.as_ref().map(|editing| editing.draft.as_str()), Some("typed"), "{what}");
        assert_eq!(h.state().editor.doc.map, before, "{what}");
        assert!(h.ctx.text_edit_focused(), "the field has the keyboard back after {what}");
        press(&mut h, Key::Enter, Modifiers::NONE);
        assert_eq!(h.state().editor.doc.map.root().expect("a root").text, "typed", "a new press is the field's");
    }
}

/// The palette reads Enter wherever the focus is: a question of the window takes its place, so the Enter that answers
/// the question runs no command.
#[test]
fn a_question_takes_the_place_of_the_palette() {
    let mut h = busy_window(false);
    front(&mut h, Shell::Palette);
    let ctx = h.ctx.clone();
    h.state_mut().request_close_for_test(&ctx);
    h.run_steps(3);
    assert!(h.state().close_confirming() && !h.state().palette_open());
}

// ---- the text still in a field -----------------------------------------------------------------

fn root(h: &Harness<'_, LocalApp>) -> String {
    h.state().editor.doc.root_id().expect("a root")
}

/// The map as its file has it.
fn saved(h: &Harness<'_, LocalApp>) -> localmindmap_model::MindMap {
    localmindmap_io::load(h.state().editor.doc.path.as_deref().expect("a file")).expect("the saved map")
}

fn type_in_the_card(h: &mut Harness<'_, LocalApp>, words: &str) {
    let root = root(h);
    h.state_mut().editor_mut().begin_edit(&root);
    h.run_steps(3);
    // The field opens with its text selected.
    write(h, words);
    assert!(h.ctx.text_edit_focused(), "the field has the keyboard");
}

fn type_in_the_note(h: &mut Harness<'_, LocalApp>, words: &str) {
    let root = root(h);
    h.state_mut().editor_mut().open_note(&root);
    h.run_steps(3);
    // Over the note the card has.
    press(h, Key::A, Modifiers::COMMAND);
    write(h, words);
    assert!(h.ctx.text_edit_focused(), "the field has the keyboard");
}

fn open_the_card_menu(h: &mut Harness<'_, LocalApp>) {
    let node = root(h);
    h.state_mut().editor_mut().menu = Some(crate::edit::MenuState { node, at: egui::pos2(20.0, 120.0) });
    h.run_steps(3);
}

/// Help is a window to read beside the map, and it lists Ctrl+S: the two saves work with it open, and nothing else
/// does. With another window of the map's open over it they wait, as without it.
#[test]
fn the_two_saves_work_with_the_help_open() {
    for (key, modifiers) in FILE_KEYS {
        let mut h = busy_window(false);
        h.state_mut().editor_mut().help_open = true;
        h.run_steps(3);
        let before = seen(&h);
        press(&mut h, key, modifiers);
        assert_eq!(seen(&h) != before, key == Key::S, "{modifiers:?} {key:?}");
        assert!(h.state().editor.help_open);
    }
    let mut h = busy_window(false);
    let selected = h.state().editor.selected.clone().expect("a card");
    h.state_mut().editor_mut().help_open = true;
    h.state_mut().editor_mut().open_move_to(&selected);
    h.run_steps(3);
    press(&mut h, Key::S, Modifiers::COMMAND);
    assert!(h.state().editor.is_unsaved(), "saved behind Move to…");
}

/// Undo and Redo close the note window: what is typed in it goes in the history first, so it can come back.
#[test]
fn undo_with_a_note_open_loses_nothing() {
    let note = |h: &Harness<'_, LocalApp>| h.state().editor.doc.map.root().expect("a root").note.clone();
    let mut h = harness(app(&map_file(), false));
    let before = note(&h);
    type_in_the_note(&mut h, "typed in the note");
    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, "edit.undo");
    assert_eq!(note(&h), before);
    h.state_mut().run_command(&ctx, "edit.redo");
    assert_eq!(note(&h).as_deref(), Some("typed in the note"));

    // An agent's undo is the same one; and a redo with something typed has nothing left to redo, and keeps it.
    type_in_the_note(&mut h, "typed again");
    crate::automation::session::undo(h.state_mut().editor_mut());
    assert_eq!(note(&h).as_deref(), Some("typed in the note"));
    type_in_the_note(&mut h, "and again");
    crate::automation::session::redo(h.state_mut().editor_mut());
    assert_eq!(note(&h).as_deref(), Some("and again"));
}

/// Ctrl+S writes what is on the screen, wherever the cursor is.
#[test]
fn ctrl_s_saves_what_is_still_in_a_field() {
    let mut h = harness(app(&map_file(), false));
    type_in_the_card(&mut h, "typed in the card");
    press(&mut h, Key::S, Modifiers::COMMAND);
    assert_eq!(saved(&h).root().expect("a root").text, "typed in the card");
    assert!(!h.state().editor.is_unsaved());
    // One step of the history, as with Enter.
    h.state_mut().editor_mut().undo();
    assert_ne!(h.state().editor.doc.map.root().expect("a root").text, "typed in the card");

    let mut h = harness(app(&map_file(), false));
    type_in_the_note(&mut h, "typed in the note");
    press(&mut h, Key::S, Modifiers::COMMAND);
    assert_eq!(saved(&h).root().expect("a root").note.as_deref(), Some("typed in the note"));
    assert!(h.state().editor.note.is_some() && !h.state().editor.is_unsaved(), "the person goes on writing");

    // In the chat's composer: the map is saved, and the question stays.
    let mut h = harness(app(&map_file(), true));
    h.state_mut().editor_mut().ai.chat_open = true;
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput).click();
    h.run_steps(2);
    write(&mut h, "a question");
    assert!(h.ctx.text_edit_focused());
    press(&mut h, Key::S, Modifiers::COMMAND);
    assert!(!h.state().editor.is_unsaved(), "Ctrl+S in the composer saved nothing");
}

/// So do Save As and an export.
#[test]
fn save_as_and_an_export_write_what_is_still_in_a_field() {
    let mut h = harness(app(&map_file(), false));
    type_in_the_note(&mut h, "typed in the note");
    press(&mut h, Key::S, Modifiers::COMMAND.plus(Modifiers::SHIFT));
    let copy = map_file();
    h.state().pickers_for_test().answer_for_test(Some(copy.clone()));
    h.run_steps(3);
    assert_eq!(localmindmap_io::load(&copy).expect("the copy").root().expect("a root").note.as_deref(), Some("typed in the note"));

    let mut h = harness(app(&map_file(), false));
    type_in_the_note(&mut h, "typed in the note");
    let ctx = h.ctx.clone();
    assert!(h.state_mut().ask_export_for_test(&ctx, crate::edit::ExportKind::Markdown));
    let exported = map_file().with_extension("md");
    h.state().pickers_for_test().answer_for_test(Some(exported.clone()));
    h.run_steps(3);
    assert!(std::fs::read_to_string(&exported).expect("the export").contains("typed in the note"));
}

/// Text that was not confirmed is unsaved work: closing and replacing the map ask, and Esc still gives it up.
#[test]
fn closing_with_text_in_a_field_asks() {
    let mut h = harness(app(&map_file(), false));
    type_in_the_note(&mut h, "half a note");
    let ctx = h.ctx.clone();
    h.state_mut().request_close_for_test(&ctx);
    h.run_steps(3);
    assert!(h.state().close_confirming(), "closed over a note being written");

    let mut h = harness(app(&map_file(), false));
    type_in_the_card(&mut h, "half a card");
    let ctx = h.ctx.clone();
    h.state_mut().run_command(&ctx, "file.new");
    h.run_steps(3);
    assert!(h.state().replace_confirming(), "replaced over a card being written");

    let mut h = harness(app(&map_file(), false));
    type_in_the_card(&mut h, "never mind");
    press(&mut h, Key::Escape, Modifiers::NONE);
    let ctx = h.ctx.clone();
    h.state_mut().request_close_for_test(&ctx);
    assert!(!h.state().close_confirming(), "nothing was changed");
}

/// "Don't save" lets go of what is typed too, and is asked once: the file picked a moment later opens.
#[test]
fn dont_save_with_text_in_a_field_is_asked_once() {
    let other = map_file();
    localmindmap_io::save(&localmindmap_model::MindMap::new("Other", "Other"), &other).expect("the other map");
    for note in [true, false] {
        let mut h = harness(app(&map_file(), false));
        if note {
            type_in_the_note(&mut h, "half a note");
        } else {
            type_in_the_card(&mut h, "half a card");
        }
        let ctx = h.ctx.clone();
        h.state_mut().run_command(&ctx, "file.open");
        h.run_steps(3);
        h.get_by_label("Don't save").click();
        h.run_steps(3);
        // The clock of `updatedAt` goes on while the person looks for the file.
        std::thread::sleep(Duration::from_millis(5));
        if !note {
            // A click on the map behind the dialog closes the field, which puts in the map the text already let go.
            h.state_mut().editor_mut().commit_edit();
            assert!(h.state().editor.doc.dirty);
        }
        h.state().pickers_for_test().answer_for_test(Some(other.clone()));
        h.run_steps(3);
        assert!(!h.state().replace_confirming(), "asked again, a note: {note}");
        assert_eq!(h.state().editor.doc.map.title(), "Other");
    }
}

// ---- an update waits for what it would cut ------------------------------------------------------

/// One turn of the update card, with `answer` in the place of the real card's. Returns what the card was told about
/// closing the app, and whether the window was asked to close.
fn update_step(app: &mut LocalApp, answer: Action) -> (bool, bool) {
    let mut answer = Some(answer);
    let mut told = None;
    let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
        if let Some(answer) = answer.take() {
            app.update_step(ui.ctx(), |_, _, can_close| {
                told = Some(can_close);
                answer
            });
        }
    });
    // Nothing paints here.
    output.textures_delta.clear();
    let asked = output.viewport_output.values().any(|view| view.commands.contains(&egui::ViewportCommand::Close));
    (told.expect("the card was asked"), asked)
}

fn free_to_update(app: &mut LocalApp) -> bool {
    update_step(app, Action::None).0
}

#[test]
fn an_update_that_is_installed_closes_the_app() {
    let mut window = app(&map_file(), false);
    assert_eq!(update_step(&mut window, Action::None), (true, false));
    assert_eq!(update_step(&mut window, Action::Close), (true, true));
    // One that comes all the same asks before it closes over unsaved changes.
    let mut window = app(&map_file(), true);
    assert_eq!(update_step(&mut window, Action::Close), (false, false));
    assert!(window.close_confirming());
}

#[test]
fn an_update_waits_for_what_is_not_saved_or_not_answered() {
    let ctx = egui::Context::default();
    assert!(!free_to_update(&mut app(&map_file(), true)), "an unsaved map");

    let mut window = app(&map_file(), false);
    let root = window.editor.doc.root_id().expect("a root");
    window.editor_mut().begin_edit(&root);
    assert!(free_to_update(&mut window), "a field with nothing typed holds nothing");
    window.editor_mut().editing.as_mut().expect("the field").draft = "typed".into();
    assert!(!free_to_update(&mut window), "a card's text");
    window.editor_mut().cancel_edit();
    window.editor_mut().open_note(&root);
    assert!(free_to_update(&mut window));
    window.editor_mut().note.as_mut().expect("the note").draft = "typed".into();
    assert!(!free_to_update(&mut window), "a note");

    for (what, question) in [("a copy to recover", Shell::Recover), ("the file that changed", Shell::Conflict)] {
        let mut window = app(&map_file(), false);
        window.show_for_test(question);
        assert!(!free_to_update(&mut window), "{what}");
    }

    let mut window = app(&map_file(), false);
    window.run_command(&ctx, "file.open");
    assert!(!free_to_update(&mut window), "a file dialog");
    window.pickers_for_test().answer_for_test(None);
    window.window_input_for_test(&ctx);
    assert!(free_to_update(&mut window), "the dialog was cancelled");

    // What is quick to do again, or is not of the person's, holds nothing.
    window.show_for_test(Shell::Settings);
    window.show_for_test(Shell::Palette);
    assert!(free_to_update(&mut window));
}

/// A model that answers when the test says so.
struct Slow(std::sync::Mutex<mpsc::Receiver<()>>);

impl localmindmap_ai::Backend for Slow {
    fn stream(&self, _: &local_ai::Connection, _: &[local_ai::Msg], _: &mut dyn FnMut(&str)) -> Result<String, String> {
        let answer = self.0.lock().map_err(|e| e.to_string())?;
        answer.recv_timeout(Duration::from_secs(20)).map_err(|e| e.to_string())?;
        Ok("done".into())
    }

    fn models(&self, _: &local_ai::Connection, _: &str) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
}

#[test]
fn an_update_waits_for_the_answer_of_the_ai() {
    let ctx = egui::Context::default();
    let (go, wait) = mpsc::channel();
    let mut window = app(&map_file(), false);
    let editor = window.editor_mut();
    editor.ai.backend = std::sync::Arc::new(Slow(std::sync::Mutex::new(wait)));
    editor.ai.use_connection(Some(local_ai::Connection {
        id: "test".into(),
        provider: "custom".into(),
        label: "Test".into(),
        base_url: "http://example.invalid/v1".into(),
        model: "slow".into(),
    }));
    editor.ai_ask(&ctx, "a question");
    assert!(!free_to_update(&mut window));
    go.send(()).expect("the model waits");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !free_to_update(&mut window) {
        assert!(Instant::now() < deadline, "the answer came, and still holds the update");
        std::thread::sleep(Duration::from_millis(5));
        window.editor_mut().ai_tick();
    }
}

/// A command that arrived by the control channel is answered before the app closes.
#[test]
fn an_update_waits_for_the_reply_to_an_agent() {
    let tmp = TestTokenDir::new("update-agent").expect("temp folder");
    let limits = craft_mcp::control_auth::AuthLimits::default();
    let control = crate::automation::control::Control::start_with(0, limits, |listener| tmp.establish(listener, None)).expect("a free port");
    let to = format!("127.0.0.1:{}", control.port());
    let source = TestTokenDir::lookup(&crate::automation::control::channel_name().expect("a name"), tmp.tokens());
    let mut window = app(&map_file(), false);
    window.attach_control(Some(control), None);
    assert!(free_to_update(&mut window), "an open channel alone holds nothing");
    let agent = std::thread::spawn(move || {
        let mut remote = craft_mcp::remote::Remote::connect_authenticated(&to, source).expect("the channel");
        remote.call("app.info", serde_json::json!({})).expect("a reply")
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while free_to_update(&mut window) {
        assert!(Instant::now() < deadline, "the request never arrived");
        std::thread::sleep(Duration::from_millis(2));
    }
    // It counts from its arrival, a moment before the window can see it.
    while !agent.is_finished() {
        assert!(Instant::now() < deadline, "the request was never answered");
        window.pump_control(&egui::Context::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(agent.join().expect("the agent")["id"], "localmindmap");
    while !free_to_update(&mut window) {
        assert!(Instant::now() < deadline, "the reply was written, and still holds the update");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The real card, as each frame shows it: with work in progress, UPDATE AND RESTART is refused and nothing is
/// installed.
///
/// A program run by cargo is offered only the download, unless a variable says otherwise, and a debug build alone
/// reads it: the test runs itself again with that variable. (The release has nothing for any system: even an app that
/// forgets to refuse gets to no network and no file.)
#[cfg(debug_assertions)]
#[test]
fn the_update_card_of_the_frame_refuses_while_the_map_is_unsaved() {
    const NAME: &str = "ui_shell_tests::the_update_card_of_the_frame_refuses_while_the_map_is_unsaved";
    if std::env::var_os(craft_update::self_update::DEV_VAR).is_none() {
        let mut again = std::process::Command::new(std::env::current_exe().expect("this program"));
        again.args(["--exact", NAME, "--nocapture"]).env(craft_update::self_update::DEV_VAR, "1").env_remove("CRAFT_UPDATE_TEST_DIR");
        let again = again.output().expect("the program starts");
        let said = String::from_utf8_lossy(&again.stdout);
        assert!(again.status.success() && said.contains("1 passed"), "{said}\n{}", String::from_utf8_lossy(&again.stderr));
        return;
    }
    let mut h = harness(app(&map_file(), true));
    update_card(&mut h);
    h.get_by_label("UPDATE AND RESTART").click();
    h.run_steps(3);
    h.get_by_label_contains("Save or close your open work first");
    assert!(!h.state().close_confirming());
}

// ---- the settings ------------------------------------------------------------------------------

/// Settings that can't be written say so once; when a save works again, a new failure is news.
#[test]
fn settings_that_could_not_be_saved_say_so_once() {
    let mut window = app(&map_file(), false);
    let file = window.settings_file_for_test();
    // A folder where the file goes.
    std::fs::create_dir_all(&file).expect("a folder");
    let choose = |window: &mut LocalApp, check: bool| {
        window.error = None;
        window.set_update_check_for_test(check);
        window.error.take()
    };
    let said = choose(&mut window, false).expect("a word about it");
    assert!(said.starts_with("the settings could not be saved"), "{said}");
    assert!(!window.check_updates_at_startup(), "the choice holds in this window");
    assert_eq!(choose(&mut window, true), None, "nothing to save");
    assert!(choose(&mut window, false).is_some(), "a save that had nothing to do is a save that worked");
    assert_eq!(choose(&mut window, false), None, "said twice");

    std::fs::remove_dir(&file).expect("the folder goes");
    // The end of the session tries again what had failed.
    window.before_the_session_ends(eframe::SessionEndPhase::Query);
    let kept = crate::prefs::Store::open(Some(file));
    assert!(!kept.saved().check_updates_at_startup);
}

/// At the end of the session another window may be writing the settings: one try, no waiting, nothing on the screen, and
/// not again at `Ending`. The choice is still pending for a session that goes on.
#[test]
fn the_end_of_the_session_tries_the_settings_once_and_in_silence() {
    use eframe::SessionEndPhase::{Cancelled, Ending, Query};
    let mut window = app(&map_file(), false);
    let file = window.settings_file_for_test();
    // The choice could not be saved when it was made.
    std::fs::create_dir_all(&file).expect("a folder where the file goes");
    window.set_update_check_for_test(false);
    std::fs::remove_dir(&file).expect("the folder goes");
    window.error = None;
    let other = std::fs::File::options().create(true).truncate(false).write(true).open(file.with_extension("lock")).expect("the lock");
    other.lock().expect("locked");

    let since = Instant::now();
    window.before_the_session_ends(Query);
    assert!(since.elapsed() < Duration::from_secs(1), "it waited for the other window: {:?}", since.elapsed());
    assert_eq!(window.error, None);
    drop(other);
    window.before_the_session_ends(Ending);
    assert!(!file.exists(), "tried again at Ending");

    window.before_the_session_ends(Cancelled);
    window.before_the_session_ends(Query);
    assert!(!crate::prefs::Store::open(Some(file)).saved().check_updates_at_startup);
}
