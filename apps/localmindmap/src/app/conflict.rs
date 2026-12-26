//! Saving over a file another program changed.
//!
//! What is typed in a card or a note and not confirmed yet is confirmed first: it is part of what is
//! saved (and of what the dialog asks about). The card's field closes; the note's window stays open.
//!
//! Every save to the map's own file goes through [`LocalApp::save_own`]: Save (the menu, the toolbar,
//! `Ctrl+S`, the palette), and the Save of the unsaved-changes prompt before a close, a New map, an Open
//! or a dropped file. It compares the file with what this window last read or wrote there
//! (`Document::save_checked`, by content) and:
//!
//! - the same: writes;
//! - gone (deleted or moved away, its folder still there): writes it again and says so in the message
//!   strip;
//! - changed: writes nothing and asks, in a modal: "Save a copy…" (the default, with the keyboard: Save
//!   As, and the other program's file stays as it is; with another file picker open it cannot start, so
//!   the dialog stays and says why), "Overwrite" (the person's explicit choice), or
//!   "Cancel" (nothing changes, the map keeps its unsaved edits). Whatever waited for the save - the
//!   close, the other map - goes on only after a save that wrote; Cancel drops it;
//! - unreadable (no permission, the folder gone): the save failed, said in the error strip.
//!
//! When the window does not know what the file held (a map recovered from a copy that did not keep
//! it), any file there counts as changed, and the dialog says the app cannot tell, not that it changed.
//!
//! The dialog is modal: egui's modal layer keeps the clicks from the window behind it, the map's keys
//! are suspended, the window's shortcuts wait and its `Esc` is the dialog's Cancel. The modal layer
//! only takes effect from the next frame, so the frame that raises the dialog draws the map disabled
//! (a click or a key of that frame does not land on it) and the toolbar disabled (a click there starts
//! nothing behind it); the tests `the_frame_that_asks_*` fail without either. The menus and the top
//! bar's buttons are disabled the same way, and that frame's remaining keys are dropped; no test
//! covers those two (the dropped keys are a second guard behind the held map). While it is up, the AI's answers and the file
//! pickers' answers wait (they would change the map the person is deciding about), and the control
//! channel refuses commands that change the map or its file (reading and exporting go on; an export
//! is never written over the map's own file).
//!
//! A picker answered behind the dialog is not an open picker. "Save a copy…" takes a Save As answer
//! as the copy's file; writes an export answer, as it would have been written, and asks where the
//! copy goes; and with a map picked to open, stays and says that map waits for this answer (it would
//! replace the map being decided about). After the dialog that map asks about unsaved edits first.

use std::path::PathBuf;

use super::{LocalApp, Pending, Replace};
use crate::doc::Saved;
use crate::pickers::Picked;
use crate::{i18n, tl};

/// What waits for the map's own file to be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// Nothing: a plain Save.
    Stay,
    /// The window closes (Save in the unsaved-changes prompt of a close).
    Close,
    /// Another map comes in (Save in the prompt of New map, Open or a dropped file).
    Replace(Replace),
}

/// The person's answer in the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    SaveCopy,
    Overwrite,
    Cancel,
}

/// A save held because the file changed on disk.
#[derive(Clone, Debug)]
pub(crate) struct Conflict {
    /// The map's own file.
    path: PathBuf,
    then: Then,
    /// The dialog gave the keyboard to its safe button.
    focused: bool,
    /// Where the keyboard was before: it goes back there when the dialog is dismissed.
    back_to: Option<egui::Id>,
    /// The window knew what the file held (a stamp): the file changed. Without one (a map recovered
    /// from a copy that did not keep it) the app cannot tell, and the dialog says so.
    known: bool,
    /// "Save a copy…" was chosen and could not start: the dialog says why nothing happened.
    blocked: Option<Blocked>,
}

/// Why "Save a copy…" could not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blocked {
    /// Another file picker is on screen.
    PickerOpen,
    /// A map was picked to open behind the dialog; it comes after this answer.
    OpenWaits,
}

