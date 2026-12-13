//! The egui `App`: draws the current [`Screen`] and sends [`UiAction`]s.

use crate::handle::UiHandle;
use crate::model::{RoomScreen, Screen, SetupForm, SetupProblem, UiAction, clock_text};
use app::client::session::ClientInput;
use domain::chat::{ChatError, ChatText};
use domain::playback::PlaybackIntent;
use eframe::egui;
use std::path::Path;
use tokio::sync::mpsc::UnboundedSender;

const ERROR_COLOR: egui::Color32 = egui::Color32::from_rgb(220, 70, 70);

pub(crate) struct App {
    handle: UiHandle,
    actions: UnboundedSender<UiAction>,
    form: SetupForm,
    problems: Vec<SetupProblem>,
    draft: String,
    draft_error: Option<String>,
}

impl App {
    pub(crate) fn new(
        handle: UiHandle,
        actions: UnboundedSender<UiAction>,
        form: SetupForm,
    ) -> Self {
        App {
            handle,
            actions,
            form,
            problems: Vec::new(),
            draft: String::new(),
            draft_error: None,
        }
    }

    /// Sends an action; a failure means the session side has stopped, which
    /// leaves the window open.
    fn send(&self, action: UiAction) {
        let _ = self.actions.send(action);
    }

    fn setup_ui(&mut self, ui: &mut egui::Ui, error: Option<&str>) {
        if let Some(error) = error {
            ui.colored_label(ERROR_COLOR, error);
        }
        ui.heading("Watch together");
        ui.horizontal(|ui| {
            ui.label("Your name");
            ui.text_edit_singleline(&mut self.form.name);
        });
        ui.radio_value(&mut self.form.join, false, "Create a room");
        ui.radio_value(&mut self.form.join, true, "Join a room");
        ui.add_enabled_ui(self.form.join, |ui| {
            ui.horizontal(|ui| {
                ui.label("Room code");
                ui.text_edit_singleline(&mut self.form.code);
            });
        });
        let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
        if let Some(path) = dropped.first().map(|file| file.path().to_path_buf()) {
            self.form.file = Some(path);
        }
        ui.horizontal(|ui| {
            if ui.button("Choose file\u{2026}").clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                self.form.file = Some(path);
            }
            match self.form.file.as_deref().and_then(Path::file_name) {
                Some(name) => ui.label(name.to_string_lossy()),
                None => ui.weak("or drop a file here"),
            };
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Server");
            ui.text_edit_singleline(&mut self.form.server);
        });
        ui.horizontal(|ui| {
            ui.label("Passphrase");
            ui.add(egui::TextEdit::singleline(&mut self.form.passphrase).password(true));
        });
        if ui.button("Start").clicked() {
            match self.form.validate(Path::is_file) {
                Ok(start) => {
                    self.problems.clear();
                    self.send(UiAction::Start(start));
                    self.handle.show(Screen::Starting);
                }
                Err(problems) => self.problems = problems,
            }
        }
        for problem in &self.problems {
            ui.colored_label(ERROR_COLOR, problem.to_string());
        }
    }

    fn status_ui(ui: &mut egui::Ui, room: &RoomScreen) {
        ui.horizontal_wrapped(|ui| {
            if room.online {
                ui.label("\u{25cf} Connected");
            } else {
                ui.colored_label(ERROR_COLOR, "Reconnecting\u{2026}");
            }
            ui.label(format!("Room {}", room.code));
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(room.code.clone());
            }
            if let Some(status) = &room.status {
                ui.label(status);
            }
        });
        if room.mismatch {
            ui.colored_label(
                ERROR_COLOR,
                "Your file doesn't match the room's; your player is held paused",
            );
        }
    }

    fn playback_ui(&self, ui: &mut egui::Ui, room: &RoomScreen) {
        ui.horizontal(|ui| {
            if let Some(title) = &room.title {
                ui.strong(title);
            }
            let (label, intent) = if room.playing {
                ("Pause", PlaybackIntent::Pause)
            } else {
                ("Play", PlaybackIntent::Play)
            };
            if ui.button(label).clicked() {
                self.send(UiAction::Input(ClientInput::Request(intent)));
            }
            if let (Some(position), Some(duration)) = (room.position, room.duration) {
                ui.label(format!(
                    "{} / {}",
                    clock_text(position),
                    clock_text(duration)
                ));
            }
        });
    }

    fn members_ui(ui: &mut egui::Ui, room: &RoomScreen) {
        for member in &room.members {
            ui.horizontal(|ui| {
                ui.label(&member.name);
                if member.host {
                    ui.label("(host)");
                }
                if member.me {
                    ui.label("(you)");
                }
                if !member.connected {
                    ui.weak("(disconnected)");
                }
            });
        }
    }

    fn chat_ui(&mut self, ui: &mut egui::Ui, room: &RoomScreen) {
        let input_height = 40.0;
        let scroll_height = (ui.available_height() - input_height).max(0.0);
        egui::ScrollArea::vertical()
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &room.chat {
                    ui.label(format!("{}: {}", line.name, line.text));
                }
            });
        if let Some(error) = &self.draft_error {
            ui.colored_label(ERROR_COLOR, error);
        }
        ui.horizontal(|ui| {
            let edit = ui.text_edit_singleline(&mut self.draft);
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Send").clicked() || enter {
                self.send_draft();
                if enter {
                    edit.request_focus();
                }
            }
        });
    }

    fn send_draft(&mut self) {
        match ChatText::parse(&self.draft) {
            Ok(text) => {
                self.send(UiAction::Input(ClientInput::Chat(text)));
                self.draft.clear();
                self.draft_error = None;
            }
            Err(ChatError::EmptyText) => {}
            Err(e) => self.draft_error = Some(e.to_string()),
        }
    }

    fn room_ui(&mut self, ui: &mut egui::Ui, room: &RoomScreen) {
        Self::status_ui(ui, room);
        ui.separator();
        self.playback_ui(ui, room);
        ui.separator();
        Self::members_ui(ui, room);
        ui.separator();
        if ui.button("Leave").clicked() {
            self.send(UiAction::Leave);
        }
        ui.separator();
        self.chat_ui(ui, room);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let screen = self.handle.screen();
        egui::CentralPanel::default_margins().show(ui, |ui| match &screen {
            Screen::Setup { error } => self.setup_ui(ui, error.as_deref()),
            Screen::Starting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Connecting\u{2026}");
                });
            }
            Screen::Room(room) => self.room_ui(ui, room),
            Screen::Ended { message } => {
                ui.label(message);
                if ui.button("Start again").clicked() {
                    self.handle.show(Screen::Setup { error: None });
                }
            }
        });
    }
}
