//! The egui `App`: draws the current [`Screen`] and sends [`UiAction`]s.

use crate::handle::UiHandle;
use crate::icon::{self, Glyph, IconSize};
use crate::model::{
    RoomScreen, Screen, SetupField, SetupForm, SetupProblem, SystemKind, TimelineEntry, ToastKind,
    UiAction, chars_left, clock_text, complete_shortcode, emoji_suggestions, frequent_emoji,
    progress_permille, server_host, timeline,
};
use crate::theme::{self, Tone};
use crate::widgets::{self, FieldKind, Presence};
use app::client::session::ClientInput;
use domain::chat::{ChatError, ChatText};
use domain::playback::PlaybackIntent;
use eframe::egui::{
    self, Align, Align2, CentralPanel, Frame, Layout, Margin, Panel, Rect, RichText, Sense, Shape,
    Stroke, TextStyle, UiBuilder, Vec2, epaint::RectShape, pos2, vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// How long a toast stays (egui time, seconds).
const TOAST_SECONDS: f64 = 5.0;
/// How long the copy confirmation shows (egui time, seconds).
const COPIED_SECONDS: f64 = 1.5;
/// Columns of the emoji picker grid.
const EMOJI_COLUMNS: usize = 8;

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
    pub(crate) draft: String,
    draft_error: Option<String>,
    /// The Connection disclosure is open.
    connection_open: bool,
    /// The last frame showed `Screen::Starting`.
    was_starting: bool,
    /// The setup card's height last frame, to center it vertically.
    card_height: f32,
    /// The member list was toggled open on a narrow window (kept for the session).
    members_toggled: bool,
    /// When the room code was last copied (egui time, seconds).
    copied_at: Option<f64>,
    /// When each toast was first shown (egui time, seconds).
    toast_seen: HashMap<u64, f64>,
    /// Toasts closed with their Close button.
    toast_dismissed: HashSet<u64>,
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
            members_toggled: false,
            copied_at: None,
            toast_seen: HashMap::new(),
            toast_dismissed: HashSet::new(),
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
        let p = theme::palette(ui);
        let wide = ui.available_width() >= theme::MEMBERS_BREAKPOINT;
        Panel::left("sidebar")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(theme::SIDEBAR_WIDTH)
            .frame(Frame::new().fill(p.bg_sidebar))
            .show(ui, |ui| {
                Panel::bottom("user")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(theme::USER_PANEL_HEIGHT)
                    .frame(
                        Frame::new()
                            .fill(p.bg_rail)
                            .inner_margin(theme::margin(theme::SPACE_2)),
                    )
                    .show(ui, |ui| self.user_panel(ui, room));
                CentralPanel::default()
                    .frame(Frame::new().inner_margin(theme::margin(theme::SPACE_4)))
                    .show(ui, |ui| self.sidebar(ui, room));
            });
        if wide || self.members_toggled {
            Panel::right("members")
                .resizable(false)
                .show_separator_line(false)
                .exact_size(theme::MEMBERS_WIDTH)
                .frame(
                    Frame::new()
                        .fill(p.bg_sidebar)
                        .inner_margin(theme::margin(theme::SPACE_4)),
                )
                .show(ui, |ui| Self::members(ui, room));
        }
        CentralPanel::default()
            .frame(Frame::new().fill(p.bg_chat))
            .show(ui, |ui| self.chat_column(ui, room, wide));
    }

    fn chat_column(&mut self, ui: &mut egui::Ui, room: &RoomScreen, wide: bool) {
        let p = theme::palette(ui);
        let header = Panel::top("header")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(theme::HEADER_HEIGHT)
            .frame(Frame::new().fill(p.bg_chat).inner_margin(Margin::symmetric(
                theme::margin(theme::SPACE_4).left,
                theme::margin(theme::SPACE_2).top,
            )))
            .show(ui, |ui| self.header(ui, room, wide))
            .response
            .rect;
        let composer = Panel::bottom("composer")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.bg_chat)
                    .inner_margin(theme::margin(theme::SPACE_4)),
            )
            .show(ui, |ui| self.composer(ui))
            .response
            .rect;
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.bg_chat)
                    .inner_margin(theme::margin(theme::SPACE_4)),
            )
            .show(ui, |ui| Self::conversation(ui, room));
        // After the panels above, so their fills don't cover it.
        ui.painter().hline(
            header.x_range(),
            header.bottom(),
            Stroke::new(theme::BORDER_WIDTH, p.bg_rail),
        );
        self.toasts(ui, room, composer);
    }

    fn header(&mut self, ui: &mut egui::Ui, room: &RoomScreen, wide: bool) {
        let p = theme::palette(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let title = room
                .title
                .clone()
                .unwrap_or_else(|| format!("Room {}", room.code));
            ui.label(
                RichText::new(title)
                    .text_style(theme::title())
                    .color(p.text_strong),
            );
            if !wide {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if self.members_toggled {
                        "Hide members"
                    } else {
                        "Show members"
                    };
                    if widgets::icon_button(ui, Glyph::Users, label).clicked() {
                        self.members_toggled = !self.members_toggled;
                    }
                });
            }
        });
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, room: &RoomScreen) {
        let p = theme::palette(ui);
        widgets::section_label(ui, "Room");
        ui.horizontal(|ui| {
            ui.label(RichText::new(&room.code).monospace().color(p.text_strong));
            let now = ui.input(|i| i.time);
            match self.copied_at {
                Some(at) if now - at < COPIED_SECONDS => {
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(theme::CONTROL_HEIGHT), Sense::hover());
                    icon::paint(
                        ui.painter(),
                        Rect::from_center_size(rect.center(), Vec2::splat(theme::ICON_SM)),
                        Glyph::Check,
                        p.success,
                    );
                    ui.ctx().request_repaint_after(Duration::from_secs_f64(
                        COPIED_SECONDS - (now - at),
                    ));
                }
                _ => {
                    if widgets::icon_button(ui, Glyph::Copy, "Copy room code").clicked() {
                        ui.ctx().copy_text(room.code.clone());
                        self.copied_at = Some(now);
                    }
                }
            }
        });
        ui.add_space(theme::SPACE_5);
        widgets::section_label(ui, "Now playing");
        if let Some(title) = &room.title {
            self.now_playing_card(ui, room, title);
        } else {
            let host = room.members.iter().any(|m| m.me && m.host);
            let line = if host {
                "Share a file to start watching."
            } else {
                "The host hasn't shared a file yet."
            };
            widgets::empty_state(
                ui,
                Glyph::File,
                IconSize::Md,
                "Nothing playing",
                line,
                |_| {},
            );
        }
    }

    fn now_playing_card(&self, ui: &mut egui::Ui, room: &RoomScreen, title: &str) {
        let p = theme::palette(ui);
        Frame::new()
            .fill(p.bg_chat)
            .corner_radius(theme::RADIUS_LG)
            .inner_margin(theme::margin(theme::SPACE_3))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(title)
                            .text_style(theme::title())
                            .color(p.text_strong),
                    )
                    .truncate(),
                );
                ui.horizontal(|ui| {
                    let (glyph, label, intent) = if room.playing {
                        (Glyph::Pause, "Pause", PlaybackIntent::Pause)
                    } else {
                        (Glyph::Play, "Play", PlaybackIntent::Play)
                    };
                    if widgets::icon_button(ui, glyph, label).clicked() {
                        self.send(UiAction::Input(ClientInput::Request(intent)));
                    }
                    if let (Some(position), Some(duration)) = (room.position, room.duration) {
                        ui.label(
                            RichText::new(format!(
                                "{} / {}",
                                clock_text(position),
                                clock_text(duration)
                            ))
                            .monospace()
                            .size(theme::SIZE_SMALL)
                            .color(p.text_muted),
                        );
                    }
                });
                let (track, _) = ui.allocate_exact_size(
                    vec2(ui.available_width(), theme::PROGRESS_HEIGHT),
                    Sense::hover(),
                );
                ui.painter()
                    .rect_filled(track, theme::RADIUS_SM, p.bg_input);
                if let (Some(position), Some(duration)) = (room.position, room.duration) {
                    let mut elapsed = track;
                    elapsed.set_width(
                        track.width() * f32::from(progress_permille(position, duration)) / 1000.0,
                    );
                    ui.painter()
                        .rect_filled(elapsed, theme::RADIUS_SM, p.accent);
                }
                ui.add_space(theme::SPACE_2);
                if room.mismatch {
                    widgets::badge(
                        ui,
                        Tone::Warning,
                        Some(Glyph::Warning),
                        "Doesn't match \u{2014} your player is paused",
                    );
                } else {
                    widgets::badge(ui, Tone::Success, Some(Glyph::Check), "Your copy matches");
                }
            });
    }

    fn user_panel(&self, ui: &mut egui::Ui, room: &RoomScreen) {
        let p = theme::palette(ui);
        let Some(me) = room.members.iter().find(|m| m.me) else {
            return;
        };
        ui.horizontal_centered(|ui| {
            let avatar = widgets::avatar(ui, &me.name, theme::AVATAR_MEMBER);
            let presence = if room.online {
                Presence::Connected
            } else {
                Presence::Disconnected
            };
            widgets::presence_dot(ui, avatar.rect, presence, p.bg_rail);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new(&me.name)
                        .text_style(theme::author())
                        .color(p.text_strong),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_1;
                    ui.spacing_mut().interact_size.y = theme::ICON_SM;
                    if room.online {
                        ui.label(
                            RichText::new("Connected")
                                .text_style(TextStyle::Small)
                                .color(p.success),
                        );
                    } else {
                        ui.spinner();
                        ui.label(
                            RichText::new("Reconnecting\u{2026}")
                                .text_style(TextStyle::Small)
                                .color(p.warning),
                        );
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::danger_icon_button(ui, Glyph::Leave, "Leave the room").clicked() {
                    self.send(UiAction::Leave);
                }
            });
        });
    }

    fn members(ui: &mut egui::Ui, room: &RoomScreen) {
        let p = theme::palette(ui);
        widgets::section_label(ui, &format!("Members \u{2014} {}", room.members.len()));
        ui.add_space(theme::SPACE_2);
        for member in &room.members {
            let backdrop = ui.painter().add(Shape::Noop);
            let row = ui.allocate_ui_with_layout(
                vec2(ui.available_width(), theme::MEMBER_ROW_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let avatar = widgets::avatar(ui, &member.name, theme::AVATAR_MEMBER);
                    let presence = if member.connected {
                        Presence::Connected
                    } else {
                        Presence::Disconnected
                    };
                    widgets::presence_dot(ui, avatar.rect, presence, p.bg_sidebar);
                    let color = if member.connected {
                        p.text
                    } else {
                        p.text_subtle
                    };
                    let name = ui.label(
                        RichText::new(&member.name)
                            .text_style(theme::author())
                            .color(color),
                    );
                    if !member.connected {
                        name.on_hover_text("Lost connection, may rejoin");
                    }
                    if member.host {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(theme::ICON_SM), Sense::hover());
                        icon::paint(ui.painter(), rect, Glyph::Crown, p.warning);
                        ui.interact(
                            rect,
                            ui.make_persistent_id(("host", &member.name)),
                            Sense::hover(),
                        )
                        .on_hover_text("Host");
                    }
                    if member.me {
                        ui.label(
                            RichText::new("you")
                                .text_style(TextStyle::Small)
                                .color(p.text_subtle),
                        );
                    }
                },
            );
            if ui.rect_contains_pointer(row.response.rect) {
                ui.painter().set(
                    backdrop,
                    RectShape::filled(row.response.rect, theme::RADIUS_SM, p.bg_hover),
                );
            }
            ui.add_space(theme::SPACE_2);
        }
    }

    fn conversation(ui: &mut egui::Ui, room: &RoomScreen) {
        if !room.online {
            widgets::banner(
                ui,
                Tone::Warning,
                Glyph::Offline,
                "Connection lost \u{2014} the room is paused until you're back",
            );
            ui.add_space(theme::SPACE_2);
        }
        if room.mismatch {
            widgets::banner(
                ui,
                Tone::Warning,
                Glyph::Warning,
                "Your copy doesn't match the room's file \u{2014} your player is paused",
            );
            ui.add_space(theme::SPACE_2);
        }
        if room.chat.is_empty() && room.rows.is_empty() {
            widgets::empty_state(
                ui,
                Glyph::Send,
                IconSize::Lg,
                "No messages yet",
                "Say hi \u{2014} the room code is in the sidebar.",
                |_| {},
            );
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for entry in timeline(&room.chat, &room.rows) {
                    match entry {
                        TimelineEntry::Group { name, lines } => {
                            widgets::message_group(ui, name, &lines);
                        }
                        TimelineEntry::System(row) => {
                            let glyph = match row.kind {
                                SystemKind::Joined(_) => Glyph::Users,
                                SystemKind::Left(_) => Glyph::Leave,
                                SystemKind::Dropped(_) => Glyph::Offline,
                                SystemKind::Back(_) | SystemKind::Rejoined => Glyph::Check,
                            };
                            widgets::system_row(ui, glyph, &row.kind.text());
                        }
                    }
                    ui.add_space(theme::SPACE_4);
                }
            });
    }

    fn composer(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let composer_id = ui.make_persistent_id("composer");
        let mut send = false;
        Frame::new()
            .fill(p.bg_input)
            .corner_radius(theme::RADIUS_MD)
            .inner_margin(theme::margin(theme::SPACE_2))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(theme::COMPOSER_MIN_HEIGHT - 2.0 * theme::SPACE_2);
                ui.horizontal(|ui| send = self.composer_row(ui, composer_id));
            });
        if send {
            self.send_draft();
        }
        if let Some(error) = &self.draft_error {
            ui.label(
                RichText::new(error)
                    .text_style(TextStyle::Small)
                    .color(p.danger),
            );
        }
    }

    /// The composer's controls; true when the draft should be sent.
    fn composer_row(&mut self, ui: &mut egui::Ui, composer_id: egui::Id) -> bool {
        let p = theme::palette(ui);
        let gap = ui.spacing().item_spacing.x;
        let countdown = chars_left(&self.draft).map(|n| {
            let color = if n == 0 { p.danger } else { p.text_subtle };
            RichText::new(format!("{n} left"))
                .text_style(TextStyle::Small)
                .color(color)
        });
        let counter_width = countdown.as_ref().map_or(0.0, |text| {
            let font = TextStyle::Small.resolve(ui.style());
            gap + ui
                .painter()
                .layout_no_wrap(text.text().to_owned(), font, p.text_subtle)
                .size()
                .x
        });
        // The picker and Send buttons, with the gaps around them.
        let reserved = 2.0 * (theme::CONTROL_HEIGHT + gap) + counter_width;
        let text_edit = egui::TextEdit::singleline(&mut self.draft)
            .frame(Frame::NONE)
            .align(Align2::LEFT_CENTER)
            .hint_text(RichText::new("Message the room").color(p.text_muted))
            .desired_width(ui.available_width() - reserved);
        let output = egui::CompletionPopup::new(composer_id)
            .max_height(theme::COMPLETION_MAX_HEIGHT)
            .show(ui, text_edit, |query| {
                emoji_suggestions(query.word)
                    .into_iter()
                    .map(|m| {
                        egui::Suggestion::new(m.emoji)
                            .content(format!("{}  :{}:", m.emoji, m.shortcode))
                    })
                    .collect()
            });
        let edit = &output.text_edit.response;
        if edit.changed()
            && let Some(cursor) = output.text_edit.cursor_range.map(|r| r.primary.index.0)
            && let Some((text, at)) = complete_shortcode(&self.draft, cursor)
        {
            self.draft = text;
            Self::set_cursor(ui, composer_id, at);
        }
        if let Some(text) = countdown {
            ui.label(text);
        }
        let picker = widgets::icon_button(ui, Glyph::Smiley, "Insert an emoji");
        self.emoji_picker(composer_id, &picker);
        let enter = edit.lost_focus()
            && output.accepted.is_none()
            && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let sent = widgets::icon_button(ui, Glyph::Send, "Send").clicked() || enter;
        if sent && enter {
            edit.request_focus();
        }
        sent
    }

    /// Moves the composer's cursor to the char index `at`.
    fn set_cursor(ui: &egui::Ui, composer_id: egui::Id, at: usize) {
        let mut state = egui::TextEdit::load_state(ui.ctx(), composer_id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(at),
            )));
        state.store(ui.ctx(), composer_id);
    }

    /// The picker grid that opens from the Smiley button.
    fn emoji_picker(&mut self, composer_id: egui::Id, button: &egui::Response) {
        egui::Popup::from_toggle_button_response(button)
            .align(egui::RectAlign::TOP_END)
            .show(|ui| {
                let mut picked = None;
                egui::Grid::new("emoji_grid").show(ui, |ui| {
                    for (i, emoji) in frequent_emoji().into_iter().enumerate() {
                        let text = RichText::new(emoji).text_style(TextStyle::Body);
                        if ui.add(egui::Button::new(text).frame(false)).clicked() {
                            picked = Some(emoji);
                        }
                        if (i + 1) % EMOJI_COLUMNS == 0 {
                            ui.end_row();
                        }
                    }
                });
                if let Some(emoji) = picked {
                    self.insert_emoji(ui, composer_id, emoji);
                }
            });
    }

    /// Inserts `emoji` at the composer's cursor (the end if it has none),
    /// leaves the cursor after it, and focuses the composer.
    fn insert_emoji(&mut self, ui: &mut egui::Ui, composer_id: egui::Id, emoji: &str) {
        let at = egui::TextEdit::load_state(ui.ctx(), composer_id)
            .and_then(|state| state.cursor.char_range())
            .map_or_else(|| self.draft.chars().count(), |r| r.primary.index.0);
        let byte = self
            .draft
            .char_indices()
            .nth(at)
            .map_or(self.draft.len(), |(byte, _)| byte);
        self.draft.insert_str(byte, emoji);
        Self::set_cursor(ui, composer_id, at + emoji.chars().count());
        ui.memory_mut(|m| m.request_focus(composer_id));
    }

    fn toasts(&mut self, ui: &mut egui::Ui, room: &RoomScreen, composer: Rect) {
        let now = ui.input(|i| i.time);
        let mut live = Vec::new();
        for toast in &room.toasts {
            if self.toast_dismissed.contains(&toast.id) {
                continue;
            }
            let seen = *self.toast_seen.entry(toast.id).or_insert(now);
            if now - seen >= TOAST_SECONDS {
                continue;
            }
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(TOAST_SECONDS - (now - seen)));
            live.push(toast);
        }
        if live.is_empty() {
            return;
        }
        egui::Area::new(ui.make_persistent_id("toasts"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(composer.center().x, composer.top() - theme::SPACE_2))
            .show(ui.ctx(), |ui| {
                for toast in live {
                    let (tone, glyph) = match toast.kind {
                        ToastKind::Rejected(_) => (Tone::Danger, Glyph::Warning),
                        ToastKind::NotConnected => (Tone::Warning, Glyph::Offline),
                    };
                    if widgets::toast(ui, tone, glyph, &toast.kind.text()).clicked() {
                        self.toast_dismissed.insert(toast.id);
                    }
                    ui.add_space(theme::SPACE_2);
                }
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    /// Draws the current screen. Split out of `eframe::App::ui` so tests can
    /// drive it without an `eframe::Frame`.
    pub(crate) fn draw(&mut self, ui: &mut egui::Ui) {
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
        if !matches!(screen, Screen::Room(_)) {
            // Toast ids restart at 0 with each session's `RoomLog`.
            self.toast_seen.clear();
            self.toast_dismissed.clear();
            self.copied_at = None;
        }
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
            Screen::Room(room) => self.room_ui(ui, room),
        }
    }
}
