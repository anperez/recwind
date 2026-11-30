//! The application: menu, Capture / Editor tabs, settings dialog and window lifecycle.

use crate::audio::AudioOut;
use crate::capture_view::{self, Action, CaptureView};
use crate::devices::{self, Device};
use crate::dialogs::{self, Pick};
use crate::editor_view::EditorView;
use crate::events::{self, Event};
use crate::i18n::{self, tr};
use crate::icons::icon_button;
use crate::quality::{self, Encoding, Quality};
use crate::session::TapeEndAction;
use crate::settings::{self, Settings, TAPE_END_SECONDS};
use crate::ui;
use eframe::egui::{self, Context, Key, Modifiers, RichText, Ui};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Capture,
    Editor,
}

struct SettingsDialog {
    video: Vec<Device>,
    audio: Vec<Device>,
    value: Settings,
    /// what came of "Send a test": failures arrive on the channel
    test: Option<String>,
    test_errors: (Sender<String>, Receiver<String>),
}

impl SettingsDialog {
    fn new(current: &Settings) -> Self {
        Self::with(devices::video_devices(), devices::audio_devices(), current.clone())
    }

    fn with(video: Vec<Device>, audio: Vec<Device>, value: Settings) -> Self {
        SettingsDialog { video, audio, value, test: None, test_errors: channel() }
    }
}

/// One of a row of buttons where one is chosen (the video standard, the quality...).
fn choice(ui: &mut Ui, text: &str, on: bool, width: f32) -> bool {
    let text = RichText::new(text).size(14.5).color(if on { egui::Color32::WHITE } else { ui.visuals().text_color() });
    let b = egui::Button::new(text)
        .fill(if on { ui::ACCENT } else { ui.visuals().widgets.inactive.weak_bg_fill })
        .min_size(egui::vec2(width, 30.0));
    ui.add(b).clicked()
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
    settings: Settings,
    audio: Option<AudioOut>,
    capture: CaptureView,
    editor: Option<EditorView>,
    tab: Tab,
    dialog: Option<SettingsDialog>,
    pick: Option<Pick>,
    status: String,
    first_frame: bool,
    /// Tests only: how many times a file dialog was asked for
    #[cfg(test)]
    open_requests: usize,
    #[cfg(feature = "screenshot")]
    dev: crate::devtools::Dev,
}

impl App {
    pub fn new(ctx: &Context, open: Option<PathBuf>) -> Self {
        egui_extras::install_image_loaders(ctx);
        ui::apply_style(ctx);
        let settings = settings::load();
        i18n::set(i18n::resolve(&settings.language));
        let (audio, audio_err) = match AudioOut::new() {
            Ok(a) => (Some(a), None),
            Err(e) => (None, Some(e)),
        };
        let capture = CaptureView::new(ctx, audio.as_ref());
        let mut app = App {
            settings,
            audio,
            capture,
            editor: None,
            tab: Tab::Capture,
            dialog: None,
            pick: None,
            status: audio_err.map(|e| format!("Audio: {e}")).unwrap_or_default(),
            first_frame: true,
            #[cfg(test)]
            open_requests: 0,
            #[cfg(feature = "screenshot")]
            dev: crate::devtools::Dev::from_env(),
        };
        if let Some(p) = open {
            app.open_editor(ctx, p);
        }
        app
    }

    fn cfg_complete(&self) -> bool {
        !self.settings.video.is_empty() && !self.settings.audio.is_empty()
    }

    pub fn open_editor(&mut self, ctx: &Context, path: PathBuf) {
        match EditorView::open(path, ctx, self.audio.as_ref()) {
            Ok(e) => {
                self.editor = Some(e);
                self.tab = Tab::Editor;
                self.status.clear();
            }
            Err(e) => self.status = e,
        }
    }

    fn open_settings(&mut self) {
        if self.capture.state() == capture_view::RecState::Idle {
            self.dialog = Some(SettingsDialog::new(&self.settings));
        }
    }

    fn apply_settings(&mut self, s: Settings) {
        let lang_changed = s.language != self.settings.language;
        self.settings = s;
        let _ = settings::save(&self.settings);
        if lang_changed {
            i18n::set(i18n::resolve(&self.settings.language));
        }
        self.capture.restart_preview(&self.settings);
    }

