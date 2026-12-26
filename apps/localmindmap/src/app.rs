//! The window: the menu bar, the toolbar strip, the map area (an [`Editor`]) and the About window
//! that fronts the update check.
//!
//! The frame (title bar, menu strip, update prompt, file pickers) is the one the suite shares; the
//! map itself, its editing state and its keyboard live in [`crate::edit`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use craft_icons::{Icon, ThemeMode};
use craft_update::updater::{Action, Status, Updater};

use crate::close::{self, Outcome};
use crate::doc::Document;
use crate::edit::{self, Editor};
use crate::i18n;
use crate::pickers::{Picked, Pickers};
use crate::prefs::{Prefs, Store};
use crate::recovery::{self, Recovery};
use crate::suite_entry::APP;
use crate::tl;
use conflict::Then;

mod commands;
mod conflict;

/// The extensions the open/save dialogs offer. `json` is what the original app also accepted, and
/// its maps are plain JSON, so a `.json` a user renamed by hand still opens.
const MAP_EXTENSIONS: &[&str] = &["tmind", "json"];

/// What a pending file-picker answer is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    Open,
    SaveAs,
    /// Write the map in this export format to the chosen file.
    Export(edit::ExportKind),
}

/// What replaces the open map, held while the unsaved-changes prompt asks about the current one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Replace {
    New,
    /// Ask which map to open (the picker comes after the answer).
    Open,
    /// A file dropped on the window.
    Path(PathBuf),
}

/// The windows of the shell (not of the editor) a test can open.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shell {
    About,
    Settings,
    Palette,
    Unsaved,
    Recover,
    /// The dialog of a save whose file changed on disk.
    Conflict,
    /// The same dialog for a recovered map whose copy did not keep what the file held.
    ConflictUnknown,
}

pub struct LocalApp {
    updater: Updater,
    pickers: Pickers,
    /// Who draws the window frame (probed before the window was created), so an app-drawn frame
    /// gets its header bar with the desktop's button layout.
    frame: craft_window::Frame,
    about_open: bool,
    /// The Settings window (language, theme and the startup update check), opened by the gear and
    /// Edit > Settings….
    settings_open: bool,
    /// The command palette (Ctrl+K, or the search icon of the top bar).
    palette: craft_palette::Palette,
    /// The settings the app remembers between runs, as this window has them.
    prefs: Prefs,
    /// The settings file, and what it had of them the last time this window read or wrote it.
    store: Store,
    /// The settings could not be saved: said once, until a save works again.
    save_failed: bool,
    pub(crate) editor: Editor,
    pending: Option<Pending>,
    /// The unsaved-changes guard on window close.
    close: close::Guard,
    /// New map, Open or a dropped file waiting for the unsaved-changes prompt (it is up while set).
    replace: Option<Replace>,
    /// "Save" was picked in that prompt and the save-as picker is asking where: the replacement
    /// happens once the file is written.
    replace_after_save: Option<Replace>,
    /// The map as it was when "Don't save" let the Open picker replace it: the map picked opens
    /// without a second question only while the map is still that one.
    open_over: Option<localmindmap_model::MindMap>,
    /// The last failure, shown until dismissed: a map that could not be read must say so.
    pub(crate) error: Option<String>,
    /// Something the person should know that is not a failure (a deleted file written again), shown
    /// in the same strip until dismissed.
    pub(crate) notice: Option<String>,
    /// A save held because the map's file changed on disk: the dialog is up while it is set
    /// (`conflict.rs`).
    conflict: Option<conflict::Conflict>,
    /// The `Esc` of this frame, taken by the window's shortcuts for that dialog.
    conflict_escape: bool,
    /// The keyboard to give back after that dialog went.
    refocus: Option<egui::Id>,
    /// The title currently on the window, so it is only sent when it changes.
    window_title: String,
    /// The control channel of `--control PORT` (agents and scripts), when the app was started with it.
    pub(crate) control: Option<crate::automation::control::Control>,
    /// The automation roots given with `--control` (none: nothing is confined).
    pub(crate) roots: Option<craft_mcp::automation::Roots>,
    /// This window's crash-recovery copy (`recovery`). `None` when its folder could not be opened, and
    /// in the headless tests unless a test attaches a temporary folder.
    recovery: Option<Recovery>,
    /// Copies left by windows that crashed, asked about one at a time at start.
    offers: VecDeque<recovery::Found>,
    /// A copy that could not be written was reported once; it is not repeated every interval.
    recovery_failed: bool,
    /// Windows is ending the session (sign out, shut down): what is unsaved stays in the recovery copy.
    session_ending: bool,
    /// The end of the session already tried to save a choice of the settings that had failed.
    session_tried_the_settings: bool,
}

impl LocalApp {
    /// Give the window the control channel and the roots it enforces (`--control PORT`).
    pub(crate) fn attach_control(&mut self, control: Option<crate::automation::control::Control>, roots: Option<craft_mcp::automation::Roots>) {
        self.control = control;
        self.roots = roots;
    }

