//! The application: Capture / Editor tabs, settings dialog, keyboard and window lifecycle.
//!
//! `App` is the only GPUI view. The capture and editor screens are plain state that it owns, and the
//! `render` functions of their modules draw them. The threads that capture, play and export wake it up
//! through a channel (`Repaint`), and it also ticks on its own a few times per second.

use crate::audio::AudioOut;
use crate::capture_view::{self, CaptureView, RecState, Repaint};
use crate::devices::{self, Device};
use crate::editlist::EditList;
use crate::editor_view::{self, EditorView, Question};
use crate::events::{self, Event};
use crate::i18n::{self, tr, trf};
use crate::quality::{self, Encoding, Quality};
use crate::session::TapeEndAction;
use crate::settings::{self, Settings, TAPE_END_SECONDS};
use crate::text_input::{InputEvent, TextInput};
use crate::timeline::{self, TimelineState};
use crate::ui::{self, Picture, Theme};
use gpui::{
    actions, canvas, div, prelude::*, px, AnyElement, ClickEvent, Context, DispatchPhase, Div, Entity, FocusHandle, Focusable,
    HitboxBehavior, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions, ScrollHandle,
    SharedString, Subscription, Window,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type Cx<'a> = Context<'a, App>;

actions!(recwind, [OpenSettings, Quit]);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Capture,
    Editor,
}

/// The text boxes of the application.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FieldId {
    MaxMinutes,
    TapeEndSeconds,
    CustomArgs,
    HookCommand,
    HookUrl,
    ClipOnTimeline,
    ExportName(usize),
    ExportFile,
    ExportFolder,
}

/// The dialogs that wait for an answer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Modal {
    Settings,
    Quit,
    RecordingError,
    Overwrite,
    Editor(Question),
}

struct SettingsDialog {
    video: Vec<Device>,
    audio: Vec<Device>,
    value: Settings,
    /// what came of "Send a test": failures arrive on the channel
    test: Option<String>,
    test_errors: (Sender<String>, Receiver<String>),
    scroll: ScrollHandle,
}

impl SettingsDialog {
    fn new(current: &Settings) -> Self {
        Self::with(devices::video_devices(), devices::audio_devices(), current.clone())
    }

    fn with(video: Vec<Device>, audio: Vec<Device>, value: Settings) -> Self {
        SettingsDialog { video, audio, value, test: None, test_errors: channel(), scroll: ScrollHandle::new() }
    }

    /// What is wrong with the options of ffmpeg, if Custom is chosen.
    fn custom_problem(&self) -> Option<&'static str> {
        let v = &self.value;
        if Quality::from_key(&v.quality) != Quality::Custom || Encoding::from_settings(Quality::Custom, &v.custom_args).is_ok() {
            None
        } else if v.custom_args.trim().is_empty() {
            Some(tr("Write the ffmpeg options to use."))
        } else {
            Some(tr("These options cannot be read: check the quotes."))
        }
    }

    fn command_problem(&self) -> Option<&'static str> {
        quality::split_args(&self.value.hook_command).err().map(|_| tr("This command cannot be read: check the quotes."))
    }

    fn url_problem(&self) -> Option<&'static str> {
        let url = self.value.hook_url.trim();
        let ok = url.is_empty() || url.starts_with("http://") || url.starts_with("https://");
        (!ok).then(|| tr("The URL must start with http:// or https://"))
    }

    fn can_save(&self) -> bool {
        self.custom_problem().is_none() && self.command_problem().is_none() && self.url_problem().is_none()
    }
}

fn tape_end_label(a: TapeEndAction) -> &'static str {
    match a {
        TapeEndAction::Stop => tr("Stop and save"),
        TapeEndAction::Notify => tr("Only notify"),
        TapeEndAction::Off => tr("Off"),
    }
}

fn tape_end_hint(a: TapeEndAction) -> &'static str {
    match a {
        TapeEndAction::Stop => {
            tr("When the VCR shows a blue or black screen for this long, the recording stops and the blue screen is cut off.")
        }
        TapeEndAction::Notify => {
            tr("When the VCR shows a blue or black screen for this long, you are told, and the recording goes on.")
        }
        TapeEndAction::Off => tr("The recording goes on until you stop it or it reaches its maximum duration."),
    }
}

pub struct App {
    pub settings: Settings,
    audio: Option<AudioOut>,
    pub capture: CaptureView,
    pub preview: Picture,
    pub editor: Option<EditorView>,
    /// the cuts made in the videos that were open before, to find them again on going back to one
    edits: HashMap<PathBuf, EditList>,
    tab: Tab,
    dialog: Option<SettingsDialog>,
    status: String,
    repaint: Repaint,
    last_tick: Instant,
    /// has the focus when no text box does, so the keyboard shortcuts always work
    focus: FocusHandle,
    fields: HashMap<FieldId, (Entity<TextInput>, Subscription)>,
    /// the clip whose rename box already took the focus
    renaming: Option<usize>,
    /// the drop-down list that is open
    open_list: Option<&'static str>,
    /// the slider or scrollbar being dragged
    dragging: Option<&'static str>,
    /// a file dialog of the system is open
    picking: bool,
    /// Tests only: how many times a file dialog was asked for
    #[cfg(test)]
    open_requests: usize,
}

impl App {
    pub fn new(open: Option<PathBuf>, window: &mut Window, cx: &mut Cx) -> Self {
        let settings = settings::load();
        i18n::set(i18n::resolve(&settings.language));
        let mut app = Self::with_settings(settings, window, cx);
        set_menu(cx);
        if app.cfg_complete() {
            app.restart_preview(cx);
        } else if open.is_none() {
            app.open_settings(cx);
        }
        if let Some(p) = open {
            app.open_editor(p, cx);
        }
        app
    }