    fn settings_ui(&mut self, ctx: &Context) {
        let Some(d) = self.dialog.as_mut() else { return };
        // the content scrolls on a small window, and the buttons always stay in view
        let max_height = (ctx.content_rect().height() - 200.0).max(220.0);
        let answer = ui::dialog(ctx, "settings", tr("Capture settings"), 480.0, |ui| {
            let mut options_ok = true;
            egui::ScrollArea::vertical().max_height(max_height).auto_shrink([false, true]).show(ui, |ui| {
            ui::note(ui, tr("Choose your capture card. You only need to do this once."));
            ui.add_space(4.0);

            ui::section(ui, tr("Video input"));
            ui.horizontal(|ui| {
                let width = ui.available_width() - 44.0;
                device_combo(ui, "video", &d.video, &mut d.value.video, width);
                if icon_button(ui, "refresh", 18.0, None, true, tr("Refresh the device list")).clicked() {
                    d.video = devices::video_devices();
                    d.audio = devices::audio_devices();
                }
            });
            if d.video.is_empty() {
                ui::note(ui, tr("No capture device found. Connect the card and press the refresh button."));
            }

            ui::section(ui, tr("Audio input"));
            let width = ui.available_width();
            device_combo(ui, "audio", &d.audio, &mut d.value.audio, width);

            ui::section(ui, tr("Video standard"));
            ui.horizontal(|ui| {
                for s in ["PAL", "NTSC"] {
                    if choice(ui, s, d.value.standard == s, 84.0) {
                        d.value.standard = s.to_string();
                    }
                }
            });
            ui::note(ui, tr("PAL: Europe and most of the world. NTSC: North America and Japan."));

            ui::section(ui, tr("Quality"));
            ui.horizontal(|ui| {
                for q in Quality::ALL {
                    if choice(ui, ui::quality_label(q), Quality::from_key(&d.value.quality) == q, 96.0) {
                        d.value.quality = q.key().to_string();
                    }
                }
            });
            let quality = Quality::from_key(&d.value.quality);
            ui::note(ui, ui::quality_hint(quality));
            if quality == Quality::Custom {
                ui.add(
                    egui::TextEdit::multiline(&mut d.value.custom_args)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("-c:v libx264 -crf 18 -preset veryfast -c:a aac -b:a 160k"),
                );
                match Encoding::from_settings(Quality::Custom, &d.value.custom_args) {
                    Ok(_) => ui::note(
                        ui,
                        tr("ffmpeg options for the encoding. Deinterlacing is always applied, so do not use -vf. The file is always a fragmented MP4."),
                    ),
                    Err(_) => {
                        options_ok = false;
                        let msg = if d.value.custom_args.trim().is_empty() {
                            tr("Write the ffmpeg options to use.")
                        } else {
                            tr("These options cannot be read: check the quotes.")
                        };
                        ui.label(RichText::new(msg).color(ui::ERROR).size(13.0));
                    }
                }
                if ui::secondary_button(ui, tr("Start from High")).clicked() {
                    d.value.custom_args = quality::high_as_text();
                }
            }

            ui::section(ui, tr("End of the tape"));
            ui.horizontal(|ui| {
                for a in TapeEndAction::ALL {
                    if choice(ui, tape_end_label(a), TapeEndAction::from_key(&d.value.tape_end) == a, 96.0) {
                        d.value.tape_end = a.key().to_string();
                    }
                }
            });
            let action = TapeEndAction::from_key(&d.value.tape_end);
            if action != TapeEndAction::Off {
                ui.horizontal(|ui| {
                    ui.label(tr("No picture for"));
                    ui.add(egui::DragValue::new(&mut d.value.tape_end_seconds).range(TAPE_END_SECONDS).suffix(" s"));
                });
            }
            ui::note(ui, tape_end_hint(action));

            ui::section(ui, tr("Notifications"));
            ui.checkbox(&mut d.value.notify_desktop, tr("Desktop notifications"));
            ui.add_space(4.0);
            ui.label(tr("Command to run on each event"));
            ui.add(
                egui::TextEdit::singleline(&mut d.value.hook_command)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .hint_text("/home/me/recwind-hook.sh"),
            );
            if crate::quality::split_args(&d.value.hook_command).is_err() {
                options_ok = false;
                ui.label(RichText::new(tr("This command cannot be read: check the quotes.")).color(ui::ERROR).size(13.0));
            }
            ui.label(tr("URL to send each event to"));
            ui.add(
                egui::TextEdit::singleline(&mut d.value.hook_url)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .hint_text("http://ntfy.lan/vhs?tpl=1&m={{.message}}"),
            );
            let url = d.value.hook_url.trim();
            if !url.is_empty() && !url.starts_with("http://") && !url.starts_with("https://") {
                options_ok = false;
                ui.label(RichText::new(tr("The URL must start with http:// or https://")).color(ui::ERROR).size(13.0));
            }
            ui::note(
                ui,
                tr("The command and the URL get every event (recording started, tape ended, saved, error) as JSON. The command also gets RECWIND_EVENT, RECWIND_FILE and RECWIND_MESSAGE in its environment."),
            );
            while let Ok(e) = d.test_errors.1.try_recv() {
                d.test = Some(e);
            }
            ui.horizontal(|ui| {
                if ui::secondary_button(ui, tr("Send a test")).clicked() {
                    d.test = Some(tr("Sent: check that it arrived.").to_string());
                    events::send(&Event::Test, &capture_view::hooks(&d.value), &d.test_errors.0);
                }
                if let Some(t) = &d.test {
                    ui::note(ui, t);
                }
            });

            ui::section(ui, tr("Language"));
            // language names are written in their own language, so they can always be found
            let shown = match d.value.language.as_str() {
                "en" => "English".to_string(),
                "es" => "Español".to_string(),
                _ => tr("System default").to_string(),
            };
            egui::ComboBox::from_id_salt("language").width(220.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.value.language, "auto".to_string(), tr("System default"));
                ui.selectable_value(&mut d.value.language, "en".to_string(), "English");
                ui.selectable_value(&mut d.value.language, "es".to_string(), "Español");
            });

            });
            ui::button_row(ui, tr("Cancel"), tr("Save"), options_ok)
        });
        if let Some(save) = answer {
            let value = d.value.clone();
            self.dialog = None;
            if save {
                self.apply_settings(value);
            }
        }
    }

    /// The top bar: the two tabs on the left, the settings cog on the right. There is no menu: the only
    /// things it held were "open a video", which the Editor tab does, and "settings", which is the cog.
    fn top_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let has_editor = self.editor.is_some();
        let idle = self.capture.state() == capture_view::RecState::Idle;
        ui.horizontal(|ui| {
            // a dot on the Capture tab tells you a recording is running even when you are in the editor
            let badge = capture_view::rec_indicator(self.capture.state());
            if ui::tab(ui, "camera", tr("Capture"), self.tab == Tab::Capture, false, badge, "").clicked() {
                self.tab = Tab::Capture;
            }
            // With nothing open, the Editor tab is greyed out but still works: it asks for a video.
            let tip = if has_editor { "" } else { tr("Open a video to edit it (Ctrl+O)") };
            if ui::tab(ui, "film", tr("Editor"), self.tab == Tab::Editor, !has_editor, None, tip).clicked() {
                if has_editor {
                    self.tab = Tab::Editor;
                } else {
                    self.choose_file(&ctx);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let cog = icon_button(ui, "cog", 20.0, None, idle, &format!("{} (Ctrl+,)", tr("Capture settings")));
                if cog.clicked() {
                    self.open_settings();
                }
                if has_editor && icon_button(ui, "open", 20.0, None, true, tr("Open a video to edit it (Ctrl+O)")).clicked() {
                    self.choose_file(&ctx);
                }
            });
        });
    }

    fn choose_file(&mut self, ctx: &Context) {
        #[cfg(test)]
        {
            self.open_requests += 1; // a test must not open a real file dialog
            let _ = ctx;
            return;
        }
        #[allow(unreachable_code)]
        if self.pick.is_none() {
            let dir = self
                .capture
                .last_file()
                .and_then(|p| p.parent())
                .map(|p| p.to_path_buf())
                .or_else(|| Some(capture_view::temp_dir()));
            self.pick = Some(dialogs::pick_file(dir, ("Video", &["mp4", "mkv", "mov", "avi"]), capture_view::repaint_fn(ctx)));
        }
    }
}