    /// The window's app: the settings as `main` read them, the map to open, and the folder of the recovery copies.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        frame: craft_window::Frame,
        store: Store,
        initial: Option<PathBuf>,
        recovery: Option<PathBuf>,
    ) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        // Linux: the desktop's light/dark choice, which winit does not report.
        craft_desktop_theme::follow(&cc.egui_ctx);
        let prefs = store.saved().clone();
        // The SVG loader for the suite's icons (theme, settings).
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let mode = crate::theme::mode_from_pref(&prefs.theme);
        let theme = crate::theme::Theme::resolve(mode, cc.egui_ctx.system_theme() != Some(egui::Theme::Light));
        theme.apply(&cc.egui_ctx);

        let mut app = Self {
            updater: crate::system::updater(),
            pickers: Pickers::default(),
            frame,
            about_open: false,
            settings_open: false,
            palette: craft_palette::Palette::default(),
            prefs,
            store,
            save_failed: false,
            editor: Editor::new(edit::new_document()),
            pending: None,
            close: close::Guard::default(),
            replace: None,
            replace_after_save: None,
            open_over: None,
            error: None,
            notice: None,
            conflict: None,
            conflict_escape: false,
            refocus: None,
            window_title: String::new(),
            control: None,
            roots: None,
            recovery: None,
            offers: VecDeque::new(),
            recovery_failed: false,
            session_ending: false,
            session_tried_the_settings: false,
        };
        app.editor.set_theme(theme);
        app.editor.mode = mode;
        // The window is the user's: its AI reads their connection and keychain (a test never does).
        app.editor.ai.use_store(crate::system::ai_store());
        app.editor.ai.load();
        if let Some(path) = initial {
            app.open_path(path);
        }
        app.start_recovery(recovery);
        app
    }

    /// Opens this window's recovery session in `root` and queues the copies crashed windows left.
    fn start_recovery(&mut self, root: Option<PathBuf>) {
        let Some(root) = root else {
            log::warn!("recovery: no settings folder; unsaved changes are not backed up");
            return;
        };
        match Recovery::start(root) {
            Ok((recovery, scan)) => {
                self.recovery = Some(recovery);
                self.offers = scan.found.into();
                if !scan.unreadable.is_empty() {
                    let files = scan.unreadable.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
                    self.report(i18n::tr_fmt("A recovery copy could not be read. It was kept as {file}.", &[("file", &files)]));
                }
            }
            Err(e) => {
                log::warn!("recovery: the folder could not be opened: {e}");
                self.recovery_failed = true;
                self.report(i18n::tr_fmt("Unsaved changes are not being backed up: {error}", &[("error", &e.to_string())]));
            }
        }
    }

    /// Shows `message` in the error strip, under what is already there.
    fn report(&mut self, message: String) {
        self.error = Some(match self.error.take() {
            Some(earlier) => format!("{earlier}\n{message}"),
            None => message,
        });
    }

    /// The question about the first copy a crashed window left (drawn over everything, like the
    /// unsaved-changes prompt, which it never shares the screen with).
    fn recovery_prompt(&mut self, ui: &mut egui::Ui) {
        if self.close.is_confirming() || self.replace.is_some() || self.conflict.is_some() {
            return;
        }
        let Some(found) = self.offers.front() else { return };
        let name =
            found.path.as_ref().and_then(|p| p.file_name()).map_or_else(|| tl!("An untitled map").to_string(), |n| n.to_string_lossy().into_owned());
        let age = recovery::age(found.taken_at, recovery::now_secs());
        let Some(answer) = recovery::prompt(ui, &name, &age) else { return };
        let Some(found) = self.offers.pop_front() else { return };
        match answer {
            recovery::Answer::Recover => self.recover(found),
            recovery::Answer::Discard => {
                if let Some(store) = &mut self.recovery
                    && let Err(e) = store.discard(&found.id)
                {
                    log::warn!("recovery: copy {} could not be deleted: {e}", found.id);
                    self.report(i18n::tr_fmt("the recovery copy could not be deleted: {error}", &[("error", &e.to_string())]));
                }
            }
            recovery::Answer::Later => {
                if let Some(store) = &mut self.recovery {
                    store.release(&found.id);
                }
            }
        }
    }

    /// Opens a crashed window's copy as this window's map: unsaved, with the file it came from. This
    /// window's own copy is written before the old one is deleted, so the map is never without one.
    fn recover(&mut self, found: recovery::Found) {
        // The stamp the crashed window had of the file comes along: the next save checks the file
        // against it, as that window would have.
        self.editor.replace(Document { map: found.map, path: found.path, dirty: true, disk: found.disk });
        // The copy keeps the time of the last edit in the map, and may have text typed after it.
        self.editor.doc.map.updated_at = Some(localmindmap_model::now_ms());
        self.pending = None;
        let Some(store) = &mut self.recovery else {
            self.offers.clear();
            return;
        };
        let written = store.write_now(&self.editor.doc, None, Instant::now());
        match &written {
            Ok(()) => {
                if let Err(e) = store.discard(&found.id) {
                    log::warn!("recovery: the recovered copy {} could not be deleted: {e}", found.id);
                }
            }
            Err(e) => {
                // The old copy stays: it is the only one on disk.
                log::warn!("recovery: the recovered map could not be copied: {e}");
                store.release(&found.id);
            }
        }
        // One map per window, and this one is unsaved now: the other copies wait for the next start.
        for rest in self.offers.drain(..) {
            store.release(&rest.id);
        }
        if let Err(e) = written {
            self.recovery_failed = true;
            self.report(i18n::tr_fmt("Unsaved changes are not being backed up: {error}", &[("error", &e)]));
        }
    }

    /// Keeps this window's recovery copy in step with the map (see `recovery::Recovery::tick`). That there is no copy is
    /// told once, until one is written again.
    pub(crate) fn keep_recovery_copy(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(store) = &mut self.recovery else { return };
        let editor = &self.editor;
        let with_drafts = || editor.map_with_drafts();
        let drafts: recovery::Drafts<'_> = if editor.has_typed_draft() { Some(&with_drafts) } else { None };
        match store.tick(&editor.doc, drafts, now) {
            Ok(wake) => {
                // Most looks write nothing, and say nothing about the next copy.
                if !store.is_failing() {
                    self.recovery_failed = false;
                }
                if let Some(wake) = wake {
                    ctx.request_repaint_after(wake);
                }
            }
            Err(e) => {
                log::warn!("recovery: the copy could not be kept: {e}");
                ctx.request_repaint_after(recovery::INTERVAL);
                if !self.recovery_failed {
                    self.recovery_failed = true;
                    self.report(i18n::tr_fmt("Unsaved changes are not being backed up: {error}", &[("error", &e)]));
                }
            }
        }
    }

    /// The palette the current mode shows right now (Automatic: dark when the OS is dark or says nothing).
    fn resolved_theme(&self, ctx: &egui::Context) -> crate::theme::Theme {
        crate::theme::Theme::resolve(self.editor.mode, ctx.system_theme() != Some(egui::Theme::Light))
    }

    /// Switches to `mode`: the editor, the egui style and the saved preference follow.
    fn set_mode(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.editor.mode = mode;
        let theme = self.resolved_theme(ctx);
        self.editor.set_theme(theme);
        theme.apply(ctx);
        self.prefs.theme = mode.id().to_string();
        self.remember();
    }

    /// Writes what changed of the settings. A failure is told once, until a save works again: the choice holds in this
    /// window, and the next save tries it again.
    fn remember(&mut self) {
        match self.store.save(&self.prefs) {
            Ok(()) => self.save_failed = false,
            Err(e) => {
                log::warn!("prefs: the settings could not be saved: {e}");
                if !std::mem::replace(&mut self.save_failed, true) {
                    self.report(i18n::tr_fmt("the settings could not be saved: {error}", &[("error", tl!(&e.to_string()))]));
                }
            }
        }
    }

    /// The suite's controls at the right of the top bar: the command palette, the theme (Automatic/Light/Dark) and the
    /// gear that opens Settings. Called inside a right-to-left layout, so the gear is drawn first and ends up rightmost.
    fn shell_buttons(&mut self, ui: &mut egui::Ui) {
        // Off the window's edge, and a finger's width between them.
        ui.add_space(8.0);
        if craft_icons::ui::button(ui, Icon::Settings, tl!("Settings")).clicked() {
            self.settings_open = true;
        }
        ui.add_space(6.0);
        let mut mode = self.editor.mode;
        let tooltip = i18n::tr_fmt("Theme: {mode}", &[("mode", tl!(mode.label()))]);
        if craft_icons::ui::theme_button(ui, &mut mode, &tooltip) {
            self.set_mode(ui.ctx(), mode);
        }
        ui.add_space(6.0);
        let shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::K));
        let search = i18n::tr_fmt("Search commands ({shortcut})", &[("shortcut", &shortcut)]);
        if craft_icons::ui::button(ui, Icon::Search, &search).clicked() {
            self.palette.open();
        }
    }

    /// The command palette, when open: runs what the user picked.
    fn palette(&mut self, ctx: &egui::Context) {
        if !self.palette.is_open() {
            return;
        }
        // The palette reads Enter, Esc and the arrows wherever the focus is: a question of the window takes its place.
        // (The update card keeps its own keys: `craft-update` takes them from the input.)
        if self.asking() {
            self.palette.close();
            return;
        }
        let commands = self.commands(ctx);
        let labels = craft_palette::Labels { placeholder: tl!("Search commands"), empty: tl!("No command matches.") };
        if let Some(id) = self.palette.show(ctx, &labels, &commands) {
            self.run_command(ctx, &id);
        }
    }

    /// The menu bar: the app's commands and Help.
    fn menus(&mut self, ui: &mut egui::Ui) {
        let mut quit = false;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tl!("File"), |ui| {
                if ui.button(tl!("New map")).clicked() {
                    self.new_map();
                    ui.close();
                }
                if ui.button(tl!("Open…")).clicked() {
                    self.ask_open(ui.ctx());
                    ui.close();
                }
                ui.separator();
                if ui.button(tl!("Save")).clicked() {
                    self.save(ui.ctx());
                    ui.close();
                }
                if ui.button(tl!("Save As…")).clicked() {
                    self.ask_save_as(ui.ctx());
                    ui.close();
                }
                ui.menu_button(tl!("Export"), |ui| {
                    for kind in edit::ExportKind::ALL {
                        if ui.button(tl!(kind.label())).clicked() {
                            self.ask_export(ui.ctx(), kind);
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button(tl!("Exit")).clicked() {
                    quit = true;
                    ui.close();
                }
            });
            // Edit and View live in the editor (they only touch it), so the headless tests can use
            // the same menus the window does.
            if let Some(mode) = edit::menus(ui, &mut self.editor) {
                self.set_mode(ui.ctx(), mode);
            }
            if std::mem::take(&mut self.editor.settings_requested) {
                self.settings_open = true;
            }
            crate::ai::menu(ui, &mut self.editor);
            ui.menu_button(tl!("Help"), |ui| {
                if ui.button(tl!("Keyboard and mouse")).clicked() {
                    self.editor.help_open = true;
                    ui.close();
                }
                if ui.button(tl!("Check for Updates…")).clicked() {
                    // The outcome shows in the About window, which is where a check belongs.
                    self.about_open = true;
                    self.updater.check_now(ui.ctx());
                    ui.close();
                }
                if ui.button(tl!("About Local Mindmap")).clicked() {
                    self.about_open = true;
                    ui.close();
                }
            });
        });
        if quit {
            self.request_close(ui.ctx());
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Every button says its shortcut on hover, and a disabled one says why it is off.
        let key = |ui: &egui::Ui, modifiers: egui::Modifiers, key: egui::Key| ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(modifiers, key));
        let command = egui::Modifiers::COMMAND;
        if ui.button(tl!("New map")).on_hover_text(key(ui, command, egui::Key::N)).clicked() {
            self.new_map();
        }
        if ui.button(tl!("Open…")).on_hover_text(key(ui, command, egui::Key::O)).clicked() {
            self.ask_open(ui.ctx());
        }
        if ui.button(tl!("Save")).on_hover_text(key(ui, command, egui::Key::S)).clicked() {
            self.save(ui.ctx());
        }
        if ui.button(tl!("Save As…")).on_hover_text(key(ui, command | egui::Modifiers::SHIFT, egui::Key::S)).clicked() {
            self.ask_save_as(ui.ctx());
        }
        ui.separator();
        let undo = key(ui, command, egui::Key::Z);
        if ui
            .add_enabled(self.editor.can_undo(), egui::Button::new(tl!("Undo")))
            .on_hover_text(&undo)
            .on_disabled_hover_text(tl!("Nothing to undo."))
            .clicked()
        {
            self.editor.undo();
        }
        let redo = key(ui, command | egui::Modifiers::SHIFT, egui::Key::Z);
        if ui
            .add_enabled(self.editor.can_redo(), egui::Button::new(tl!("Redo")))
            .on_hover_text(&redo)
            .on_disabled_hover_text(tl!("Nothing to redo."))
            .clicked()
        {
            self.editor.redo();
        }
        ui.separator();
        let selected = self.editor.selected.clone();
        if ui
            .add_enabled(selected.is_some(), egui::Button::new(tl!("New child")))
            .on_hover_text("Tab")
            .on_disabled_hover_text(tl!("Select a card first."))
            .clicked()
            && let Some(id) = &selected
        {
            self.editor.add_child(id);
        }
        if ui
            .add_enabled(selected.is_some(), egui::Button::new(tl!("Delete node")))
            .on_hover_text(key(ui, egui::Modifiers::NONE, egui::Key::Delete))
            .on_disabled_hover_text(tl!("Select a card first."))
            .clicked()
            && let Some(id) = &selected
        {
            self.editor.delete(id);
        }
        ui.separator();

        let label = self.editor.doc.file_label(tl!("An untitled map"));
        let dirty = if self.editor.doc.dirty { " *" } else { "" };
        let path = self.editor.doc.path.as_ref().map_or_else(|| tl!("An untitled map").to_string(), |p| p.display().to_string());

        // The zoom controls first (right to left), then the map name in what is left: on a narrow window the name
        // shortens with "…" instead of running under the buttons.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(tl!("Fit to window")).clicked() {
                self.editor.fit();
            }
            if ui.button("+").on_hover_text(tl!("Zoom in")).clicked() {
                self.editor.zoom_step(1.2);
            }
            ui.label(format!("{:.0}%", self.editor.view.zoom * 100.0));
            if ui.button("-").on_hover_text(tl!("Zoom out")).clicked() {
                self.editor.zoom_step(1.0 / 1.2);
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(format!("{label}{dirty}")).truncate()).on_hover_text(path);
            });
        });
    }

    /// The map itself, filling the rest of the window.
    fn page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        // Behind the file-changed dialog the toolbar is off too: a click of the frame that raised it
        // is already counted, and it must not start anything behind the dialog.
        let free = self.conflict.is_none();
        ui.add_enabled_ui(free, |ui| ui.horizontal(|ui| self.toolbar(ui)));
        ui.add_space(4.0);
        ui.separator();

        if self.error.is_some() || self.notice.is_some() {
            let (error, notice) = (self.error.clone(), self.notice.clone());
            ui.horizontal_wrapped(|ui| {
                if let Some(error) = error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if let Some(notice) = notice {
                    ui.label(notice);
                }
                if ui.button(tl!("Dismiss")).clicked() {
                    self.error = None;
                    self.notice = None;
                }
            });
            ui.separator();
        }

        if self.editor.doc.map.root().is_none() {
            ui.label(tl!("Nothing open."));
            ui.add_space(6.0);
            if ui.button(tl!("Open…")).clicked() {
                self.ask_open(ui.ctx());
            }
            return;
        }

        // A save may have put the file-changed dialog up in this frame (the toolbar's Save): the map
        // then takes no key, no click and no AI answer until it is answered (see `conflict.rs`).
        let held = self.conflict.is_some();
        if held {
            self.editor.in_front = edit::InFront::Modal;
        }
        self.editor.hold_map = held;
        ui.add_enabled_ui(!held, |ui| self.editor.ui(ui));
    }

    /// New map: a map with unsaved changes asks first.
    fn new_map(&mut self) {
        self.replace_map(None, Replace::New);
    }

    /// Open…: a map with unsaved changes asks first, then the picker opens.
    fn ask_open(&mut self, ctx: &egui::Context) {
        self.replace_map(Some(ctx), Replace::Open);
    }

    /// Replaces the open map now when it is clean; with unsaved changes (also those still in a field), the prompt asks first
    /// (`replace_prompt`). `ctx` is only needed to open the picker at once.
    fn replace_map(&mut self, ctx: Option<&egui::Context>, what: Replace) {
        match ctx {
            Some(ctx) if !self.editor.is_unsaved() => self.do_replace(ctx, what),
            None if !self.editor.is_unsaved() && what == Replace::New => self.new_blank(),
            _ => self.replace = Some(what),
        }
    }

    fn do_replace(&mut self, ctx: &egui::Context, what: Replace) {
        match what {
            Replace::New => self.new_blank(),
            Replace::Open => {
                // A map with unsaved edits gets here only from "Don't save": those edits may go.
                let agreed = self.editor.is_unsaved().then(|| self.editor.map_with_drafts());
                if self.pick_map_to_open(ctx) {
                    self.open_over = agreed;
                }
            }
            Replace::Path(path) => self.open_path(path),
        }
    }

    fn new_blank(&mut self) {
        self.editor.replace(edit::new_document());
        self.pending = None;
        self.error = None;
        self.notice = None;
    }

    /// The unsaved-changes prompt for New map, Open or a dropped file: Save (then replace, once
    /// the file is written), Don't save (replace now) or Cancel (keep the map).
    fn replace_prompt(&mut self, ui: &mut egui::Ui) {
        if self.replace.is_none() || self.close.is_confirming() || self.conflict.is_some() {
            return;
        }
        let Some(choice) = close::prompt(ui) else { return };
        let Some(what) = self.replace.take() else { return };
        let ctx = ui.ctx().clone();
        match choice {
            close::Choice::Cancel => {}
            close::Choice::Discard => self.do_replace(&ctx, what),
            close::Choice::Save => match self.editor.doc.path.clone() {
                Some(path) => self.save_own(&ctx, path, Then::Replace(what)),
                None => {
                    // The picker could not start: no save, so no replacement either.
                    if self.ask_save_as(&ctx) {
                        self.replace_after_save = Some(what);
                    }
                }
            },
        }
    }

    fn pick_map_to_open(&mut self, ctx: &egui::Context) -> bool {
        self.ask_picker(Pending::Open, |pickers| pickers.ask_file(ctx, tl!("Open a mind map."), Some((tl!("Mind map"), MAP_EXTENSIONS))))
    }

    fn ask_save_as(&mut self, ctx: &egui::Context) -> bool {
        let name = localmindmap_io::suggested_name(self.editor.doc.map.title());
        self.ask_picker(Pending::SaveAs, |pickers| {
            pickers.ask_save_file(ctx, tl!("Save the mind map"), &name, Some((tl!("Mind map"), MAP_EXTENSIONS)))
        })
    }

    /// Asks where to write an export, with the map's own name and the format's extension.
    fn ask_export(&mut self, ctx: &egui::Context, kind: edit::ExportKind) -> bool {
        let stem = localmindmap_io::suggested_name(self.editor.doc.map.title());
        let stem = stem.strip_suffix(".tmind").unwrap_or(&stem).to_string();
        let name = format!("{stem}.{}", kind.extension());
        self.ask_picker(Pending::Export(kind), |pickers| {
            pickers.ask_save_file(ctx, tl!("Export the map"), &name, Some((tl!(kind.label()), &[kind.extension()])))
        })
    }

    /// Opens a picker for `what`, and remembers `what` as what its answer is for. One picker at a
    /// time: while one is open (or its answer has not been taken yet) nothing starts and what the
    /// open one is for is left alone, so its answer still does what it was asked for. Returns whether
    /// the picker started.
    fn ask_picker(&mut self, what: Pending, start: impl FnOnce(&Pickers) -> bool) -> bool {
        if self.pickers.busy() {
            log::debug!("a file picker is already open");
            return false;
        }
        if !start(&self.pickers) {
            log::warn!("the file picker could not start");
            return false;
        }
        self.pending = Some(what);
        true
    }

    /// Writes the map in `kind` to `path`. The file is written atomically, like a map.
    fn export_to(&mut self, path: &Path, kind: edit::ExportKind) {
        // As a save: the file has what is on the screen.
        self.editor.settle_drafts();
        let bytes = match self.editor.export(kind) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.error = Some(i18n::tr_fmt("the map could not be exported: {error}", &[("error", &e)]));
                return;
            }
        };
        match localmindmap_io::save_bytes(&bytes, path) {
            Ok(()) => self.error = None,
            Err(e) => self.error = Some(i18n::tr_fmt("the map could not be exported: {error}", &[("error", &e.to_string())])),
        }
    }

    /// Save, asking for a path the first time. The map's own file is checked first (`conflict.rs`).
    fn save(&mut self, ctx: &egui::Context) {
        match self.editor.doc.path.clone() {
            Some(path) => self.save_own(ctx, path, Then::Stay),
            None => {
                self.ask_save_as(ctx);
            }
        }
    }

    /// Writes the map to `path` whatever the file holds: a file the person picked in Save As (the
    /// picker asks before replacing one), or Overwrite in the file-changed dialog.
    fn save_to(&mut self, path: &Path) -> bool {
        // What is typed in a card or a note and not confirmed yet is part of the map being saved.
        self.editor.settle_drafts();
        match self.editor.doc.save(path) {
            Ok(()) => {
                self.after_write();
                true
            }
            Err(e) => {
                self.error = Some(i18n::tr_fmt("the map could not be saved: {error}", &[("error", &e.to_string())]));
                false
            }
        }
    }

    /// The map was just written to its file: the unsaved mark and the strip's old message go.
    fn after_write(&mut self) {
        self.editor.mark_saved();
        self.error = None;
        self.notice = None;
    }

    /// A close was requested (the window's button, File → Quit, or the update restart). A dirty map
    /// shows the unsaved-changes prompt instead of closing; the OS close is cancelled by the caller.
    /// While the file-changed dialog is up the request is dropped: that dialog is the one decision
    /// on screen, and the window stays.
    fn request_close(&mut self, ctx: &egui::Context) {
        if self.conflict.is_some() {
            return;
        }
        if self.close.request(self.editor.is_unsaved()) {
            // The modal asks; the window stays.
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// "Save" in the unsaved-changes prompt: save to the known path, or ask for one first.
    fn save_for_close(&mut self, ctx: &egui::Context) {
        match self.editor.doc.path.clone() {
            Some(path) => self.save_own(ctx, path, Then::Close),
            None => {
                if !self.ask_save_as(ctx) {
                    // The picker could not start: there is no save and no close.
                    self.close.picker_cancelled();
                }
            }
        }
    }

    /// The unsaved-changes modal, drawn last so it sits above everything.
    fn close_prompt(&mut self, ui: &mut egui::Ui) {
        if !self.close.is_confirming() || self.conflict.is_some() {
            return;
        }
        let Some(choice) = close::prompt(ui) else { return };
        let ctx = ui.ctx().clone();
        match self.close.choose(choice) {
            Outcome::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Outcome::Stay => {}
            Outcome::SaveThenClose => self.save_for_close(&ctx),
        }
    }

    fn open_path(&mut self, path: PathBuf) {
        match Document::open(&path) {
            Ok(doc) => {
                self.editor.replace(doc);
                self.error = None;
                self.notice = None;
            }
            Err(e) => self.error = Some(i18n::tr_fmt("the map could not be opened: {error}", &[("error", &e.to_string())])),
        }
    }

    /// The window title says which map this is and whether it has unsaved edits.
    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let label = self.editor.doc.file_label(tl!("An untitled map"));
        let dirty = if self.editor.doc.dirty { "*" } else { "" };
        let title = format!("{} — {label}{dirty}", APP.name);
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    /// Whether one of the window's own questions is up: save over a file that changed, save before closing or replacing
    /// the map, recover a crashed window's copy.
    fn asking(&self) -> bool {
        self.conflict.is_some() || self.close.is_confirming() || self.replace.is_some() || !self.offers.is_empty()
    }

    /// Whether the update card or another modal, or a question of the window's, is over everything.
    fn under_a_modal(&self, ctx: &egui::Context) -> bool {
        // egui knows the modal of the last frame; `craft-update` keeps the keys of its card by itself, and this doesn't
        // count on it. The progress of an update is a strip in the corner, not modal, and covers nothing.
        ctx.memory(|memory| memory.top_modal_layer()).is_some() || self.asking()
    }

    /// Whether a card or a dialog is over the window: a modal, a question of the window's, the Settings or the About.
    /// The window's keys and the files dropped are not for what is behind it.
    fn covered(&self, ctx: &egui::Context) -> bool {
        self.under_a_modal(ctx) || self.settings_open || self.about_open
    }

    /// What the editor has in front of it this frame.
    fn in_front(&self, ctx: &egui::Context) -> edit::InFront {
        if self.under_a_modal(ctx) {
            edit::InFront::Modal
        } else if self.palette.is_open() {
            edit::InFront::Palette
        } else if self.settings_open || self.about_open {
            edit::InFront::Window
        } else {
            edit::InFront::Nothing
        }
    }

    /// The file commands. The map's own keys (arrows, Tab, Enter, undo) are the editor's. Behind a card or a dialog
    /// they wait, and so does the palette's; the `Esc` of the file-changed dialog is taken here, for the dialog.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        self.conflict_escape = self.conflict.is_some() && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if self.covered(ctx) {
            return;
        }
        // Ctrl+K also closes the palette. While it is open, or with a window of the map's or of the AI's open, the file
        // commands wait too, but for the saves: of a note being written, and beside the Help, which lists them.
        if (self.palette.is_open() || !self.editor.window_open()) && craft_palette::Palette::shortcut_pressed(ctx) {
            self.palette.toggle();
            return;
        }
        let window = self.editor.window_open();
        let saves = self.editor.note.is_some() || (self.editor.help_open && self.editor.move_to.is_none() && !self.editor.ai.window_open());
        if self.palette.is_open() || (window && !saves) {
            return;
        }
        let (new, open, save, save_as) = ctx.input(|i| {
            let command = i.modifiers.command;
            (
                command && i.key_pressed(egui::Key::N),
                command && i.key_pressed(egui::Key::O),
                command && i.key_pressed(egui::Key::S) && !i.modifiers.shift,
                command && i.key_pressed(egui::Key::S) && i.modifiers.shift,
            )
        });
        if new && !window {
            self.new_map();
        }
        if open && !window {
            self.ask_open(ctx);
        }
        if save_as {
            self.ask_save_as(ctx);
        } else if save {
            self.save(ctx);
        }
    }

    /// A map dropped on the window opens, like a file passed on the command line.
    fn take_dropped_files(&mut self, ctx: &egui::Context) {
        // Not behind a card, a dialog or a window: it would put a second question on the screen, or replace the map
        // under what the person is doing.
        if self.covered(ctx) || self.palette.is_open() || self.editor.window_open() {
            return;
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(path) = dropped.into_iter().next() {
            self.replace_map(Some(ctx), Replace::Path(path));
        }
    }

    /// The language row of Settings: the label, then the selector (two grid cells).
    fn language_picker(&mut self, ui: &mut egui::Ui) {
        let label = ui.label(tl!("Language"));
        ui.horizontal(|ui| {
            let current = i18n::code();
            let combo = egui::ComboBox::from_id_salt("language").selected_text(i18n::name_of(current)).show_ui(ui, |ui| {
                for (code, name) in i18n::languages() {
                    if ui.selectable_label(code == current, name).clicked() && code != current {
                        self.prefs.language = code.to_string();
                        i18n::set_lang(i18n::resolve(&self.prefs.language));
                        self.remember();
                    }
                }
            });
            combo.response.labelled_by(label.id);
            if self.prefs.language == i18n::AUTO {
                ui.label(tl!("(following the system)"));
            }
        });
    }

    /// The startup update check row of Settings: the label, then the checkbox (two grid cells). Off,
    /// the check at start does not run; "Check for Updates…" in About still does.
    fn startup_update_check(&mut self, ui: &mut egui::Ui) {
        let label = ui.label(tl!("Check for updates at startup"));
        if ui.checkbox(&mut self.prefs.check_updates_at_startup, "").labelled_by(label.id).changed() {
            self.remember();
        }
    }

    /// The app-drawn title bar, when the desktop leaves the frame to the app (GNOME on Wayland;
    /// see `craft-window`).
    fn header_bar(&mut self, ui: &mut egui::Ui, layout: &craft_window::Layout) {
        egui::Panel::top("title_bar").show(ui, |ui| {
            craft_window::title_bar::empty_area(ui, ui.max_rect());
            ui.horizontal(|ui| {
                for button in &layout.left {
                    if window_button(ui, *button) {
                        self.request_close(ui.ctx());
                    }
                }
                // Off behind the file-changed dialog, like the toolbar (the window buttons stay).
                let free = self.conflict.is_none();
                ui.add_enabled_ui(free, |ui| self.menus(ui));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for button in layout.right.iter().rev() {
                        if window_button(ui, *button) {
                            self.request_close(ui.ctx());
                        }
                    }
                    ui.add_enabled_ui(free, |ui| self.shell_buttons(ui));
                });
            });
        });
    }

    fn about(&mut self, ui: &mut egui::Ui) {
        let mut open = self.about_open;
        let popup_was_open = egui::Popup::is_any_open(ui.ctx());
        egui::Window::new(tl!("About Local Mindmap"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                ui.heading(APP.name);
                ui.label(i18n::tr_fmt("version {version}", &[("version", env!("CARGO_PKG_VERSION"))]));
                ui.label(APP.tagline);
                ui.add_space(6.0);
                ui.hyperlink_to(APP.repo, APP.repo_url());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let checking = matches!(self.updater.status(), Status::Checking);
                    if ui.add_enabled(!checking, egui::Button::new(tl!("Check for Updates…"))).clicked() {
                        self.updater.check_now(ui.ctx());
                    }
                    match self.updater.status() {
                        Status::Idle => {}
                        Status::Checking => {
                            ui.spinner();
                        }
                        Status::UpToDate => {
                            ui.label(tl!("You are on the newest version."));
                        }
                        Status::Failed(reason) => {
                            ui.label(i18n::tr_fmt("checking for updates failed: {reason}", &[("reason", reason)]));
                        }
                    };
                });
            });
        if open && self.escape_closes(ui.ctx(), popup_was_open) {
            open = false;
        }
        self.about_open = open;
    }

    /// Esc closes a window of the shell (egui answers Esc only for `Modal`; these are `Window`s).
    /// Not while a text field has the keyboard (its Esc is its own), the palette is open (its Esc
    /// is the palette's, which is drawn after and closes itself), a modal is over it (the update card's Esc is
    /// the card's), or a popup was open when the
    /// window started being drawn (`popup_was_open`: the Esc that closes a dropdown inside
    /// Settings is the dropdown's, and the dropdown has already closed itself by then), or when it
    /// closed a card's field or the card's menu this frame (egui has taken the focus by now).
    fn escape_closes(&self, ctx: &egui::Context, popup_was_open: bool) -> bool {
        !popup_was_open
            && !self.editor.escape_used
            && !self.palette.is_open()
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|memory| memory.top_modal_layer()).is_none()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
    }

    /// Settings: the interface language, the theme and whether the update check runs at startup (the
    /// gear and Edit > Settings… open it).
    fn settings(&mut self, ui: &mut egui::Ui) {
        let mut open = self.settings_open;
        let popup_was_open = egui::Popup::is_any_open(ui.ctx());
        let mut mode = self.editor.mode;
        egui::Window::new(tl!("Settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                egui::Grid::new("settings").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    self.language_picker(ui);
                    ui.end_row();
                    ui.label(tl!("Theme"));
                    ui.horizontal(|ui| {
                        for choice in ThemeMode::EVERY {
                            ui.selectable_value(&mut mode, choice, tl!(choice.label()));
                        }
                    });
                    ui.end_row();
                    self.startup_update_check(ui);
                    ui.end_row();
                });
            });
        if mode != self.editor.mode {
            self.set_mode(ui.ctx(), mode);
        }
        if open && self.escape_closes(ui.ctx(), popup_was_open) {
            open = false;
        }
        self.settings_open = open;
    }
}

