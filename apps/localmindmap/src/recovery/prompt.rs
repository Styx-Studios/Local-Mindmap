//! The question at start: recover the map a crashed window left, or discard it.

use crate::i18n;
use crate::suite_entry::APP;
use crate::tl;

/// What the user answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Open the copy (unsaved, with its original file).
    Recover,
    /// Delete the copy.
    Discard,
    /// Esc: decide at the next start; the copy stays on disk.
    Later,
}

/// The modal for one copy: `name` is the map's file name (or the untitled label), `age` how long ago
/// the copy was taken. Returns the answer of this frame, `None` while it is still open. Esc keeps the
/// copy for the next start, which loses nothing.
pub fn prompt(ui: &mut egui::Ui, name: &str, age: &str) -> Option<Answer> {
    let mut answer = None;
    let response = egui::Modal::new(ui.make_persistent_id("recover-copy")).show(ui.ctx(), |ui| {
        ui.set_max_width(460.0);
        ui.label(egui::RichText::new(i18n::tr_fmt("{app} closed unexpectedly.", &[("app", APP.name)])).strong());
        ui.add_space(6.0);
        ui.label(i18n::tr_fmt("Recover the unsaved map {name}?", &[("name", name)]));
        ui.label(i18n::tr_fmt("The copy was taken {time}.", &[("time", age)]));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(tl!("Recover")).clicked() {
                answer = Some(Answer::Recover);
            }
            if ui.button(tl!("Discard")).clicked() {
                answer = Some(Answer::Discard);
            }
        });
    });
    // Read before `should_close`, which consumes the Esc; a click on the backdrop does not count.
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if answer.is_none() && response.should_close() && escape {
        answer = Some(Answer::Later);
    }
    answer
}