fn device_combo(ui: &mut Ui, id: &str, list: &[Device], value: &mut String, width: f32) {
    let selected = match list.iter().find(|d| d.value == *value) {
        Some(d) => d.label.clone(),
        None if value.is_empty() => tr("Choose…").to_string(),
        None => format!("{} ({value})", tr("not connected")),
    };
    egui::ComboBox::from_id_salt(id).width(width).selected_text(selected).show_ui(ui, |ui| {
        for d in list {
            ui.selectable_value(value, d.value.clone(), &d.label);
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if self.first_frame {
            self.first_frame = false;
            if self.cfg_complete() {
                self.capture.restart_preview(&self.settings);
            } else {
                self.open_settings();
            }
        }

        // keyboard shortcuts of the app itself
        if self.dialog.is_none() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
                self.choose_file(&ctx);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Comma)) {
                self.open_settings();
            }
        }

        // closing the window while recording or exporting must ask first
        if ctx.input(|i| i.viewport().close_requested()) {
            let exporting = self.editor.as_ref().map(|e| e.is_busy()).unwrap_or(false);
            if exporting {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.status = tr("Wait for the export to finish or cancel it").to_string();
            } else if !self.capture.can_close() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else {
                self.capture.shutdown();
                if let Some(e) = self.editor.as_mut() {
                    e.shutdown();
                }
            }
        }

        // a file chosen with File > Open
        if let Some(rx) = &self.pick {
            if let Ok(res) = rx.try_recv() {
                self.pick = None;
                if let Some(p) = res {
                    self.open_editor(&ctx, p);
                }
            }
        }

        // capture keeps running (preview, recording) whichever tab is showing
        let action = self.capture.tick(&ctx, &self.settings, self.audio.as_ref());
        match action {
            Some(Action::OpenSettings) => self.open_settings(),
            Some(Action::OpenEditor(p)) => self.open_editor(&ctx, p),
            None => {}
        }

        egui::Panel::top("menu").show_inside(ui, |ui| self.top_bar(ui));

        let status = match (self.tab, &self.editor) {
            (Tab::Editor, Some(e)) => e.status.clone(),
            _ => self.capture.status().to_string(),
        };
        egui::Panel::bottom("status").show_inside(ui, |ui| {
            ui.label(RichText::new(if self.status.is_empty() { status } else { self.status.clone() }).size(13.0));
        });

        let mut action = None;
        match (self.tab, self.editor.as_mut()) {
            (Tab::Editor, Some(e)) => {
                e.set_settings(&self.settings);
                e.show(ui)
            }
            _ => action = self.capture.show(ui, &self.settings),
        }
        match action {
            Some(Action::OpenSettings) => self.open_settings(),
            Some(Action::OpenEditor(p)) => self.open_editor(&ctx, p),
            None => {}
        }

        self.settings_ui(&ctx);

        #[cfg(feature = "screenshot")]
        self.dev_step(&ctx);
    }
}