    fn with_settings(settings: Settings, window: &mut Window, cx: &mut Cx) -> Self {
        let (audio, audio_err) = match AudioOut::new() {
            _ if cfg!(test) => (None, None), // tests make no noise
            Ok(a) => (Some(a), None),
            Err(e) => (None, Some(e)),
        };
        // One pending wake-up is enough, however many threads ask for it.
        let (wake, woken) = async_channel::bounded::<()>(1);
        let repaint: Repaint = Arc::new(move || {
            let _ = wake.try_send(());
        });
        cx.spawn(async move |this, cx| {
            while woken.recv().await.is_ok() {
                if this.update(cx, |app, cx| app.tick(true, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(wait) = this.read_with(cx, |app, _| app.tick_interval()) {
                cx.background_executor().timer(wait).await;
                if this.update(cx, |app, cx| app.tick(false, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| view.update(cx, |app, cx| app.should_close(cx)).unwrap_or(true));
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        App {
            capture: CaptureView::new(repaint.clone(), audio.as_ref()),
            settings,
            audio,
            preview: Picture::default(),
            editor: None,
            edits: HashMap::new(),
            tab: Tab::Capture,
            dialog: None,
            status: audio_err.map(|e| format!("Audio: {e}")).unwrap_or_default(),
            repaint,
            last_tick: Instant::now(),
            focus,
            fields: HashMap::new(),
            renaming: None,
            open_list: None,
            dragging: None,
            picking: false,
            #[cfg(test)]
            open_requests: 0,
        }
    }

    fn cfg_complete(&self) -> bool {
        !self.settings.video.is_empty() && !self.settings.audio.is_empty()
    }

    // ---------------------------------------------------------------- regularly
    /// The progress bar of an export glides, everything else is happy with ten times per second.
    fn tick_interval(&self) -> Duration {
        let exporting = self.editor.as_ref().is_some_and(|e| e.is_busy());
        Duration::from_millis(if exporting { 16 } else { 100 })
    }

    /// Move everything along. It does not depend on drawing: a recording has to stop at the end of the
    /// tape also with the window hidden. `woken` means that a thread has something new to show.
    fn tick(&mut self, woken: bool, cx: &mut Cx) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        let before = self.capture.state();
        // capture keeps running (preview, recording) whichever tab is showing
        if let Some(frame) = self.capture.tick(&self.settings, self.audio.as_ref()) {
            self.preview.set(&frame, cx);
        }
        let mut changed = woken || before != RecState::Idle || self.capture.state() != before;
        if let Some(e) = self.editor.as_mut() {
            e.set_settings(&self.settings);
            changed |= e.tick(dt, cx);
        }
        if let Some(d) = self.dialog.as_mut() {
            while let Ok(e) = d.test_errors.1.try_recv() {
                d.test = Some(e);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- what the user can do
    pub fn open_editor(&mut self, path: PathBuf, cx: &mut Cx) {
        if self.editor.as_ref().is_some_and(|e| e.is_busy()) {
            self.status = tr("Wait for the export to finish or cancel it").to_string();
            return;
        }
        let path = std::path::absolute(&path).unwrap_or(path);
        match EditorView::open(path.clone(), self.repaint.clone(), self.audio.as_ref()) {
            Ok(mut e) => {
                e.set_settings(&self.settings);
                if let Some(mut old) = self.editor.take() {
                    old.close(cx);
                    if old.edit.can_undo() {
                        self.edits.insert(old.path, old.edit);
                    }
                }
                // cuts made in a file that has been recorded over mean nothing in the new one
                let new_recording = self.capture.session.unseen.take().is_some_and(|p| p == path);
                let edit = self.edits.remove(&path).filter(|old| !new_recording && old.duration == e.edit.duration);
                if let Some(edit) = edit {
                    e.edit = edit;
                }
                self.editor = Some(e);
                self.tab = Tab::Editor;
                self.status.clear();
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }

    /// The Editor tab: the video just recorded, else the one that was open, else ask for one.
    fn show_editor(&mut self, cx: &mut Cx) {
        let exporting = self.editor.as_ref().is_some_and(|e| e.is_busy());
        let recorded = self.capture.session.unseen.clone().filter(|p| !exporting && p.exists());
        if let Some(path) = recorded {
            self.open_editor(path, cx);
        } else if self.editor.is_some() {
            self.tab = Tab::Editor;
            cx.notify();
        } else {
            self.choose_video(cx);
        }
    }

    pub fn open_settings(&mut self, cx: &mut Cx) {
        if self.capture.state() == RecState::Idle {
            self.dialog = Some(SettingsDialog::new(&self.settings));
            cx.notify();
        }
    }

    fn apply_settings(&mut self, s: Settings, cx: &mut Cx) {
        let lang_changed = s.language != self.settings.language;
        self.settings = s;
        let _ = settings::save(&self.settings);
        if lang_changed {
            i18n::set(i18n::resolve(&self.settings.language));
            set_menu(cx);
        }
        self.restart_preview(cx);
    }

    fn restart_preview(&mut self, cx: &mut Cx) {
        self.preview.clear(cx);
        self.capture.restart_preview(&self.settings);
    }

    /// Start recording, or go on after a pause.
    pub fn record(&mut self, cx: &mut Cx) {
        if !self.capture.start_or_resume(&self.settings) {
            self.open_settings(cx);
        }
    }

    // ---------------------------------------------------------------- files
    fn choose_video(&mut self, cx: &mut Cx) {
        #[cfg(test)]
        {
            self.open_requests += 1;
        }
        self.pick_existing(false, |app, path, cx| app.open_editor(path, cx), cx);
    }

    pub fn choose_destination(&mut self, cx: &mut Cx) {
        let dir = self.capture.destination_dir();
        self.pick_new(dir, "recwind.mp4", |app, path, _| app.capture.set_destination(path), cx);
    }

    /// Ask for a file (or a folder) that exists, with the dialog of the system.
    pub fn pick_existing(&mut self, folder: bool, then: impl FnOnce(&mut App, PathBuf, &mut Cx) + 'static, cx: &mut Cx) {
        if self.picking {
            return;
        }
        let answer =
            cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None });
        self.wait_for_path(async move { answer.await.ok()?.ok()??.pop() }, then, cx);
    }

    /// Ask for the name of a new file, with the dialog of the system.
    pub fn pick_new(&mut self, dir: PathBuf, name: &str, then: impl FnOnce(&mut App, PathBuf, &mut Cx) + 'static, cx: &mut Cx) {
        if self.picking {
            return;
        }
        let answer = cx.prompt_for_new_path(&dir, Some(name));
        self.wait_for_path(async move { answer.await.ok()?.ok()? }, then, cx);
    }

    fn wait_for_path(
        &mut self,
        answer: impl std::future::Future<Output = Option<PathBuf>> + 'static,
        then: impl FnOnce(&mut App, PathBuf, &mut Cx) + 'static,
        cx: &mut Cx,
    ) {
        self.picking = true;
        cx.spawn(async move |this, cx| {
            let path = answer.await;
            let _ = this.update(cx, |app, cx| {
                app.picking = false;
                if let Some(p) = path {
                    then(app, p, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------------------------------------------------------------- closing
    /// Closing the window while recording or exporting must ask first. True if it can close now.
    fn should_close(&mut self, cx: &mut Cx) -> bool {
        cx.notify();
        if self.editor.as_ref().is_some_and(|e| e.is_busy()) {
            self.status = tr("Wait for the export to finish or cancel it").to_string();
            return false;
        }
        if !self.capture.can_close() {
            return false;
        }
        self.shutdown(cx);
        true
    }

    fn shutdown(&mut self, cx: &mut Cx) {
        self.capture.shutdown();
        if let Some(e) = self.editor.as_mut() {
            e.close(cx);
        }
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Cx) {
        if self.should_close(cx) {
            window.remove_window();
        }
    }

    // ---------------------------------------------------------------- questions
    /// The dialog that is waiting for an answer (the one on top).
    fn modal(&self) -> Option<Modal> {
        let c = &self.capture;
        if c.quit_requested {
            Some(Modal::Quit)
        } else if self.dialog.is_some() {
            Some(Modal::Settings)
        } else if c.session.error.is_some() {
            Some(Modal::RecordingError)
        } else if c.ask_overwrite.is_some() {
            Some(Modal::Overwrite)
        } else if self.tab == Tab::Editor {
            self.editor.as_ref().and_then(|e| e.question()).map(Modal::Editor)
        } else {
            None
        }
    }

    /// Something covers the screen, with or without a question.
    fn covered(&self) -> bool {
        let editing = self.tab == Tab::Editor;
        self.modal().is_some()
            || (!editing && self.capture.state() == RecState::Finalizing)
            || (editing && self.editor.as_ref().is_some_and(|e| e.is_busy()))
    }

    /// The button on the right of the dialog on top (`yes`), or the other one.
    pub fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Cx) {
        match self.modal() {
            Some(Modal::Settings) => {
                if yes && !self.dialog.as_ref().is_some_and(|d| d.can_save()) {
                    return;
                }
                if let (Some(d), true) = (self.dialog.take(), yes) {
                    self.apply_settings(d.value, cx);
                }
            }
            Some(Modal::Quit) => {
                self.capture.quit_requested = false;
                if yes {
                    self.capture.session.stop_now();
                    self.shutdown(cx);
                    window.remove_window();
                }
            }
            Some(Modal::RecordingError) => self.capture.session.error = None,
            Some(Modal::Overwrite) => self.capture.answer_overwrite(yes, &self.settings),
            Some(Modal::Editor(_)) => {
                if let Some(e) = self.editor.as_mut() {
                    e.answer(yes);
                }
            }
            None => return,
        }
        self.open_list = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------- keyboard
    fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.fields.values().any(|(f, _)| f.read(cx).is_focused(window))
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        let k = &e.keystroke;
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let renaming = self.editor.as_ref().is_some_and(|e| e.tl.renaming.is_some());
        let typing = self.typing(window, cx);
        let done = match k.key.as_str() {
            "enter" | "escape" if renaming => {
                self.end_rename(k.key == "enter", cx);
                window.focus(&self.focus, cx);
                true
            }
            "escape" if self.open_list.is_some() => {
                self.open_list = None;
                true
            }
            "escape" if self.modal().is_some() => {
                self.answer(false, window, cx);
                true
            }
            // Enter confirms too, unless a text box is being edited: then it only leaves the box
            "enter" if typing => {
                window.focus(&self.focus, cx);
                true
            }
            "enter" if self.modal().is_some() => {
                self.answer(true, window, cx);
                true
            }
            _ if typing || self.covered() => false,
            "o" if ctrl => {
                self.choose_video(cx);
                true
            }
            "," if ctrl => {
                self.open_settings(cx);
                true
            }
            _ if self.tab == Tab::Editor => self.editor.as_mut().is_some_and(|e| e.key(k)),
            key if !k.modifiers.modified() => self.capture_key(key, cx),
            _ => false,
        };
        if done {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn capture_key(&mut self, key: &str, cx: &mut Cx) -> bool {
        match key {
            "r" if self.capture.state() != RecState::Recording => self.record(cx),
            "p" => self.capture.session.pause(),
            "s" => self.capture.session.stop(),
            _ => return false,
        }
        true
    }

    // ---------------------------------------------------------------- text boxes, lists and sliders
    /// The text box `id`, showing `value`. What is typed in it arrives at `field_event`.
    pub fn field(
        &mut self,
        id: FieldId,
        value: &str,
        placeholder: &'static str,
        mono: bool,
        window: &mut Window,
        cx: &mut Cx,
    ) -> Entity<TextInput> {
        let (field, _) = self.fields.entry(id).or_insert_with(|| {
            let field = cx.new(|cx| TextInput::new(placeholder, mono, window, cx));
            let events = cx.subscribe(&field, move |app: &mut App, _, e: &InputEvent, cx| app.field_event(id, e, cx));
            (field, events)
        });
        let field = field.clone();
        field.update(cx, |f, cx| {
            // while it is being edited the box is right, for instance while a number is half typed
            if !f.is_focused(window) && f.text() != value.replace(['\n', '\r'], " ") {
                f.set_text(value, window, cx);
            }
        });
        field
    }

    fn field_event(&mut self, id: FieldId, e: &InputEvent, cx: &mut Cx) {
        match e {
            InputEvent::Changed(text) => self.field_changed(id, text.clone()),
            // clicking elsewhere confirms the name
            InputEvent::Blurred if id == FieldId::ClipOnTimeline => self.end_rename(true, cx),
            InputEvent::Blurred => {}
        }
        cx.notify();
    }

    fn field_changed(&mut self, id: FieldId, text: String) {
        if id == FieldId::MaxMinutes {
            self.capture.set_max_minutes(&text);
        } else if let Some(d) = self.dialog.as_mut() {
            match id {
                FieldId::CustomArgs => d.value.custom_args = text,
                FieldId::HookCommand => d.value.hook_command = text,
                FieldId::HookUrl => d.value.hook_url = text,
                FieldId::TapeEndSeconds => {
                    if let Ok(n) = text.trim().parse::<u32>() {
                        d.value.tape_end_seconds = n.clamp(*TAPE_END_SECONDS.start(), *TAPE_END_SECONDS.end());
                    }
                }
                _ => {}
            }
        } else if let Some(e) = self.editor.as_mut() {
            e.field_changed(id, text);
        }
    }

    fn end_rename(&mut self, keep: bool, cx: &mut Cx) {
        self.renaming = None;
        if let Some(e) = self.editor.as_mut() {
            e.end_rename(keep);
        }
        cx.notify();
    }

    /// Give the focus to the rename box when it has just appeared, with its text selected.
    fn focus_rename_box(&mut self, window: &mut Window, cx: &mut Cx) {
        let index = self.editor.as_ref().and_then(|e| e.tl.renaming.as_ref()).map(|r| r.index);
        if index == self.renaming {
            return;
        }
        self.renaming = index;
        let field = self.fields.get(&FieldId::ClipOnTimeline).map(|(f, _)| f.clone());
        if let (Some(field), true) = (field, index.is_some()) {
            cx.defer_in(window, move |_, window, cx| {
                window.focus(&field.focus_handle(cx), cx);
                field.update(cx, |f, cx| f.select_everything(cx));
            });
        }
    }

    /// A drop-down list. `choose` gets the index of the option clicked.
    pub fn select(
        &self,
        id: &'static str,
        shown: SharedString,
        options: Vec<SharedString>,
        t: &Theme,
        cx: &mut Cx,
        choose: impl Fn(&mut App, usize) + 'static,
    ) -> Div {
        let view = cx.entity();
        let open = self.open_list == Some(id);
        ui::select(id, shown, options, open, t, move |chosen, _, cx| {
            view.update(cx, |app, cx| {
                app.open_list = if app.open_list == Some(id) { None } else { Some(id) };
                if let Some(i) = chosen {
                    choose(app, i);
                }
                cx.notify();
            })
        })
    }

    /// An invisible area over its parent that follows the mouse sideways while the button is down.
    /// `moved` gets where it is, from 0 (left) to 1 (right).
    pub fn drag_area(&self, id: &'static str, cx: &mut Cx, moved: fn(&mut App, f32)) -> impl IntoElement {
        let view = cx.entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let fraction = move |x: gpui::Pixels| ((x - bounds.left()) / bounds.size.width).clamp(0.0, 1.0);
                let v = view.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                        v.update(cx, |app, cx| {
                            app.dragging = Some(id);
                            moved(app, fraction(e.position.x));
                            cx.notify();
                        });
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && e.dragging() && v.read(cx).dragging == Some(id) {
                        v.update(cx, |app, cx| {
                            moved(app, fraction(e.position.x));
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && view.read(cx).dragging == Some(id) {
                        view.update(cx, |app, _| app.dragging = None);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    // ---------------------------------------------------------------- drawing
    /// The top bar: the two tabs on the left, the settings cog on the right.
    fn top_bar(&self, t: &Theme, cx: &mut Cx) -> impl IntoElement {
        let has_editor = self.editor.is_some();
        let can_edit = has_editor || self.capture.session.unseen.is_some();
        let idle = self.capture.state() == RecState::Idle;
        // a dot on the Capture tab tells you a recording is running even when you are in the editor
        let badge = capture_view::rec_indicator(self.capture.state());
        let to_capture = on_click(cx, |app, cx| {
            app.tab = Tab::Capture;
            cx.notify();
        });
        // With nothing open, the Editor tab is greyed out but still works: it asks for a video.
        let tip = if can_edit { "" } else { tr("Open a video to edit it (Ctrl+O)") };
        let to_editor = on_click(cx, |app, cx| app.show_editor(cx));
        let open = has_editor.then(|| {
            let tip = tr("Open a video to edit it (Ctrl+O)");
            ui::icon_button("open", 20., None, true, tip, t, on_click(cx, |app, cx| app.choose_video(cx)))
        });
        let cog_tip = format!("{} (Ctrl+,)", tr("Capture settings"));
        let cog = ui::icon_button("cog", 20., None, idle, cog_tip, t, on_click(cx, |app, cx| app.open_settings(cx)));
        ui::row()
            .flex_none()
            .px(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(t.border)
            .child(ui::tab("camera", tr("Capture"), self.tab == Tab::Capture, false, badge, "", t, to_capture))
            .child(ui::tab("film", tr("Editor"), self.tab == Tab::Editor, !can_edit, None, tip, t, to_editor))
            .child(div().flex_1())
            .children(open)
            .child(cog)
    }

    fn status_bar(&self, t: &Theme) -> impl IntoElement {
        let text = match (self.tab, &self.editor) {
            _ if !self.status.is_empty() => self.status.clone(),
            (Tab::Editor, Some(e)) => e.status.clone(),
            _ => self.capture.status().to_string(),
        };
        div()
            .flex_none()
            .px(px(10.))
            .py(px(4.))
            .border_t_1()
            .border_color(t.border)
            .text_size(px(13.))
            .text_color(t.weak)
            .min_h(px(27.))
            .truncate()
            .child(text)
    }

    /// The dialog on top of everything, if there is one.
    fn dialogs(&mut self, t: &Theme, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
        let ask = |title: &'static str, text: String, yes: &'static str, cx: &mut Cx| {
            let no = on_answer(cx, false);
            let ok = on_answer(cx, true);
            let buttons = [
                ui::secondary_button(tr("Cancel"), t, no).into_any_element(),
                ui::primary_button(yes, true, ok).into_any_element(),
            ];
            ui::dialog(title, 460., t, [div().child(text).into_any_element(), ui::button_row(buttons)])
        };
        match self.modal() {
            Some(Modal::Settings) => self.settings_dialog(t, window, cx),
            Some(Modal::Quit) => {
                Some(ask(tr("Quit"), tr("A recording is in progress. Stop and quit?").into(), tr("Stop and quit"), cx))
            }
            Some(Modal::RecordingError) => {
                let text = self.capture.session.error.clone().unwrap_or_default();
                let ok = on_answer(cx, true);
                let ok = ui::primary_button(tr("OK"), true, ok).into_any_element();
                Some(ui::dialog(tr("Recording error"), 460., t, [div().child(text).into_any_element(), ui::button_row([ok])]))
            }
            Some(Modal::Overwrite) => {
                let path = self.capture.ask_overwrite.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                Some(ask(tr("Overwrite"), trf("{path} already exists. Overwrite?", &[("path", path)]), tr("Overwrite"), cx))
            }
            _ if self.tab == Tab::Editor => editor_view::render_dialogs(self, t, window, cx),
            _ if self.capture.state() == RecState::Finalizing => Some(capture_view::joining_dialog(t)),
            _ => None,
        }
    }

    fn settings_dialog(&mut self, t: &Theme, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        let v = d.value.clone();
        let (video, audio) = (d.video.clone(), d.audio.clone());
        let (custom_problem, command_problem, url_problem) = (d.custom_problem(), d.command_problem(), d.url_problem());
        let (can_save, test) = (d.can_save(), d.test.clone());
        let scroll = d.scroll.clone();
        /// A click that changes the settings being edited.
        fn set(
            cx: &Cx,
            f: impl Fn(&mut SettingsDialog) + 'static,
        ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
            on_click(cx, move |app, _| {
                if let Some(d) = app.dialog.as_mut() {
                    f(d);
                }
            })
        }
        let mut c = div().flex().flex_col().flex_none().gap(px(8.)).pr(px(10.));
        c = c.child(ui::note(tr("Choose your capture card. You only need to do this once."), t));

        c = c.child(ui::section(tr("Video input")));
        let refresh = set(cx, |d| {
            d.video = devices::video_devices();
            d.audio = devices::audio_devices();
        });
        c = c.child(
            ui::row()
                .child(self.device_list("video", &video, &v.video, |s| &mut s.video, t, cx).flex_1().min_w_0())
                .child(ui::icon_button("refresh", 18., None, true, tr("Refresh the device list"), t, refresh)),
        );
        if video.is_empty() {
            let text = tr("No capture device found. Connect the card and press the refresh button.");
            c = c.child(ui::note(text, t).debug_selector(|| "no-device".into()));
        }
        c = c.child(ui::section(tr("Audio input")));
        c = c.child(self.device_list("audio", &audio, &v.audio, |s| &mut s.audio, t, cx));

        c = c.child(ui::section(tr("Video standard")));
        c = c.child(ui::row().children(
            ["PAL", "NTSC"].map(|s| ui::choice(s, v.standard == s, 84., t, set(cx, move |d| d.value.standard = s.to_string()))),
        ));
        c = c.child(ui::note(tr("PAL: Europe and most of the world. NTSC: North America and Japan."), t));

        let chosen = Quality::from_key(&v.quality);
        c = c.child(ui::section(tr("Quality")));
        c = c.child(ui::row().children(Quality::ALL.map(|q| {
            ui::choice(ui::quality_label(q), chosen == q, 96., t, set(cx, move |d| d.value.quality = q.key().to_string()))
        })));
        c = c.child(ui::note(ui::quality_hint(chosen), t));
        if chosen == Quality::Custom {
            let hint = "-c:v libx264 -crf 18 -preset veryfast -c:a aac -b:a 160k";
            c = c.child(self.field(FieldId::CustomArgs, &v.custom_args, hint, true, window, cx));
            c = c.child(match custom_problem {
                Some(text) => ui::problem(text),
                None => ui::note(tr("ffmpeg options for the encoding. Deinterlacing is always applied, so do not use -vf. The file is always a fragmented MP4."), t),
            });
            let high = set(cx, |d| d.value.custom_args = quality::high_as_text());
            c = c.child(div().flex().child(ui::secondary_button(tr("Start from High"), t, high)));
        }

        let action = TapeEndAction::from_key(&v.tape_end);
        c = c.child(ui::section(tr("End of the tape")));
        c = c.child(ui::row().children(TapeEndAction::ALL.map(|a| {
            ui::choice(tape_end_label(a), action == a, 96., t, set(cx, move |d| d.value.tape_end = a.key().to_string()))
        })));
        if action != TapeEndAction::Off {
            let seconds = self.field(FieldId::TapeEndSeconds, &v.tape_end_seconds.to_string(), "", false, window, cx);
            let row = ui::row().debug_selector(|| "tape-end-seconds".into());
            c = c.child(row.child(tr("No picture for")).child(div().w(px(60.)).child(seconds)).child("s"));
        }
        c = c.child(ui::note(tape_end_hint(action), t));

        c = c.child(ui::section(tr("Notifications")));
        let desktop = tr("Desktop notifications");
        let toggle = set(cx, |d| d.value.notify_desktop = !d.value.notify_desktop);
        c = c.child(div().flex().child(ui::checkbox(desktop, Some(desktop), v.notify_desktop, t, toggle)));
        c = c.child(tr("Command to run on each event"));
        c = c.child(self.field(FieldId::HookCommand, &v.hook_command, "/home/me/recwind-hook.sh", true, window, cx));
        c = c.children(command_problem.map(ui::problem));
        c = c.child(tr("URL to send each event to"));
        c = c.child(self.field(FieldId::HookUrl, &v.hook_url, "http://ntfy.lan/vhs?tpl=1&m={{.message}}", true, window, cx));
        c = c.children(url_problem.map(ui::problem));
        c = c.child(ui::note(tr("The command and the URL get every event (recording started, tape ended, saved, error) as JSON. The command also gets RECWIND_EVENT, RECWIND_FILE and RECWIND_MESSAGE in its environment."), t));
        let send = set(cx, |d| {
            d.test = Some(tr("Sent: check that it arrived.").to_string());
            events::send(&Event::Test, &capture_view::hooks(&d.value), &d.test_errors.0);
        });
        let send = ui::secondary_button(tr("Send a test"), t, send);
        c = c.child(ui::row().child(send).children(test.map(|text| ui::note(text, t).flex_1().min_w_0())));

        c = c.child(ui::section(tr("Language")));
        // language names are written in their own language, so they can always be found
        let languages = [("auto", tr("System default")), ("en", "English"), ("es", "Español")];
        let shown = languages.iter().find(|(key, _)| *key == v.language).unwrap_or(&languages[0]).1;
        let names = languages.iter().map(|(_, name)| SharedString::from(*name)).collect();
        let list = self.select("language", shown.into(), names, t, cx, move |app, i| {
            if let Some(d) = app.dialog.as_mut() {
                d.value.language = languages[i].0.to_string();
            }
        });
        c = c.child(list.w(px(220.)));

        // the content scrolls on a small window, and the buttons always stay in view
        let content = div().id("settings-content").size_full().track_scroll(&scroll).overflow_y_scroll().child(c);
        let content = div().relative().flex().flex_col().flex_1().min_h_0().child(content).child(ui::scroll_mark(&scroll, t));
        let no = on_answer(cx, false);
        let yes = on_answer(cx, true);
        let buttons = [
            ui::secondary_button(tr("Cancel"), t, no).into_any_element(),
            ui::primary_button(tr("Save"), can_save, yes).into_any_element(),
        ];
        Some(ui::dialog(tr("Capture settings"), 560., t, [content.into_any_element(), ui::button_row(buttons)]))
    }

    fn device_list(
        &self,
        id: &'static str,
        list: &[Device],
        value: &str,
        setting: fn(&mut Settings) -> &mut String,
        t: &Theme,
        cx: &mut Cx,
    ) -> Div {
        let values: Vec<String> = list.iter().map(|d| d.value.clone()).collect();
        let labels = list.iter().map(|d| d.label.clone().into()).collect();
        self.select(id, device_label(list, value).into(), labels, t, cx, move |app, i| {
            if let Some(d) = app.dialog.as_mut() {
                *setting(&mut d.value) = values[i].clone();
            }
        })
    }
}

fn device_label(list: &[Device], value: &str) -> String {
    match list.iter().find(|d| d.value == value) {
        Some(d) => d.label.clone(),
        None if value.is_empty() => tr("Choose…").to_string(),
        None => format!("{} ({value})", tr("not connected")),
    }
}

/// A click handler that does something with the application, and draws it again.
pub fn on_click(cx: &Cx, f: impl Fn(&mut App, &mut Cx) + 'static) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    let app = cx.weak_entity();
    move |_, _, cx| {
        let _ = app.update(cx, |app, cx| {
            f(app, cx);
            cx.notify();
        });
    }
}

/// A click handler that answers the dialog on top.
pub fn on_answer(cx: &Cx, yes: bool) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    let app = cx.weak_entity();
    move |_, window, cx| {
        let _ = app.update(cx, |app, cx| app.answer(yes, window, cx));
    }
}

/// The menu bar of macOS, in the language of the application.
fn set_menu(cx: &gpui::App) {
    use gpui::{Menu, MenuItem};
    cx.set_menus([Menu::new("Recwind").items([
        MenuItem::action(tr("Capture settings"), OpenSettings),
        MenuItem::separator(),
        MenuItem::action(tr("Quit"), Quit),
    ])]);
}

impl timeline::Host for App {
    fn timeline(&mut self) -> Option<(&mut TimelineState, &mut EditList)> {
        self.editor.as_mut().map(|e| (&mut e.tl, &mut e.edit))
    }

    fn seek_to(&mut self, t: f64, _: &mut Cx) {
        if let Some(e) = self.editor.as_mut() {
            e.seek(t);
        }
    }
}

impl Focusable for App {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let t = &ui::theme(window);
        let screen = match (self.tab, &self.editor) {
            (Tab::Editor, Some(_)) => editor_view::render(self, t, window, cx),
            _ => capture_view::render(self, t, window, cx),
        };
        self.focus_rename_box(window, cx);
        let dialog = self.dialogs(t, window, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.panel)
            .text_color(t.text)
            .text_size(px(14.5))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(|app, _: &OpenSettings, _, cx| {
                if !app.covered() {
                    app.open_settings(cx);
                }
            }))
            .child(self.top_bar(t, cx))
            .child(screen)
            .child(self.status_bar(t))
            .children(dialog)
    }
}

#[cfg(feature = "screenshot")]
impl App {
    /// Dev only: show a picture as if it came from the capture card.
    pub fn dev_picture(&mut self, picture: &image::RgbImage, cx: &mut Cx) {
        let (width, height) = picture.dimensions();
        self.preview
            .set(&crate::capture::Frame { width: width as usize, height: height as usize, rgb: picture.as_raw().clone() }, cx);
        cx.notify();
    }

    /// Dev only: put the application in the state called `name` (see `devtools`).
    pub fn dev_show(&mut self, name: &str, cx: &mut Cx) {
        if name != "settings" {
            self.dialog = None;
        }
        match name {
            "settings" => self.open_settings(cx),
            "close" => {}
            "recording" => self.capture.demo_recording(),
            "paused" => self.capture.demo_paused(),
            other => {
                if let Some(e) = self.editor.as_mut() {
                    match other {
                        "demo" => e.demo_setup(),
                        "progress" => e.demo_progress(),
                        "export" => e.open_export(),
                        "export-clips" => e.demo_export_clips(),
                        "play" => e.toggle_play(),
                        "rename" => e.start_rename(),
                        _ => {}
                    }
                }
            }
        }
        cx.notify();
    }
}

/// The whole application in a window that is not real, driven with synthetic mouse and keyboard events.
#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::text_input;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    pub struct Rig<'a> {
        pub app: Entity<App>,
        pub cx: &'a mut VisualTestContext,
    }

    impl<'a> Rig<'a> {
        /// Starts with default settings: a test never reads nor writes the real settings file.
        pub fn new(cx: &'a mut TestAppContext) -> Self {
            cx.executor().allow_parking(); // ffmpeg runs in real threads
            cx.update(text_input::bind_keys);
            let (app, cx) = cx.add_window_view(|window, cx| App::with_settings(Settings::default(), window, cx));
            cx.simulate_resize(gpui::size(px(1000.), px(1400.)));
            cx.update(|window, _| window.activate_window()); // text boxes only notice losing the focus in an active window
            cx.run_until_parked();
            Rig { app, cx }
        }

        /// Do something with the application and draw it again.
        pub fn with<R>(&mut self, f: impl FnOnce(&mut App, &mut Cx) -> R) -> R {
            let r = self.app.update(self.cx, |app, cx| {
                let r = f(app, cx);
                cx.notify();
                r
            });
            self.cx.run_until_parked();
            r
        }

        pub fn editor<R>(&mut self, f: impl FnOnce(&mut EditorView) -> R) -> R {
            self.with(|app, _| f(app.editor.as_mut().expect("an editor")))
        }

        pub fn shows(&mut self, what: &str) -> bool {
            self.bounds(what).is_some()
        }

        pub fn bounds(&mut self, what: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
            self.cx.debug_bounds(Box::leak(what.to_string().into_boxed_str()))
        }

        pub fn click(&mut self, button: &str) {
            let b = self.bounds(&format!("button:{button}")).unwrap_or_else(|| panic!("there is no button {button:?}"));
            self.cx.simulate_click(b.center(), Modifiers::default());
        }

        pub fn keys(&mut self, keys: &str) {
            self.cx.simulate_keystrokes(keys);
        }

        /// Let time pass (20 ms each time) until `done`.
        pub fn wait(&mut self, what: &str, done: impl Fn(&App) -> bool) {
            let end = Instant::now() + Duration::from_secs(120);
            while !self.with(|app, cx| {
                app.tick(false, cx);
                done(app)
            }) {
                assert!(Instant::now() < end, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::Rig;
    use super::*;
    use crate::testutil::{need_ffmpeg, synth, temp_dir};
    use crate::text_input::secondary;
    use gpui::TestAppContext;

    fn open_dialog(r: &mut Rig, value: Settings) {
        r.with(|app, _| app.dialog = Some(SettingsDialog::with(vec![], vec![], value)));
    }

    fn value(r: &mut Rig) -> Settings {
        r.with(|app, _| app.dialog.as_ref().expect("the dialog is open").value.clone())
    }

    /// Whether Save works. It is only pressed in the tests when it should not.
    fn can_save(r: &mut Rig) -> bool {
        r.with(|app, _| app.dialog.as_ref().unwrap().can_save())
    }

    #[gpui::test]
    fn the_editor_tab_asks_for_a_video_when_there_is_none(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        assert_eq!(r.with(|app, _| app.tab), Tab::Capture);
        // greyed out in looks, but it works: clicking it asks for a video instead of doing nothing
        r.click("Editor");
        assert_eq!(r.with(|app, _| app.open_requests), 1, "it should ask for a video to open");
        assert_eq!(r.with(|app, _| app.tab), Tab::Capture, "and stay on Capture until there is something to edit");
        r.click("Capture");
        assert_eq!(r.with(|app, _| app.open_requests), 1);
    }

    #[gpui::test]
    fn the_editor_tab_opens_the_video_just_recorded(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("app-recorded");
        let (first, second) = (d.join("first.mp4"), d.join("second.mp4"));
        synth(&first, 4);
        synth(&second, 6);
        let recorded = |r: &mut Rig, p: &PathBuf| {
            r.click("Capture");
            r.with(|app, _| app.capture.session.unseen = Some(p.clone()));
            r.click("Editor");
        };
        let clips = |r: &mut Rig| r.editor(|e| e.edit.clips.len());
        let mut r = Rig::new(cx);
        recorded(&mut r, &first);
        assert_eq!(r.with(|app, _| (app.tab, app.open_requests)), (Tab::Editor, 0), "straight to the editor");
        assert_eq!(r.editor(|e| e.path.clone()), first);
        r.editor(|e| e.edit.split(2.0));
        // going back and forth does not open it again
        r.click("Capture");
        r.click("Editor");
        assert_eq!(clips(&mut r), 2);
        // another recording takes its place, and the cuts of the first one are not lost
        recorded(&mut r, &second);
        assert_eq!((r.editor(|e| e.path.clone()), clips(&mut r)), (second, 1));
        r.with(|app, cx| app.open_editor(first.clone(), cx));
        assert_eq!(clips(&mut r), 2);
        // unless the file has been recorded over
        recorded(&mut r, &first);
        assert_eq!(clips(&mut r), 1);
        // a recording that is gone is not opened
        std::fs::remove_file(&first).unwrap();
        recorded(&mut r, &first);
        assert_eq!(r.with(|app, _| (app.tab, app.status.clone())), (Tab::Editor, String::new()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn the_counter_goes_back_to_0_while_recording(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        r.with(|app, _| app.capture.session.fake_recording(Duration::from_secs(83)));
        assert!(!r.shows("total"));
        r.click("Set the counter to 0");
        assert!(r.with(|app, _| app.capture.session.counter()) < Duration::from_secs(5));
        assert!(r.with(|app, _| app.capture.session.elapsed()) >= Duration::from_secs(83));
        assert!(r.shows("total"), "the time of the whole recording stays on screen");
    }

    #[gpui::test]
    fn the_empty_screen_offers_to_choose_a_capture_card(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        r.click("Choose capture card…");
        assert!(r.with(|app, _| app.dialog.is_some()), "the button should open the settings");
        r.keys("escape");
        // with a card chosen, it only waits
        r.with(|app, _| (app.settings.video, app.settings.audio) = ("x".into(), "y".into()));
        assert!(!r.shows("button:Choose capture card…"));
    }

    #[gpui::test]
    fn the_cog_opens_the_settings_but_not_while_recording(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        r.with(|app, _| app.capture.session.state = RecState::Recording);
        r.click("Capture settings (Ctrl+,)");
        assert!(r.with(|app, _| app.dialog.is_none()), "the cog is off while a recording is running");
        r.with(|app, _| app.capture.session.state = RecState::Idle);
        r.click("Capture settings (Ctrl+,)");
        assert!(r.shows("dialog:Capture settings"));
    }

    #[gpui::test]
    fn the_size_sits_with_the_file_below_the_clock(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        assert!(!r.shows("size"), "no size before there is a recording");
        r.with(|app, _| app.capture.session.size_bytes = 257_212_416);
        let (size, clock) = (r.bounds("size").unwrap(), r.bounds("clock").unwrap());
        assert!(size.top() > clock.bottom(), "size {size:?} should be below the clock {clock:?}");
    }

    #[gpui::test]
    fn closing_while_recording_asks_first(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        r.with(|app, _| app.capture.session.state = RecState::Recording);
        assert!(!r.with(|app, cx| app.should_close(cx)));
        assert!(r.shows("dialog:Quit"));
        r.click("Cancel");
        assert!(!r.shows("dialog:Quit"));
        r.with(|app, _| app.capture.session.state = RecState::Idle);
        assert!(r.with(|app, cx| app.should_close(cx)));
    }

    #[gpui::test]
    fn settings_close_with_cancel_or_escape_without_saving(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        open_dialog(&mut r, Settings { standard: "NTSC".into(), ..Settings::default() });
        assert!(r.shows("dialog:Capture settings"));
        assert!(r.shows("no-device"), "it should explain that no device was found");
        r.click("Cancel");
        assert!(r.with(|app, _| app.dialog.is_none()));
        assert_eq!(r.with(|app, _| app.settings.standard.clone()), "PAL", "Cancel must not change the settings");
        open_dialog(&mut r, Settings::default());
        r.keys("escape");
        assert!(r.with(|app, _| app.dialog.is_none()), "Esc closes the dialog");
    }

    #[test]
    fn a_missing_device_is_shown_as_not_connected_not_as_a_raw_path() {
        assert_eq!(device_label(&[], "/dev/video9"), "not connected (/dev/video9)");
        assert_eq!(device_label(&[], ""), "Choose…");
        let card = Device { label: "Elgato".into(), value: "0".into() };
        assert_eq!(device_label(&[card], "0"), "Elgato");
    }

    #[gpui::test]
    fn a_device_is_chosen_from_its_list(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        let card = Device { label: "Elgato".into(), value: "0".into() };
        r.with(|app, _| app.dialog = Some(SettingsDialog::with(vec![card], vec![], Settings::default())));
        let list = r.bounds("select:video").unwrap();
        r.cx.simulate_click(list.center(), Default::default());
        r.click("Elgato");
        assert_eq!(value(&mut r).video, "0");
        assert!(!r.shows("button:Elgato"), "the list closes");
        // Esc closes the list first, and only then the dialog
        r.cx.simulate_click(list.center(), Default::default());
        r.keys("escape");
        assert!(!r.shows("button:Elgato") && r.shows("dialog:Capture settings"));
        // and so does clicking it again
        r.cx.simulate_click(list.center(), Default::default());
        assert!(r.shows("button:Elgato"));
        r.cx.simulate_click(list.center(), Default::default());
        assert!(!r.shows("button:Elgato"));
    }

    #[gpui::test]
    fn choosing_a_quality_profile_changes_the_setting(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        open_dialog(&mut r, Settings::default());
        for q in ["Medium", "Low", "Custom", "High"] {
            r.click(q);
            assert_eq!(value(&mut r).quality, q.to_lowercase());
            // the ffmpeg box only exists for Custom
            assert_eq!(r.shows("button:Start from High"), q == "Custom");
        }
    }

    #[gpui::test]
    fn custom_options_are_validated_before_they_can_be_saved(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        open_dialog(&mut r, Settings { quality: "custom".into(), ..Settings::default() });
        assert!(r.shows("problem:Write the ffmpeg options to use."), "empty options need a message");
        r.click("Save");
        assert!(r.shows("dialog:Capture settings"), "Save must be off while the options are empty");
        r.keys("enter");
        assert!(r.shows("dialog:Capture settings"), "and Enter must not get around it");
        // unreadable options (unclosed quote)
        r.with(|app, _| app.dialog.as_mut().unwrap().value.custom_args = "-c:v libx264 -metadata t=\"x".into());
        assert!(r.shows("problem:These options cannot be read: check the quotes."));
        assert!(!can_save(&mut r));
        // "Start from High" fills in a working starting point and re-enables Save
        r.click("Start from High");
        assert_eq!(value(&mut r).custom_args, quality::high_as_text());
        assert!(can_save(&mut r));
    }

    #[gpui::test]
    fn built_in_profiles_never_block_saving(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        // garbage in the custom box does not matter when a built-in profile is chosen
        open_dialog(&mut r, Settings { quality: "low".into(), custom_args: "garbage \"".into(), ..Settings::default() });
        assert!(can_save(&mut r));
    }

    #[gpui::test]
    fn the_end_of_the_tape_and_the_hooks_are_set_in_the_dialog(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        open_dialog(&mut r, Settings::default());
        assert!(r.shows("button:Stop and save") && r.shows("button:Only notify") && r.shows("button:Send a test"));
        assert!(r.shows("tape-end-seconds"));
        r.click("Off");
        assert_eq!(value(&mut r).tape_end, "off");
        assert!(!r.shows("tape-end-seconds"), "no time to set when it is off");
        r.click("Desktop notifications");
        assert!(!value(&mut r).notify_desktop);
        // a command with an unclosed quote and a URL that is not one cannot be saved
        r.with(|app, _| app.dialog.as_mut().unwrap().value.hook_command = "sh -c 'oops".into());
        assert!(r.shows("problem:This command cannot be read: check the quotes.") && !can_save(&mut r));
        r.with(|app, _| app.dialog.as_mut().unwrap().value.hook_command = "/usr/bin/true".into());
        r.with(|app, _| app.dialog.as_mut().unwrap().value.hook_url = "ntfy.lan/vhs".into());
        assert!(r.shows("problem:The URL must start with http:// or https://") && !can_save(&mut r));
        r.with(|app, _| app.dialog.as_mut().unwrap().value.hook_url = "http://ntfy.lan/vhs".into());
        assert!(can_save(&mut r));
    }

    #[gpui::test]
    fn typing_edits_the_text_and_not_the_recording(cx: &mut TestAppContext) {
        let mut r = Rig::new(cx);
        open_dialog(&mut r, Settings::default());
        let field = r.with(|app, _| app.fields[&FieldId::HookUrl].0.clone());
        r.cx.update(|window, cx| window.focus(&field.focus_handle(cx), cx));
        r.cx.simulate_input("http://ñu");
        assert_eq!(value(&mut r).hook_url, "http://ñu");
        r.keys("backspace shift-left delete left delete right");
        assert_eq!(value(&mut r).hook_url, "http:/");
        r.keys(secondary!("a"));
        r.keys(secondary!("x"));
        assert_eq!(value(&mut r).hook_url, "");
        r.keys(secondary!("v"));
        assert_eq!(value(&mut r).hook_url, "http:/");
        // Enter only leaves the box; it does not save
        r.keys("enter");
        assert!(r.shows("dialog:Capture settings"));
        assert!(!r.cx.update(|window, cx| field.read(cx).is_focused(window)));
    }
}
