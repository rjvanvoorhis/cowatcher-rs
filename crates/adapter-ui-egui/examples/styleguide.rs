//! Every token, glyph, and component of the window, drawn live from fake data:
//! `cargo run -p adapter-ui-egui --example styleguide`.
//!
//! The rule from `docs/ui-styleguide.md`: anything added to `theme.rs`,
//! `icon.rs`, or `widgets.rs` is added here too.

use adapter_ui_egui::icon::{self, Glyph, IconSize};
use adapter_ui_egui::theme::{self, Palette, Tone};
use adapter_ui_egui::widgets::{self, FieldKind, Presence};
use eframe::egui::{self, Frame, RichText, Sense, TextStyle, Ui, Vec2};

/// Example-only: the size of a palette swatch.
const SWATCH: Vec2 = Vec2::new(40.0, 24.0);
/// Example-only: the size of a radius demo rect.
const RADIUS_DEMO: Vec2 = Vec2::new(64.0, 40.0);
/// Example-only: the columns of the emoji grid.
const EMOJI_COLUMNS: usize = 8;
/// Example-only: the height of a spacing bar.
const BAR_HEIGHT: f32 = 8.0;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cowatcher styleguide")
            .with_inner_size([1000.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Cowatcher styleguide",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(Styleguide::default()))
        }),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Create,
    Join,
}

struct Styleguide {
    name: String,
    server: String,
    passphrase: String,
    mode: Mode,
    show_errors: bool,
}

impl Default for Styleguide {
    fn default() -> Self {
        Self {
            name: String::new(),
            server: "ws://127.0.0.1:7878".to_owned(),
            passphrase: "secret".to_owned(),
            mode: Mode::Create,
            show_errors: true,
        }
    }
}

/// A text button constructor from `widgets`.
type TextButton = fn(&mut Ui, Option<Glyph>, &str) -> egui::Response;

fn hex(c: egui::Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn swatch(ui: &mut Ui, name: &str, color: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(SWATCH, Sense::hover());
        ui.painter().rect_filled(rect, theme::RADIUS_SM, color);
        ui.label(format!("{name}  {}", hex(color)));
    });
}

fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    widgets::section_label(ui, title);
    ui.add_space(theme::SPACE_2);
    body(ui);
    ui.add_space(theme::SPACE_5);
}

impl eframe::App for Styleguide {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                Self::tokens(ui);
                self.components(ui);
            });
        });
    }
}