#[cfg(feature = "screenshot")]
impl App {
    fn dev_step(&mut self, ctx: &Context) {
        use crate::devtools::Step;
        match self.dev.step(ctx) {
            Some(Step::Demo) => {
                if let Some(e) = self.editor.as_mut() {
                    e.demo_setup();
                }
            }
            Some(Step::Dialog(name)) => match name.as_str() {
                "settings" => self.open_settings(),
                "close" => self.dialog = None,
                "recording" => self.capture.demo_recording(),
                "paused" => self.capture.demo_paused(),
                "progress" => {
                    if let Some(e) = self.editor.as_mut() {
                        e.demo_progress();
                    }
                }
                "export" => {
                    if let Some(e) = self.editor.as_mut() {
                        e.open_export();
                    }
                }
                _ => {}
            },
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};
    use egui_kittest::Harness;

    fn harness() -> Harness<'static, Option<App>> {
        let mut h = Harness::builder().with_step_dt(0.02).with_size(egui::vec2(900.0, 900.0)).build_ui_state(
            |ui, app: &mut Option<App>| {
                let a = app.get_or_insert_with(|| {
                    let mut a = App::new(ui.ctx(), None);
                    // never touch the real settings file in a test
                    a.settings = Settings::default();
                    a
                });
                egui::Panel::top("menu").show_inside(ui, |ui| a.top_bar(ui));
                a.settings_ui(ui.ctx());
            },
            None,
        );
        h.run_steps(10);
        h
    }

