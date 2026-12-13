//! The egui `App`: draws the current [`Screen`] and sends [`UiAction`]s.

use crate::handle::UiHandle;
use crate::icon::Glyph;
use crate::model::{
    RoomScreen, Screen, SetupField, SetupForm, SetupProblem, UiAction, clock_text, server_host,
};
use crate::theme::{self, Tone};
use crate::widgets::{self, FieldKind};
use app::client::session::ClientInput;
use domain::chat::{ChatError, ChatText};
use domain::playback::PlaybackIntent;
use eframe::egui::{self, Align, Frame, Layout, RichText, TextStyle, UiBuilder};
use std::path::Path;
use tokio::sync::mpsc::UnboundedSender;

/// The status line at the top of the setup card.
struct CardBanner<'a> {
    tone: Tone,
    glyph: Glyph,
    text: &'a str,
}

pub(crate) struct App {
    handle: UiHandle,
    actions: UnboundedSender<UiAction>,
    form: SetupForm,
    problems: Vec<SetupProblem>,
    draft: String,
    draft_error: Option<String>,
    /// The Connection disclosure is open.
    connection_open: bool,
    /// The last frame showed `Screen::Starting`.
    was_starting: bool,
    /// The setup card's height last frame, to center it vertically.
    card_height: f32,
}

impl App {
    pub(crate) fn new(
        handle: UiHandle,
        actions: UnboundedSender<UiAction>,
        form: SetupForm,
        connection_open: bool,
    ) -> Self {
        App {
            handle,
            actions,
            form,
            problems: Vec::new(),
            draft: String::new(),
            draft_error: None,
            connection_open,
            was_starting: false,
            card_height: 0.0,
        }
    }

    /// Sends an action; a failure means the session side has stopped, which
    /// leaves the window open.
    fn send(&self, action: UiAction) {
        let _ = self.actions.send(action);
    }