impl Styleguide {
    fn tokens(ui: &mut Ui) {
        let p = Palette::DARK;
        section(ui, "Palette", |ui| {
            for (name, color) in p.swatches() {
                swatch(ui, name, color);
            }
            for (i, color) in p.avatars.into_iter().enumerate() {
                swatch(ui, &format!("avatar {i}"), color);
            }
        });
        section(ui, "Surfaces", |ui| {
            ui.horizontal(|ui| {
                for (name, color) in [
                    ("bg_rail", p.bg_rail),
                    ("bg_sidebar", p.bg_sidebar),
                    ("bg_chat", p.bg_chat),
                    ("bg_floating", p.bg_floating),
                ] {
                    Frame::new()
                        .fill(color)
                        .inner_margin(theme::margin(theme::SPACE_4))
                        .show(ui, |ui| {
                            ui.label(RichText::new(name).color(p.text));
                        });
                }
            });
        });
        section(ui, "Type", |ui| {
            let styles = [
                (TextStyle::Heading, "Heading, 24"),
                (theme::title(), "Title, 16"),
                (TextStyle::Body, "Body, 15"),
                (theme::author(), "Author, 15"),
                (TextStyle::Button, "Button, 14"),
                (TextStyle::Small, "Small, 12"),
                (theme::caps(), "CAPS, 12"),
                (TextStyle::Monospace, "Monospace, 14"),
            ];
            for (style, name) in styles {
                ui.label(RichText::new(format!("{name}: The quick brown fox")).text_style(style));
            }
            ui.label("Emoji fallback: \u{1F37F} \u{1F44B} \u{1F3AC}");
        });
        section(ui, "Spacing", |ui| {
            for (name, space) in [
                ("SPACE_1", theme::SPACE_1),
                ("SPACE_2", theme::SPACE_2),
                ("SPACE_3", theme::SPACE_3),
                ("SPACE_4", theme::SPACE_4),
                ("SPACE_5", theme::SPACE_5),
                ("SPACE_6", theme::SPACE_6),
            ] {
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(space, BAR_HEIGHT), Sense::hover());
                    ui.painter().rect_filled(rect, 0, p.accent);
                    ui.label(format!("{name} {space}"));
                });
            }
        });
        section(ui, "Radius", |ui| {
            ui.horizontal(|ui| {
                for radius in [theme::RADIUS_SM, theme::RADIUS_MD, theme::RADIUS_LG] {
                    let (rect, _) = ui.allocate_exact_size(RADIUS_DEMO, Sense::hover());
                    ui.painter().rect_filled(rect, radius, p.bg_input);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        radius.to_string(),
                        TextStyle::Small.resolve(ui.style()),
                        p.text,
                    );
                }
            });
        });
        section(ui, "Glyphs", |ui| Self::glyphs(ui, &p));
    }

    fn components(&mut self, ui: &mut Ui) {
        let p = Palette::DARK;
        section(ui, "Buttons", Self::buttons);
        section(ui, "Fields", |ui| self.fields(ui));
        section(ui, "Segmented", |ui| {
            let _ = widgets::segmented(
                ui,
                &mut self.mode,
                &[(Mode::Create, "Create a room"), (Mode::Join, "Join a room")],
            );
            ui.label(format!("Value: {:?}", self.mode));
        });
        section(ui, "Avatars and presence", |ui| Self::avatars(ui, &p));
        section(ui, "Badges", |ui| {
            ui.horizontal(|ui| {
                widgets::badge(ui, Tone::Success, Some(Glyph::Check), "Your copy matches");
                widgets::badge(
                    ui,
                    Tone::Warning,
                    Some(Glyph::Warning),
                    "Doesn't match \u{2014} your player is paused",
                );
                widgets::badge(ui, Tone::Info, None, "Checking your file\u{2026}");
                widgets::badge(ui, Tone::Neutral, None, "Not shared yet");
                widgets::badge(ui, Tone::Danger, Some(Glyph::Warning), "Refused");
            });
        });
        section(ui, "Banners", |ui| {
            widgets::banner(ui, Tone::Neutral, Glyph::File, "A neutral note");
            widgets::banner(ui, Tone::Info, Glyph::File, "Checking your file\u{2026}");
            widgets::banner(ui, Tone::Success, Glyph::Check, "Your copy matches");
            widgets::banner(
                ui,
                Tone::Warning,
                Glyph::Offline,
                "Connection lost \u{2014} the room is paused until you're back",
            );
            widgets::banner(
                ui,
                Tone::Danger,
                Glyph::Warning,
                "The server refused: wrong passphrase",
            );
        });
        section(ui, "Toasts", |ui| {
            let _ = widgets::toast(
                ui,
                Tone::Warning,
                Glyph::Offline,
                "Not connected; that wasn't sent",
            );
            ui.add_space(theme::SPACE_2);
            let _ = widgets::toast(
                ui,
                Tone::Danger,
                Glyph::Warning,
                "The server refused: \u{2026}",
            );
        });
        section(ui, "Empty states", |ui| {
            widgets::empty_state(
                ui,
                Glyph::Send,
                IconSize::Lg,
                "No messages yet",
                "Say hi \u{2014} the room code is in the sidebar.",
                |_| {},
            );
            ui.add_space(theme::SPACE_4);
            widgets::empty_state(
                ui,
                Glyph::File,
                IconSize::Md,
                "Nothing playing",
                "Share a file to start watching.",
                |ui| {
                    let _ = widgets::primary_button(ui, None, "Share a file");
                },
            );
        });
        Self::conversation(ui);
    }

    /// Message groups, system rows, and emoji.
    fn conversation(ui: &mut Ui) {
        section(ui, "Message groups", |ui| {
            widgets::message_group(ui, "Ana", &["hi! ready?", "got my popcorn"]);
            ui.add_space(theme::SPACE_4);
            widgets::message_group(ui, "Bo", &["yes"]);
        });
        section(ui, "Emoji", |ui| {
            let frequent = adapter_ui_egui::frequent_emoji();
            egui::Grid::new("emoji_grid").show(ui, |ui| {
                for row in frequent.chunks(EMOJI_COLUMNS) {
                    for emoji in row {
                        ui.label(RichText::new(*emoji).text_style(TextStyle::Body));
                    }
                    ui.end_row();
                }
            });
            ui.add_space(theme::SPACE_2);
            for m in adapter_ui_egui::emoji_suggestions(":sm") {
                ui.label(format!("{}  :{}:", m.emoji, m.shortcode));
            }
        });
        section(ui, "Markdown", |ui| {
            let _ = widgets::message_text(
                ui,
                "**bold**, *italic*, `code`, ~~gone~~ and https://example.com",
            );
        });
        section(ui, "System rows", |ui| {
            for (glyph, text) in [
                (Glyph::Users, "Bo joined"),
                (Glyph::Leave, "Bo left"),
                (Glyph::Offline, "Bo lost connection"),
                (Glyph::Check, "Bo is back"),
            ] {
                widgets::system_row(ui, glyph, text);
            }
        });
    }

    fn fields(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.show_errors, "Show field errors");
        let error = |text| self.show_errors.then_some(text);
        let (name_error, server_error, pass_error) = (
            error("Enter a name"),
            error("Not a server address"),
            error("Wrong passphrase"),
        );
        let _ = widgets::field(ui, "Your name", &mut self.name, FieldKind::Text, name_error);
        ui.add_space(theme::SPACE_4);
        let _ = widgets::field(
            ui,
            "Server",
            &mut self.server,
            FieldKind::Mono,
            server_error,
        );
        ui.add_space(theme::SPACE_4);
        let _ = widgets::field(
            ui,
            "Passphrase",
            &mut self.passphrase,
            FieldKind::Secret,
            pass_error,
        );
    }

    fn glyphs(ui: &mut Ui, p: &Palette) {
        egui::Grid::new("glyphs").show(ui, |ui| {
            ui.label("");
            for glyph in Glyph::ALL {
                ui.label(RichText::new(format!("{glyph:?}")).text_style(TextStyle::Small));
            }
            ui.end_row();
            for size in IconSize::ALL {
                ui.label(RichText::new(format!("{size:?}")).text_style(TextStyle::Small));
                for glyph in Glyph::ALL {
                    icon::glyph(ui, glyph, size, p.text);
                }
                ui.end_row();
            }
        });
        for tone in Tone::ALL {
            ui.horizontal(|ui| {
                for glyph in Glyph::ALL {
                    icon::glyph(ui, glyph, IconSize::Md, p.tone(tone));
                }
                ui.label(format!("{tone:?}"));
            });
        }
    }

    fn buttons(ui: &mut Ui) {
        let rows: [(&str, TextButton); 4] = [
            ("Primary", widgets::primary_button),
            ("Secondary", widgets::secondary_button),
            ("Ghost", widgets::ghost_button),
            ("Danger", widgets::danger_button),
        ];
        for (name, button) in rows {
            ui.horizontal(|ui| {
                let _ = button(ui, None, name);
                let _ = button(ui, Some(Glyph::File), name);
                ui.add_enabled_ui(false, |ui| {
                    let _ = button(ui, None, name);
                });
            });
        }
        ui.horizontal(|ui| {
            let _ = widgets::busy_button(ui, "Connecting\u{2026}");
            let _ = widgets::icon_button(ui, Glyph::Copy, "Copy room code");
            let _ = widgets::icon_button(ui, Glyph::Play, "Play");
            let _ = widgets::danger_icon_button(ui, Glyph::Leave, "Leave the room");
        });
    }

    fn avatars(ui: &mut Ui, p: &Palette) {
        let names = ["Ana", "Bo", "Cy", "Dee", "Eli", "Fay", "Gus", "Hal"];
        for size in [theme::AVATAR_MESSAGE, theme::AVATAR_MEMBER] {
            ui.horizontal(|ui| {
                for name in names {
                    let _ = widgets::avatar(ui, name, size);
                }
            });
        }
        ui.add_space(theme::SPACE_2);
        for surface in [p.bg_sidebar, p.bg_chat] {
            Frame::new()
                .fill(surface)
                .inner_margin(theme::margin(theme::SPACE_3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (name, presence) in
                            [("Ana", Presence::Connected), ("Bo", Presence::Disconnected)]
                        {
                            let response = widgets::avatar(ui, name, theme::AVATAR_MEMBER);
                            widgets::presence_dot(ui, response.rect, presence, surface);
                            ui.add_space(theme::SPACE_2);
                        }
                    });
                });
        }
    }
}