    fn app<'a>(h: &'a mut Harness<'static, Option<App>>) -> &'a mut App {
        h.state_mut().as_mut().unwrap()
    }

    #[test]
    fn the_editor_tab_asks_for_a_video_when_there_is_none() {
        let mut h = harness();
        assert!(app(&mut h).tab == Tab::Capture);
        // greyed out in looks, but it works: clicking it asks for a video instead of doing nothing
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Editor").click();
        h.run_steps(10);
        assert_eq!(app(&mut h).open_requests, 1, "it should ask for a video to open");
        assert!(app(&mut h).tab == Tab::Capture, "and stay on Capture until there is something to edit");
        // the Capture tab simply selects the screen
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Capture").click();
        h.run_steps(10);
        assert_eq!(app(&mut h).open_requests, 1);
    }

    #[test]
    fn there_is_no_menu_and_the_cog_opens_the_settings() {
        let mut h = harness();
        assert!(h.query_by_label("File").is_none(), "the File menu is gone");
        assert!(app(&mut h).dialog.is_none());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Capture settings (Ctrl+,)").click();
        h.run_steps(10);
        assert!(app(&mut h).dialog.is_some(), "the cog should open the settings");
        assert!(h.query_by_label("Capture settings").is_some());
    }

    #[test]
    fn the_cog_cannot_be_used_while_recording() {
        let mut h = harness();
        app(&mut h).capture.session.state = capture_view::RecState::Recording;
        h.run_steps(10);
        let cog = h.get_by_role_and_label(egui::accesskit::Role::Button, "Capture settings (Ctrl+,)");
        assert!(cog.accesskit_node().is_disabled(), "the cog is off while a recording is running");
        app(&mut h).capture.session.state = capture_view::RecState::Idle;
    }

    #[test]
    fn settings_close_with_cancel_or_escape_without_saving() {
        let mut h = harness();
        app(&mut h).settings.standard = "PAL".into();
        app(&mut h).dialog =
            Some(SettingsDialog::with(vec![], vec![], Settings { standard: "NTSC".into(), ..Settings::default() }));
        h.run_steps(10);
        assert!(h.query_by_label("Capture settings").is_some(), "the dialog should be showing");
        assert!(
            h.query_by_label("No capture device found. Connect the card and press the refresh button.").is_some(),
            "it should explain that no device was found"
        );
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
        h.run_steps(10);
        assert!(app(&mut h).dialog.is_none());
        assert_eq!(app(&mut h).settings.standard, "PAL", "Cancel must not change the settings");

        app(&mut h).dialog = Some(SettingsDialog::with(vec![], vec![], Settings::default()));
        h.run_steps(10);
        h.key_press(Key::Escape);
        h.run_steps(10);
        assert!(app(&mut h).dialog.is_none(), "Esc closes the dialog");
    }

    #[test]
    fn a_missing_device_is_shown_as_not_connected_not_as_a_raw_path() {
        let mut h = harness();
        let value = "/dev/video9".to_string();
        app(&mut h).dialog = Some(SettingsDialog::with(vec![], vec![], Settings { video: value, ..Settings::default() }));
        h.run_steps(10);
        // a combo box exposes its current text as its value
        let values: Vec<String> = h
            .query_all_by_role(egui::accesskit::Role::ComboBox)
            .filter_map(|n| n.accesskit_node().value().map(|v| v.to_string()))
            .collect();
        assert!(values.iter().any(|v| v == "not connected (/dev/video9)"), "combo boxes show: {values:?}");
    }

    fn open_dialog(h: &mut Harness<'static, Option<App>>, value: Settings) {
        app(h).dialog = Some(SettingsDialog::with(vec![], vec![], value));
        h.run_steps(10);
    }

    fn button(h: &Harness<'static, Option<App>>, label: &str) -> bool {
        h.query_by_role_and_label(egui::accesskit::Role::Button, label).is_some()
    }