    fn setup_screen(&mut self, ui: &mut egui::Ui, banner: Option<CardBanner<'_>>, starting: bool) {
        let p = theme::palette(ui);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.bg_rail)
                    .inner_margin(theme::margin(theme::SPACE_6)),
            )
            .show(ui, |ui| {
                let viewport = ui.available_height();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(((viewport - self.card_height) / 2.0).max(0.0));
                        let avail = ui.available_rect_before_wrap();
                        let width = avail.width().min(theme::SETUP_CARD_WIDTH);
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(avail.center().x - width / 2.0, avail.top()),
                            egui::vec2(width, avail.height()),
                        );
                        let card = ui
                            .scope_builder(
                                UiBuilder::new()
                                    .max_rect(rect)
                                    .layout(Layout::top_down(Align::Min)),
                                |ui| {
                                    Frame::new()
                                        .fill(p.bg_chat)
                                        .corner_radius(theme::RADIUS_LG)
                                        .inner_margin(theme::margin(theme::SPACE_5))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            self.setup_card(ui, banner, starting);
                                        })
                                        .response
                                },
                            )
                            .inner;
                        let height = card.rect.height();
                        if (height - self.card_height).abs() > f32::EPSILON {
                            self.card_height = height;
                            ui.ctx().request_discard("the setup card changed height");
                        }
                    });
            });
    }

    fn setup_card(&mut self, ui: &mut egui::Ui, banner: Option<CardBanner<'_>>, starting: bool) {
        let p = theme::palette(ui);
        if let Some(banner) = banner {
            widgets::banner(ui, banner.tone, banner.glyph, banner.text);
            ui.add_space(theme::SPACE_4);
        }
        ui.label(
            RichText::new("Watch together")
                .text_style(TextStyle::Heading)
                .color(p.text_strong),
        );
        ui.label(RichText::new("Start a room or join one with its code.").color(p.text_muted));
        ui.add_space(theme::SPACE_4);
        let mut submit = ui
            .add_enabled_ui(!starting, |ui| self.setup_fields(ui))
            .inner;
        ui.add_space(theme::SPACE_5);
        // Outside the disabled block: a disabled parent would fade busy_button's label.
        ui.with_layout(Layout::top_down_justified(Align::Center), |ui| {
            if starting {
                let _ = widgets::busy_button(ui, "Connecting\u{2026}");
            } else {
                let label = if self.form.join {
                    "Join room"
                } else {
                    "Create room"
                };
                submit |= widgets::primary_button(ui, None, label).clicked();
            }
        });
        if submit && !starting {
            self.start();
        }
    }

    /// The error under `field`, if any.
    fn problem_text(&self, field: SetupField) -> Option<String> {
        self.problems
            .iter()
            .find(|problem| problem.field() == field)
            .map(ToString::to_string)
    }

    /// Draws the form's fields; returns `true` when Enter was pressed in one.
    fn setup_fields(&mut self, ui: &mut egui::Ui) -> bool {
        let p = theme::palette(ui);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let name_error = self.problem_text(SetupField::Name);
        let code_error = self.problem_text(SetupField::Code);
        let file_error = self.problem_text(SetupField::File);
        let server_error = self.problem_text(SetupField::Server);
        let mut submit = false;

        let _ = widgets::segmented(
            ui,
            &mut self.form.join,
            &[(false, "Create a room"), (true, "Join a room")],
        );
        ui.add_space(theme::SPACE_4);
        let response = widgets::field(
            ui,
            "Your name",
            &mut self.form.name,
            FieldKind::Text,
            name_error.as_deref(),
        );
        submit |= response.lost_focus() && enter;
        if self.form.join {
            ui.add_space(theme::SPACE_4);
            let response = widgets::field(
                ui,
                "Room code",
                &mut self.form.code,
                FieldKind::Mono,
                code_error.as_deref(),
            );
            submit |= response.lost_focus() && enter;
        }
        ui.add_space(theme::SPACE_4);
        self.file_row(ui, file_error.as_deref());
        ui.add_space(theme::SPACE_4);
        ui.horizontal(|ui| {
            let glyph = if self.connection_open {
                Glyph::ChevronDown
            } else {
                Glyph::ChevronRight
            };
            if widgets::ghost_button(ui, Some(glyph), "Connection").clicked() {
                self.connection_open = !self.connection_open;
            }
            if !self.connection_open
                && let Some(host) = server_host(&self.form.server)
            {
                ui.label(
                    RichText::new(host)
                        .text_style(TextStyle::Monospace)
                        .color(p.text_subtle),
                );
            }
        });
        if self.connection_open {
            ui.add_space(theme::SPACE_2);
            let response = widgets::field(
                ui,
                "Server",
                &mut self.form.server,
                FieldKind::Mono,
                server_error.as_deref(),
            );
            submit |= response.lost_focus() && enter;
            ui.add_space(theme::SPACE_4);
            let response = widgets::field(
                ui,
                "Passphrase",
                &mut self.form.passphrase,
                FieldKind::Secret,
                None,
            );
            submit |= response.lost_focus() && enter;
        }
        submit
    }

    fn file_row(&mut self, ui: &mut egui::Ui, error: Option<&str>) {
        let p = theme::palette(ui);
        if ui.is_enabled() {
            let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
            if let Some(path) = dropped.first().map(|file| file.path().to_path_buf()) {
                self.form.file = Some(path);
            }
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme::SPACE_1; // like `field`'s error gap
            ui.horizontal(|ui| {
                if widgets::secondary_button(ui, Some(Glyph::File), "Choose file\u{2026}").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_file()
                {
                    self.form.file = Some(path);
                }
                match self.form.file.as_deref().and_then(Path::file_name) {
                    Some(name) => ui.add(
                        egui::Label::new(RichText::new(name.to_string_lossy()).color(p.text))
                            .truncate(),
                    ),
                    None => ui.label(RichText::new("or drop a file here").color(p.text_subtle)),
                };
            });
            if let Some(error) = error {
                ui.label(
                    RichText::new(error)
                        .text_style(TextStyle::Small)
                        .color(p.danger),
                );
            }
        });
    }

    fn start(&mut self) {
        match self.form.validate(Path::is_file) {
            Ok(start) => {
                self.problems.clear();
                self.send(UiAction::Start(start));
                self.handle.show(Screen::Starting);
            }
            Err(problems) => {
                if problems
                    .iter()
                    .any(|problem| problem.field() == SetupField::Server)
                {
                    self.connection_open = true;
                }
                self.problems = problems;
            }
        }
    }

    fn status_ui(ui: &mut egui::Ui, room: &RoomScreen) {
        let p = theme::palette(ui);
        ui.horizontal_wrapped(|ui| {
            if room.online {
                ui.label("\u{25cf} Connected");
            } else {
                ui.colored_label(p.warning, "Reconnecting\u{2026}");
            }
            ui.label(format!("Room {}", room.code));
            if widgets::icon_button(ui, Glyph::Copy, "Copy room code").clicked() {
                ui.ctx().copy_text(room.code.clone());
            }
            if let Some(status) = &room.status {
                ui.label(status);
            }
        });
        if room.mismatch {
            ui.colored_label(
                p.warning,
                "Your file doesn't match the room's; your player is held paused",
            );
        }
    }

    fn playback_ui(&self, ui: &mut egui::Ui, room: &RoomScreen) {
        ui.horizontal(|ui| {
            if let Some(title) = &room.title {
                ui.strong(title);
            }
            let (glyph, label, intent) = if room.playing {
                (Glyph::Pause, "Pause", PlaybackIntent::Pause)
            } else {
                (Glyph::Play, "Play", PlaybackIntent::Play)
            };
            if widgets::icon_button(ui, glyph, label).clicked() {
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
        let p = theme::palette(ui);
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
            ui.label(
                RichText::new(error)
                    .text_style(TextStyle::Small)
                    .color(p.danger),
            );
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
        if widgets::danger_icon_button(ui, Glyph::Leave, "Leave the room").clicked() {
            self.send(UiAction::Leave);
        }
        ui.separator();
        self.chat_ui(ui, room);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let screen = self.handle.screen();
        // Open Connection only on the frame a start has just failed while
        // connecting, so the user can still close it afterwards.
        if self.was_starting
            && let Screen::Setup {
                failure: Some(failure),
            } = &screen
            && failure.connecting
        {
            self.connection_open = true;
        }
        self.was_starting = matches!(screen, Screen::Starting);
        match &screen {
            Screen::Setup { failure } => {
                let banner = failure.as_ref().map(|f| CardBanner {
                    tone: Tone::Danger,
                    glyph: Glyph::Warning,
                    text: &f.message,
                });
                self.setup_screen(ui, banner, false);
            }
            Screen::Starting => self.setup_screen(ui, None, true),
            Screen::Ended { message, failed } => {
                let (tone, glyph) = if *failed {
                    (Tone::Danger, Glyph::Warning)
                } else {
                    (Tone::Info, Glyph::Leave)
                };
                self.setup_screen(
                    ui,
                    Some(CardBanner {
                        tone,
                        glyph,
                        text: message,
                    }),
                    false,
                );
            }
            Screen::Room(room) => {
                egui::CentralPanel::default_margins().show(ui, |ui| self.room_ui(ui, room));
            }
        }
    }
}