/// The modal's id: its area, and the dialog node a screen reader announces.
const DIALOG: &str = "save-conflict";

impl LocalApp {
    /// Writes the map to `path`, its own file, unless another program changed the file since this
    /// window read or wrote it (see the module). `then` follows a save that wrote.
    pub(super) fn save_own(&mut self, ctx: &egui::Context, path: PathBuf, then: Then) {
        // What is typed in a card or a note and not confirmed yet is part of the map being saved.
        self.editor.settle_drafts();
        match self.editor.doc.save_checked(&path) {
            Ok(Saved::Written) => {
                self.after_write();
                self.go_on(ctx, true, then);
            }
            Ok(Saved::Recreated) => {
                self.after_write();
                let name = file_name(&path);
                self.notice = Some(i18n::tr_fmt("{name} was no longer on disk: it was written again.", &[("name", &name)]));
                self.go_on(ctx, true, then);
            }
            Ok(Saved::Changed) => self.raise_conflict(ctx, path, then),
            Err(e) => {
                self.error = Some(i18n::tr_fmt("the map could not be saved: {error}", &[("error", &e.to_string())]));
                self.go_on(ctx, false, then);
            }
        }
    }

    /// What waited for the save, now that it is known whether the file was written.
    fn go_on(&mut self, ctx: &egui::Context, written: bool, then: Then) {
        match then {
            Then::Stay => {}
            Then::Close => {
                if self.close.saved(written) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Then::Replace(what) => {
                if written {
                    self.do_replace(ctx, what);
                }
            }
        }
    }

    /// Puts the dialog up. What reads keys from the whole window closes (the palette reads `Enter`
    /// and the arrows wherever the focus is), and this frame's remaining keys are dropped: a key typed
    /// in the frame that asked must not reach the map behind the dialog.
    fn raise_conflict(&mut self, ctx: &egui::Context, path: PathBuf, then: Then) {
        let back_to = ctx.memory(|memory| memory.focused());
        let known = self.editor.doc.disk.is_some();
        self.conflict = Some(Conflict { path, then, focused: false, back_to, known, blocked: None });
        self.palette.close();
        self.editor.menu = None;
        ctx.input_mut(|input| input.events.clear());
        ctx.request_repaint();
    }

    /// Whether the dialog is up.
    pub(crate) fn conflict_open(&self) -> bool {
        self.conflict.is_some()
    }

    /// The keyboard back where it was before the dialog, one frame after the dialog went: asked for
    /// before the dialog is drawn, in a frame whose map is no longer behind the modal, or egui takes
    /// the focus away again from a widget it still counts as covered.
    pub(super) fn give_back_focus(&mut self, ui: &egui::Ui) {
        if self.conflict.is_none()
            && let Some(id) = self.refocus.take()
        {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }

    /// The dialog, when it is up. `Esc` was taken for it by the window's shortcuts this frame.
    pub(super) fn conflict_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(conflict) = &self.conflict else { return };
        let name = file_name(&conflict.path);
        let take_focus = !conflict.focused;
        let (known, blocked) = (conflict.known, conflict.blocked);
        let title = tl!("The file changed on disk");
        let mut answer = None;
        let id = egui::Id::unique(DIALOG);
        let modal = egui::Modal::new(id).show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            ui.label(egui::RichText::new(title).strong().size(16.0));
            ui.add_space(6.0);
            ui.label(if known {
                i18n::tr_fmt(
                    "{name} was changed by another program after this window opened or saved it. Saving here would replace those changes.",
                    &[("name", &name)],
                )
            } else {
                i18n::tr_fmt(
                    "{name} is on disk, and this window cannot tell whether another program changed it since the recovered copy was taken. Saving here could replace those changes.",
                    &[("name", &name)],
                )
            });
            ui.add_space(4.0);
            ui.label(tl!("Save a copy keeps the other version as it is, and this window goes on with the copy."));
            if let Some(blocked) = blocked {
                let why = match blocked {
                    Blocked::PickerOpen => tl!("A file dialog is already open. Finish it, then choose again."),
                    Blocked::OpenWaits => {
                        tl!("The map you picked to open is waiting for this answer. Choose Overwrite or Cancel first.")
                    }
                };
                ui.add_space(4.0);
                ui.colored_label(ui.visuals().error_fg_color, why);
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let copy = ui.button(tl!("Save a copy…"));
                if take_focus {
                    copy.request_focus();
                }
                if copy.clicked() {
                    answer = Some(Answer::SaveCopy);
                }
                if ui.button(tl!("Overwrite")).clicked() {
                    answer = Some(Answer::Overwrite);
                }
                if ui.button(tl!("Cancel")).clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        // The dialog's title is its name for a screen reader (the modal has no title bar).
        modal.response.ctx.accesskit_node_builder(id, |node| node.set_label(title));
        if let Some(conflict) = &mut self.conflict {
            conflict.focused = true;
        }
        if std::mem::take(&mut self.conflict_escape) && answer.is_none() {
            answer = Some(Answer::Cancel);
        }
        if let Some(answer) = answer {
            self.answer_conflict(ui.ctx(), answer);
        }
    }

    /// Acts on the answer; the dialog goes, and the keyboard goes back where it was.
    pub(crate) fn answer_conflict(&mut self, ctx: &egui::Context, answer: Answer) {
        if answer == Answer::SaveCopy
            && let Some(blocked) = self.copy_blocked(ctx)
        {
            if let Some(conflict) = &mut self.conflict {
                conflict.blocked = Some(blocked);
            }
            return;
        }
        let Some(conflict) = self.conflict.take() else { return };
        self.refocus = conflict.back_to;
        ctx.request_repaint();
        match answer {
            Answer::Overwrite => {
                let written = self.save_to(&conflict.path);
                self.go_on(ctx, written, conflict.then);
            }
            Answer::SaveCopy if self.pending == Some(Pending::SaveAs) && self.pickers.answered() => {
                // A Save As finished behind the dialog: its file is the copy.
                let mut written = false;
                for picked in self.pickers.take() {
                    let Picked::File(path) = picked;
                    self.pending = None;
                    written = self.saved_as(ctx, &path);
                }
                self.go_on(ctx, written, conflict.then);
            }
            Answer::SaveCopy => {
                // The close or the other map waits for the copy, as after Save on a map never saved:
                // the Save As answer goes on with it, and a cancelled picker drops it.
                if self.ask_save_as(ctx) {
                    if let Then::Replace(what) = conflict.then {
                        self.replace_after_save = Some(what);
                    }
                } else {
                    self.close.picker_cancelled();
                }
            }
            Answer::Cancel => self.go_on(ctx, false, conflict.then),
        }
    }

    /// Why "Save a copy…" cannot start now, if it cannot. One picker at a time: with one on screen,
    /// the dialog stays and says so. A picker answered behind the dialog is not open: a Save As
    /// answer is the copy's file (`answer_conflict`); an export is written now, as it would have been
    /// without the dialog; a map picked to open waits for this answer (it replaces the map the
    /// person is deciding about), and the dialog says so.
    fn copy_blocked(&mut self, ctx: &egui::Context) -> Option<Blocked> {
        if self.pickers.open() {
            return Some(Blocked::PickerOpen);
        }
        if !self.pickers.answered() {
            return None;
        }
        match self.pending {
            Some(Pending::Open) => Some(Blocked::OpenWaits),
            Some(Pending::SaveAs) => None,
            Some(Pending::Export(_)) | None => {
                self.use_picker_answers(ctx);
                None
            }
        }
    }

    /// Puts the dialog up for `path` as a save would, for the tests that draw it.
    #[cfg(test)]
    pub(crate) fn raise_conflict_for_test(&mut self, path: PathBuf, known: bool) {
        self.conflict = Some(Conflict { path, then: Then::Stay, focused: false, back_to: None, known, blocked: None });
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}