/// Whether the update check at startup runs: the Settings choice, on by default.
pub(crate) fn wants_the_startup_update_check(prefs: &Prefs) -> bool {
    prefs.check_updates_at_startup
}

impl eframe::App for LocalApp {
    /// Work that is not drawing: the update check, the pickers' answers and the window commands.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The check at startup, only when the person did not turn it off in Settings (the manual
        // "Check for Updates…" stays). The decision is a function of its own because running it for
        // real starts a network request, which a test does not do.
        if wants_the_startup_update_check(&self.prefs) {
            self.updater.check_at_start(ctx);
        }
        self.updater.tick(ctx);

        // "System" follows the OS while the app runs.
        if self.editor.mode == ThemeMode::System {
            let theme = self.resolved_theme(ctx);
            if theme != self.editor.theme {
                self.editor.set_theme(theme);
                theme.apply(ctx);
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            self.os_close_request(ctx);
        }
        self.take_picker_answers(ctx);
        self.shortcuts(ctx);
        self.take_dropped_files(ctx);
        self.sync_window_title(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    /// The window is going away normally (a clean map, or "Don't save"): no recovery copy stays.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown_recovery();
    }

    /// Windows is signing out or shutting down.
    fn on_session_end(&mut self, ending: &eframe::SessionEnding) {
        self.before_the_session_ends(ending.phase);
    }
}

impl LocalApp {
    /// Windows asks whether the session may end (`Query`), ends it (`Ending`), or gives it up (`Cancelled`), and may
    /// end the process as soon as `Ending` is handled. The unsaved map, with what is typed in a card or a note, goes to
    /// the recovery copy, which the next start offers; the map's own file is not written, nothing is asked and nothing
    /// waits. The fields stay as they are: the person may go on typing if the session does.
    ///
    /// Windows gives about 5 seconds for all of it together, then kills the process. The waits for a copy that another
    /// program holds add up to 2 seconds at most: in each of the two phases, half a second to replace it and, when that
    /// fails, half a second to delete the temporary file. The settings wait for nobody. The disk's own time comes on
    /// top and has no limit here: the copy and the settings are synced to it before they take their places.
    pub(crate) fn before_the_session_ends(&mut self, phase: eframe::SessionEndPhase) {
        self.session_ending = phase != eframe::SessionEndPhase::Cancelled;
        if !self.session_ending {
            self.session_tried_the_settings = false;
            return;
        }
        let editor = &self.editor;
        if let Some(store) = &mut self.recovery {
            let with_drafts = || editor.map_with_drafts();
            let drafts: recovery::Drafts<'_> = if editor.has_typed_draft() { Some(&with_drafts) } else { None };
            let now = Instant::now();
            // With nothing unsaved, a copy that is still there goes.
            let kept = if editor.is_unsaved() { store.write_now(&editor.doc, drafts, now) } else { store.tick(&editor.doc, None, now).map(drop) };
            if let Err(e) = kept {
                log::warn!("recovery: the session is ending and the copy could not be written: {e}");
            }
        } else if editor.is_unsaved() {
            log::warn!("recovery: the session is ending with unsaved changes, and there is no folder for a copy");
        }
        // A choice whose save had failed gets one more try, once and after the copy: without waiting for another window
        // and without a word on the screen, which nobody would read, or which would be old news if the session goes on.
        if self.store.is_pending(&self.prefs) && !std::mem::replace(&mut self.session_tried_the_settings, true) {
            match self.store.save_at_once(&self.prefs) {
                Ok(()) => self.save_failed = false,
                Err(e) => log::warn!("prefs: the session is ending and the settings could not be saved: {e}"),
            }
        }
    }