    #[test]
    fn choosing_a_quality_profile_changes_the_setting_and_explains_it() {
        let mut h = harness();
        open_dialog(&mut h, Settings::default());
        for q in ["High", "Medium", "Low", "Custom"] {
            assert!(button(&h, q), "there should be a {q} button");
        }
        assert!(h.query_by_label("Best quality, large files. For archiving.").is_some());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Medium").click();
        h.run_steps(10);
        assert_eq!(app(&mut h).dialog.as_ref().unwrap().value.quality, "medium");
        assert!(h.query_by_label("Very good quality, about half the size of High.").is_some());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Low").click();
        h.run_steps(10);
        assert_eq!(app(&mut h).dialog.as_ref().unwrap().value.quality, "low");
        assert!(h.query_by_label("Small files, about a quarter of High or less. Softens the noise a little.").is_some());
        // the ffmpeg box only exists for Custom
        assert!(h.query_by_label("Start from High").is_none());
    }

    #[test]
    fn custom_options_are_validated_before_they_can_be_saved() {
        let mut h = harness();
        open_dialog(&mut h, Settings { quality: "custom".into(), custom_args: String::new(), ..Settings::default() });
        assert!(button(&h, "Start from High"));
        assert!(h.query_by_label("Write the ffmpeg options to use.").is_some(), "empty options need a message");
        let save = h.get_by_role_and_label(egui::accesskit::Role::Button, "Save");
        assert!(save.accesskit_node().is_disabled(), "Save must be off while the options are empty");

        // unreadable options (unclosed quote)
        app(&mut h).dialog.as_mut().unwrap().value.custom_args = "-c:v libx264 -metadata t=\"x".into();
        h.run_steps(10);
        assert!(h.query_by_label("These options cannot be read: check the quotes.").is_some());
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Save").accesskit_node().is_disabled());

        // "Start from High" fills in a working starting point and re-enables Save
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Start from High").click();
        h.run_steps(10);
        assert_eq!(app(&mut h).dialog.as_ref().unwrap().value.custom_args, quality::high_as_text());
        assert!(!h.get_by_role_and_label(egui::accesskit::Role::Button, "Save").accesskit_node().is_disabled());
    }

    #[test]
    fn built_in_profiles_never_block_saving() {
        let mut h = harness();
        // garbage in the custom box does not matter when a built-in profile is chosen
        open_dialog(&mut h, Settings { quality: "low".into(), custom_args: "garbage \"".into(), ..Settings::default() });
        assert!(!h.get_by_role_and_label(egui::accesskit::Role::Button, "Save").accesskit_node().is_disabled());
    }

    #[test]
    fn the_end_of_the_tape_and_the_hooks_are_set_in_the_dialog() {
        let mut h = harness();
        open_dialog(&mut h, Settings::default());
        for b in ["Stop and save", "Only notify", "Off", "Send a test"] {
            assert!(button(&h, b), "there should be a {b} button");
        }
        assert!(h.query_by_label("No picture for").is_some());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Off").click();
        h.run_steps(10);
        assert_eq!(app(&mut h).dialog.as_ref().unwrap().value.tape_end, "off");
        assert!(h.query_by_label("No picture for").is_none(), "no time to set when it is off");

        // a command with an unclosed quote and a URL that is not one cannot be saved
        app(&mut h).dialog.as_mut().unwrap().value.hook_command = "sh -c 'oops".into();
        h.run_steps(10);
        assert!(h.query_by_label("This command cannot be read: check the quotes.").is_some());
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Save").accesskit_node().is_disabled());
        app(&mut h).dialog.as_mut().unwrap().value.hook_command = "/usr/bin/true".into();
        app(&mut h).dialog.as_mut().unwrap().value.hook_url = "ntfy.lan/vhs".into();
        h.run_steps(10);
        assert!(h.query_by_label("The URL must start with http:// or https://").is_some());
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Save").accesskit_node().is_disabled());
        app(&mut h).dialog.as_mut().unwrap().value.hook_url = "http://ntfy.lan/vhs".into();
        h.run_steps(10);
        assert!(!h.get_by_role_and_label(egui::accesskit::Role::Button, "Save").accesskit_node().is_disabled());
    }
}
