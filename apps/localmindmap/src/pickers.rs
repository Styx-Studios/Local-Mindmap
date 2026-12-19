//! The native file picker, off the UI thread.
//!
//! A synchronous `rfd::FileDialog` on the UI thread re-enters winit's event handler on Windows and
//! can abort the app, so the mold is local-pdf's: `rfd::AsyncFileDialog` driven by `pollster` on a
//! worker thread, one picker at a time, the answer drained on the next frame (like
//! `updater.tick`). rfd 0.17 keeps its default backends: the native dialog on Windows, the XDG
//! portal through zbus (pure Rust) on Linux, a Zenity fallback when there is no portal.
//!
//! Opening a picker never blocks the frame, and a cancelled dialog is silence.
//!
//! In a test build no dialog is ever shown: a request is only recorded ([`Pickers::asked_for_test`])
//! and the test answers it ([`Pickers::answer_for_test`]), so `cargo test` never opens a window.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// A choice, ready to be consumed on a later frame.
pub enum Picked {
    /// A file chosen in [`Pickers::ask_file`] or [`Pickers::ask_save_file`].
    File(PathBuf),
}

/// The picker in flight, plus the choices waiting for the frame that consumes them.
#[derive(Default)]
pub struct Pickers {
    showing: Arc<AtomicBool>,
    done: Arc<Mutex<Vec<Picked>>>,
    /// The titles of the pickers a test build was asked for, oldest first.
    #[cfg(test)]
    asked: Mutex<Vec<String>>,
}

impl Pickers {
    /// Whether a picker is open, or its answer still waits for the frame that takes it: either way a
    /// new one does not start (its answer would be taken for the other's).
    pub fn busy(&self) -> bool {
        self.open() || self.answered()
    }

    /// Whether a picker is on screen.
    pub fn open(&self) -> bool {
        self.showing.load(Ordering::SeqCst)
    }

    /// Whether a picker was answered and its choice waits for the frame that takes it.
    pub fn answered(&self) -> bool {
        !self.done.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }

    /// Marks a picker open and hands `spawn` what its worker reports to. When the worker cannot
    /// start, nothing is open: the request counts as cancelled.
    fn begin(&self, spawn: impl FnOnce(Arc<AtomicBool>, Arc<Mutex<Vec<Picked>>>) -> std::io::Result<()>) -> bool {
        if self.busy() {
            return false;
        }
        self.showing.store(true, Ordering::SeqCst);
        match spawn(self.showing.clone(), self.done.clone()) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("the file picker could not start: {e}");
                self.showing.store(false, Ordering::SeqCst);
                false
            }
        }
    }

    /// Asks for one file. `title` is the dialog's title (already translated), `filter` the
    /// extensions it offers and the label of that filter. The answer arrives in [`Self::take`] on a
    /// later frame; `false` = a picker is already open (or the worker thread could not start).
    pub fn ask_file(&self, ctx: &egui::Context, title: &str, filter: Option<(&str, &[&str])>) -> bool {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
        if let Some((label, extensions)) = filter {
            dialog = dialog.add_filter(label, extensions);
        }
        self.run(ctx, title, move || pollster::block_on(dialog.pick_file()).map(|handle| Picked::File(handle.path().to_path_buf())))
    }

    /// Asks for a file to write. `file_name` is the name the dialog suggests; the answer arrives
    /// in [`Self::take`] on a later frame, exactly like [`Self::ask_file`].
    pub fn ask_save_file(&self, ctx: &egui::Context, title: &str, file_name: &str, filter: Option<(&str, &[&str])>) -> bool {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title).set_file_name(file_name);
        if let Some((label, extensions)) = filter {
            dialog = dialog.add_filter(label, extensions);
        }
        self.run(ctx, title, move || pollster::block_on(dialog.save_file()).map(|handle| Picked::File(handle.path().to_path_buf())))
    }

    /// Runs `dialog` on a worker thread; its result is queued, and the frame that asked is woken up.
    #[cfg(not(test))]
    fn run(&self, ctx: &egui::Context, _title: &str, dialog: impl FnOnce() -> Option<Picked> + Send + 'static) -> bool {
        let ctx = ctx.clone(); // an Arc inside: cheap; the thread needs 'static
        self.begin(move |showing, done| {
            std::thread::Builder::new()
                .name("file-picker".into())
                .spawn(move || {
                    if let Some(picked) = dialog() {
                        done.lock().unwrap_or_else(PoisonError::into_inner).push(picked);
                    }
                    showing.store(false, Ordering::SeqCst);
                    ctx.request_repaint(); // wakes the frame that consumes the answer
                })
                .map(drop)
        })
    }

    /// A test build records the request instead of showing a dialog; the picker is busy until the
    /// test answers it.
    #[cfg(test)]
    fn run(&self, _ctx: &egui::Context, title: &str, dialog: impl FnOnce() -> Option<Picked> + Send + 'static) -> bool {
        drop(dialog);
        self.begin(|_, _| {
            self.asked.lock().unwrap_or_else(PoisonError::into_inner).push(title.to_string());
            Ok(())
        })
    }

    /// The titles of the pickers asked for so far (a test build).
    #[cfg(test)]
    pub fn asked_for_test(&self) -> Vec<String> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Forgets the pickers asked for so far (a test build).
    #[cfg(test)]
    pub fn clear_asked_for_test(&self) {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// Answers the open picker of a test build: `Some` picks that file, `None` cancels.
    #[cfg(test)]
    pub fn answer_for_test(&self, path: Option<PathBuf>) {
        if let Some(path) = path {
            self.done.lock().unwrap_or_else(PoisonError::into_inner).push(Picked::File(path));
        }
        self.showing.store(false, Ordering::SeqCst);
    }

    /// The choices ready so far; the frame that asks clears the queue.
    pub fn take(&self) -> Vec<Picked> {
        std::mem::take(&mut *self.done.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker thread that cannot start leaves no picker open: the next one can start, and the
    /// request that failed counts as cancelled.
    #[test]
    fn a_picker_whose_thread_cannot_start_is_not_open() {
        let pickers = Pickers::default();
        assert!(!pickers.begin(|_, _| Err(std::io::Error::other("no thread"))));
        assert!(!pickers.open() && !pickers.busy(), "a picker that never started still counts as open");
        assert!(pickers.begin(|_, _| Ok(())), "the next picker cannot start");
        assert!(pickers.open());
    }
}