    /// Whether closing the app now would cut something the person or an agent started: unsaved changes (also those
    /// still in a field), a question on the screen, a file dialog, an answer of the AI, a command of the control
    /// channel. An update waits for it to close the app.
    fn work_in_progress(&self) -> bool {
        self.editor.is_unsaved()
            || self.asking()
            || self.pickers.busy()
            || self.editor.ai.busy()
            || self.control.as_ref().is_some_and(crate::automation::control::Control::is_answering)
    }

    /// The update card for this frame (`show` is [`Updater::show_if`]), and what it asks for.
    pub(crate) fn update_step(&mut self, ctx: &egui::Context, show: impl FnOnce(&mut Updater, &egui::Context, bool) -> Action) {
        let can_close = !self.work_in_progress();
        match show(&mut self.updater, ctx, can_close) {
            Action::None => {}
            Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            // The update is installed: close through the normal path (the guard still asks if the map is dirty), and
            // the helper restarts us.
            Action::Close => self.request_close(ctx),
        }
    }

    /// The window wants to close (its X, `Alt+F4`, the taskbar): a dirty map cancels the close and
    /// shows the prompt; with the file-changed dialog up the close is cancelled and the dialog stays.
    fn os_close_request(&mut self, ctx: &egui::Context) {
        if self.conflict.is_some() || self.close.request(self.editor.is_unsaved()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    /// The answers of the file pickers, and the actions that waited for them. An answer that arrives
    /// while the file-changed dialog is up waits for it: it would save or replace the map the person is
    /// deciding about.
    fn take_picker_answers(&mut self, ctx: &egui::Context) {
        if self.conflict.is_some() {
            return;
        }
        self.use_picker_answers(ctx);
    }

    /// Acts on the pickers' answers, each as what its picker was asked for.
    fn use_picker_answers(&mut self, ctx: &egui::Context) {
        for picked in self.pickers.take() {
            let pending = self.pending.take();
            match picked {
                Picked::File(path) => match pending {
                    Some(Pending::SaveAs) => {
                        self.saved_as(ctx, &path);
                    }
                    Some(Pending::Export(kind)) => self.export_to(&path, kind),
                    Some(Pending::Open) => self.open_picked(ctx, path),
                    // An answer is only ever acted on as what its picker was asked for.
                    None => log::warn!("a file picker answered with nothing waiting for it; the file was not used"),
                },
            }
        }
        // A cancelled picker is silence: drop the pending action, and the close that was waiting
        // for that save (a save-as the user backed out of must not close the window later).
        if !self.pickers.busy()
            && let Some(cancelled) = self.pending.take()
        {
            self.open_over = None;
            if cancelled == Pending::SaveAs {
                self.close.picker_cancelled();
                self.replace_after_save = None;
            }
        }
    }

    /// The Save As picker's answer: writes there, then what waited for that save (a close, another
    /// map) goes on if it wrote. Returns whether it wrote.
    fn saved_as(&mut self, ctx: &egui::Context, path: &Path) -> bool {
        let ok = self.save_to(path);
        if self.close.saved(ok) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // A replacement that waited for this save goes ahead only if it wrote.
        if let Some(what) = self.replace_after_save.take()
            && ok
        {
            self.do_replace(ctx, what);
        }
        ok
    }

    /// The Open picker's answer. The map may have been edited while the picker was open: unless
    /// those edits were already let go ("Don't save" before the picker), it asks first, as a dropped
    /// file does.
    fn open_picked(&mut self, ctx: &egui::Context, path: PathBuf) {
        // By what the map says: a field that closed behind the picker may have moved its `updatedAt` alone.
        let let_go = self.open_over.take().is_some_and(|mut agreed| {
            let now = self.editor.map_with_drafts();
            agreed.updated_at = now.updated_at;
            agreed == now
        });
        if self.editor.is_unsaved() && !let_go {
            self.replace_map(Some(ctx), Replace::Path(path));
        } else {
            self.open_path(path);
        }
    }
}

impl LocalApp {
    /// The app as the headless tests build it: no `eframe` creation context, no saved preferences read or written
    /// (the caller's `prefs` are used as given; what a test saves goes to a folder of its own).
    #[cfg(test)]
    pub(crate) fn for_test(frame: craft_window::Frame, prefs: Prefs, doc: Document, mode: ThemeMode) -> Self {
        let theme = crate::theme::Theme::resolve(mode, true);
        let mut editor = Editor::new(doc);
        editor.set_theme(theme);
        editor.mode = mode;
        Self {
            updater: crate::system::updater(),
            pickers: Pickers::default(),
            frame,
            about_open: false,
            settings_open: false,
            palette: craft_palette::Palette::default(),
            store: Store::with(crate::prefs::file().expect("the folder of the test"), prefs.clone()),
            prefs,
            save_failed: false,
            editor,
            pending: None,
            close: close::Guard::default(),
            replace: None,
            replace_after_save: None,
            open_over: None,
            error: None,
            notice: None,
            conflict: None,
            conflict_escape: false,
            refocus: None,
            window_title: String::new(),
            control: None,
            roots: None,
            recovery: None,
            offers: VecDeque::new(),
            recovery_failed: false,
            session_ending: false,
            session_tried_the_settings: false,
        }
    }

    /// Which shell window to show, for the tests.
    #[cfg(test)]
    pub(crate) fn show_for_test(&mut self, what: Shell) {
        match what {
            Shell::About => self.about_open = true,
            Shell::Settings => self.settings_open = true,
            Shell::Palette => self.palette.open(),
            Shell::Unsaved => {
                self.editor.doc.dirty = true;
                self.request_close(&egui::Context::default());
            }
            // A copy offered without a folder behind it: the dialog only.
            Shell::Recover => {
                let mut map = self.editor.doc.map.clone();
                map.title = Some("Recovered".into());
                self.offers.push_back(recovery::Found {
                    id: "test".into(),
                    path: Some("C:\\Users\\qa\\Documentos\\mapas\\protocolo-de-sepse-hospital-universitario.tmind".into()),
                    taken_at: recovery::now_secs().saturating_sub(600),
                    map,
                    disk: None,
                });
            }
            Shell::Conflict => {
                self.raise_conflict_for_test("C:\\Users\\qa\\Documentos\\mapas\\protocolo-de-sepse-hospital-universitario.tmind".into(), true)
            }
            Shell::ConflictUnknown => {
                self.raise_conflict_for_test("C:\\Users\\qa\\Documentos\\mapas\\protocolo-de-sepse-hospital-universitario.tmind".into(), false)
            }
        }
    }

    /// Points the recovery folder of a test window at `root` and looks for copies there, as the
    /// window does at start with the user's folder.
    #[cfg(test)]
    pub(crate) fn attach_recovery_for_test(&mut self, root: PathBuf) {
        self.start_recovery(Some(root));
    }

    /// This window's recovery copy, written or not.
    #[cfg(test)]
    pub(crate) fn own_copy_for_test(&self) -> Option<PathBuf> {
        self.recovery.as_ref().map(recovery::Recovery::own_copy)
    }

    /// The window closed normally: its recovery copy (if any) and its session go. At the end of a Windows session what
    /// is unsaved was not given up by anybody, and its copy stays.
    pub(crate) fn shutdown_recovery(&mut self) {
        let Some(store) = self.recovery.take() else { return };
        if self.session_ending && self.editor.is_unsaved() {
            store.leave();
        } else if let Err(e) = store.close() {
            log::warn!("recovery: the session could not be closed: {e}");
        }
    }

    #[cfg(test)]
    pub(crate) fn language(&self) -> String {
        self.prefs.language.clone()
    }

    /// The interface language of a test window (nothing is saved).
    #[cfg(test)]
    pub(crate) fn set_language_for_test(&mut self, code: &str) {
        self.prefs.language = code.to_string();
    }

    /// Whether the close guard let the window close.
    #[cfg(test)]
    pub(crate) fn close_allowed_for_test(&self) -> bool {
        self.close.is_allowed()
    }

    #[cfg(test)]
    pub(crate) fn theme(&self) -> crate::theme::Theme {
        self.editor.theme
    }

    #[cfg(test)]
    pub(crate) fn check_updates_at_startup(&self) -> bool {
        self.prefs.check_updates_at_startup
    }

    #[cfg(test)]
    pub(crate) fn palette_open(&self) -> bool {
        self.palette.is_open()
    }

    #[cfg(test)]
    pub(crate) fn replace_confirming(&self) -> bool {
        self.replace.is_some()
    }

    #[cfg(test)]
    pub(crate) fn close_confirming(&self) -> bool {
        self.close.is_confirming()
    }

    /// Asks where to write an export, as the File menu's Export entries do.
    #[cfg(test)]
    pub(crate) fn ask_export_for_test(&mut self, ctx: &egui::Context, kind: edit::ExportKind) -> bool {
        self.ask_export(ctx, kind)
    }

    /// Opens the update prompt, as the check at start does when it finds a release.
    #[cfg(test)]
    pub(crate) fn offer_update_for_test(&mut self) {
        self.updater.offer_without_a_pause(craft_update::Release {
            tag: "v9.9.9".into(),
            name: "Local Mindmap v9.9.9".into(),
            html_url: "https://example.invalid/9.9.9".into(),
            ..Default::default()
        });
    }

    #[cfg(test)]
    pub(crate) fn settings_file_for_test(&self) -> PathBuf {
        self.store.file().to_path_buf()
    }

    /// The choice in the Settings window, made and saved.
    #[cfg(test)]
    pub(crate) fn set_update_check_for_test(&mut self, check: bool) {
        self.prefs.check_updates_at_startup = check;
        self.remember();
    }

    #[cfg(test)]
    pub(crate) fn update_prompt_open(&self) -> bool {
        self.updater.prompt_open()
    }

    #[cfg(test)]
    pub(crate) fn settings_or_about_open(&self) -> bool {
        self.settings_open || self.about_open
    }

    #[cfg(test)]
    pub(crate) fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// The keyboard shortcuts and dropped files of the window, which `logic` handles (it needs
    /// an `eframe::Frame`, which the headless tests do not have).
    #[cfg(test)]
    pub(crate) fn window_input_for_test(&mut self, ctx: &egui::Context) {
        self.take_picker_answers(ctx);
        self.shortcuts(ctx);
        self.take_dropped_files(ctx);
    }

    /// A close asked by the app itself (File > Exit, the updater closing to install).
    #[cfg(test)]
    pub(crate) fn request_close_for_test(&mut self, ctx: &egui::Context) {
        self.request_close(ctx);
    }

    /// The window's close request (its X), as `logic` handles it.
    #[cfg(test)]
    pub(crate) fn os_close_request_for_test(&mut self, ctx: &egui::Context) {
        self.os_close_request(ctx);
    }

    /// The file pickers of a test window: they never show a dialog (see `Pickers`).
    #[cfg(test)]
    pub(crate) fn pickers_for_test(&self) -> &Pickers {
        &self.pickers
    }

    #[cfg(test)]
    pub(crate) fn draw_for_test(&mut self, ui: &mut egui::Ui) {
        self.draw(ui);
    }

    /// The whole window, without the `eframe::Frame` (which the headless tests do not have).
    fn draw(&mut self, ui: &mut egui::Ui) {
        // The control channel (`--control PORT`): answer what the agent asked, with the map's state.
        self.pump_control(ui.ctx());
        match self.frame.clone() {
            craft_window::Frame::App(layout) => self.header_bar(ui, &layout),
            // The desktop draws the frame; the menus still need a strip inside the window.
            craft_window::Frame::Desktop => {
                egui::Panel::top("menu_bar").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Off behind the file-changed dialog, like the toolbar.
                        if self.conflict.is_some() {
                            ui.disable();
                        }
                        self.menus(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.shell_buttons(ui));
                    });
                });
            }
        }

