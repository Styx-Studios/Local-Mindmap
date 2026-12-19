//! Saving over a file another program changed.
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
//!   As, and the other program's file stays as it is), "Overwrite" (the person's explicit choice), or
//!   "Cancel" (nothing changes, the map keeps its unsaved edits). Whatever waited for the save - the
//!   close, the other map - goes on only after a save that wrote; Cancel drops it;
//! - unreadable (no permission, the folder gone): the save failed, said in the error strip.
//!
//! The dialog is modal: egui's modal layer keeps the clicks from the window behind it, the map's keys
//! are suspended, the window's shortcuts wait and its `Esc` is the dialog's Cancel. The frame that
//! raises it drops its remaining keys and draws the map disabled, so nothing typed or clicked in that
//! same frame lands on the map. While it is up, the AI's answers wait (they would change the map the
//! person is deciding about) and the control channel refuses commands that change the map or its file.

use std::path::PathBuf;

use super::{LocalApp, Pending, Replace};
use crate::doc::Saved;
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
}

/// The modal's id: its area, and the dialog node a screen reader announces.
const DIALOG: &str = "save-conflict";

impl LocalApp {
    /// Writes the map to `path`, its own file, unless another program changed the file since this
    /// window read or wrote it (see the module). `then` follows a save that wrote.
    pub(super) fn save_own(&mut self, ctx: &egui::Context, path: PathBuf, then: Then) {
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
        self.conflict = Some(Conflict { path, then, focused: false, back_to });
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
        let title = tl!("The file changed on disk");
        let mut answer = None;
        let id = egui::Id::unique(DIALOG);
        let modal = egui::Modal::new(id).show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            ui.label(egui::RichText::new(title).strong().size(16.0));
            ui.add_space(6.0);
            ui.label(i18n::tr_fmt(
                "{name} was changed by another program after this window opened or saved it. Saving here would replace those changes.",
                &[("name", &name)],
            ));
            ui.add_space(4.0);
            ui.label(tl!("Save a copy keeps the other version as it is, and this window goes on with the copy."));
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
        let Some(conflict) = self.conflict.take() else { return };
        self.refocus = conflict.back_to;
        ctx.request_repaint();
        match answer {
            Answer::Overwrite => {
                let written = self.save_to(&conflict.path);
                self.go_on(ctx, written, conflict.then);
            }
            Answer::SaveCopy => {
                // The close or the other map waits for the copy, as after Save on a map never saved:
                // the Save As answer goes on with it, and a cancelled picker drops it.
                if let Then::Replace(what) = conflict.then {
                    self.replace_after_save = Some(what);
                }
                self.ask_save_as(ctx);
                if self.pending != Some(Pending::SaveAs) {
                    self.close.picker_cancelled();
                    self.replace_after_save = None;
                }
            }
            Answer::Cancel => self.go_on(ctx, false, conflict.then),
        }
    }

    /// Puts the dialog up for `path` as a save would, for the tests that draw it.
    #[cfg(test)]
    pub(crate) fn raise_conflict_for_test(&mut self, path: PathBuf) {
        self.conflict = Some(Conflict { path, then: Then::Stay, focused: false, back_to: None });
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}