        // The palette, the Settings and About windows, the unsaved-changes prompt and the update
        // card are drawn after the map (below): while one is open, the map must not take a key
        // (they open with nothing focused, which the map cannot see), so the map is told before
        // it is drawn.
        self.editor.in_front = self.in_front(ui.ctx());
        self.editor.escape_used = false;
        egui::CentralPanel::default_margins().show(ui, |ui| self.page(ui));

        if self.about_open {
            self.about(ui);
        }
        if self.settings_open {
            self.settings(ui);
        }
        self.palette(ui.ctx());

        // The update prompt and its progress, drawn last so it sits above the window's content.
        self.update_step(ui.ctx(), Updater::show_if);

        // The unsaved-changes modal is the last thing drawn, so it sits above everything.
        self.close_prompt(ui);
        self.replace_prompt(ui);
        self.recovery_prompt(ui);
        // After the prompts: their Save may be the one that found the file changed on disk.
        self.give_back_focus(ui);
        self.conflict_dialog(ui);
        if self.refocus.is_some() {
            ui.ctx().request_repaint();
        }
        // After everything that can edit, save or replace the map this frame.
        self.keep_recovery_copy(ui.ctx(), Instant::now());
    }
}

/// One window button of the app-drawn header bar. Returns true when the close button was clicked:
/// the caller routes it through the unsaved-changes guard instead of closing blindly.
fn window_button(ui: &mut egui::Ui, button: craft_window::Button) -> bool {
    let (label, tooltip) = match button {
        craft_window::Button::Minimize => ("-", tl!("Minimize")),
        craft_window::Button::Maximize => ("[]", tl!("Maximize")),
        craft_window::Button::Close => ("x", tl!("Close")),
    };
    if ui.button(label).on_hover_text(tooltip).clicked() {
        match button {
            craft_window::Button::Minimize => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            craft_window::Button::Maximize => {
                let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            craft_window::Button::Close => return true,
        }
    }
    false
}
