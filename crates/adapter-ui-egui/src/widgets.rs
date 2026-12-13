//! Components that encode a rule (`docs/ui-styleguide.md` §5). Each reads the
//! palette from the `Ui` and returns its `Response`.

use crate::avatar_slot;
use crate::icon::{self, Glyph, IconSize};
use crate::theme::{self, Tone, margin};
use domain::markup;
use eframe::egui::{
    self, Align2, Atom, Atoms, Button, Color32, FontId, Frame, Rect, Response, RichText, Sense,
    Shape, Stroke, TextEdit, TextStyle, Ui, Vec2, epaint::RectShape, vec2,
};

/// The colors of a button in its three states.
/// Index 0 = inactive, 1 = hovered, 2 = active.
struct Look {
    fill: [Color32; 3],
    text: [Color32; 3],
    edge: Option<[Stroke; 3]>,
}

/// One button in the `Button` text style with `look` applied inside its own
/// scope, so nothing leaks to the caller's `Ui`.
fn styled_button(
    ui: &mut Ui,
    look: &Look,
    lead: Option<Atom<'static>>,
    label: Option<&str>,
    enabled: bool,
    min_size: Vec2,
) -> Response {
    ui.scope(|ui| {
        let style = ui.style_mut();
        style.override_font_id = Some(TextStyle::Button.resolve(style));
        let widgets = &mut style.visuals.widgets;
        for (i, w) in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ]
        .into_iter()
        .enumerate()
        {
            w.weak_bg_fill = look.fill[i];
            w.bg_fill = look.fill[i];
            w.fg_stroke.color = look.text[i];
            if let Some(edge) = look.edge {
                w.bg_stroke = edge[i];
            }
        }
        // A disabled widget is drawn with the `noninteractive` look.
        widgets.noninteractive.weak_bg_fill = look.fill[0];
        widgets.noninteractive.bg_fill = look.fill[0];
        widgets.noninteractive.fg_stroke.color = look.text[0];
        if let Some(edge) = look.edge {
            widgets.noninteractive.bg_stroke = edge[0];
        }
        let mut atoms = Atoms::default();
        if let Some(lead) = lead {
            atoms.push_right(lead);
        }
        if let Some(label) = label {
            atoms.push_right(label);
        }
        ui.add_enabled(enabled, Button::new(atoms).min_size(min_size))
    })
    .inner
}

fn text_button(ui: &mut Ui, look: &Look, glyph: Option<Glyph>, label: &str) -> Response {
    let lead = glyph.map(|g| icon::atom(g, IconSize::Sm));
    styled_button(ui, look, lead, Some(label), true, Vec2::ZERO)
}

fn primary_look(p: &theme::Palette) -> Look {
    Look {
        fill: [p.accent_solid, p.accent_solid_hover, p.accent_solid_active],
        text: [p.on_solid; 3],
        edge: Some([
            Stroke::NONE,
            Stroke::NONE,
            Stroke::new(theme::FOCUS_WIDTH, p.accent),
        ]),
    }
}

/// The one affirmative action: `accent_solid` fill, `on_solid` text.
#[must_use]
pub fn primary_button(ui: &mut Ui, glyph: Option<Glyph>, label: &str) -> Response {
    let look = primary_look(theme::palette(ui));
    text_button(ui, &look, glyph, label)
}

/// The default button: `bg_input` fill, `text`.
#[must_use]
pub fn secondary_button(ui: &mut Ui, glyph: Option<Glyph>, label: &str) -> Response {
    let p = theme::palette(ui);
    let look = Look {
        fill: [p.bg_input, p.bg_selected, p.bg_selected],
        text: [p.text, p.text_strong, p.text_strong],
        edge: None,
    };
    text_button(ui, &look, glyph, label)
}

/// An in-row or tertiary action: no fill until hover, `text_muted`.
#[must_use]
pub fn ghost_button(ui: &mut Ui, glyph: Option<Glyph>, label: &str) -> Response {
    let p = theme::palette(ui);
    let focus = Stroke::new(theme::FOCUS_WIDTH, p.accent);
    let look = Look {
        fill: [Color32::TRANSPARENT, p.bg_hover, p.bg_selected],
        text: [p.text_muted, p.text, p.text],
        edge: Some([Stroke::NONE, Stroke::NONE, focus]),
    };
    text_button(ui, &look, glyph, label)
}

/// A destructive action: outlined until hovered.
#[must_use]
pub fn danger_button(ui: &mut Ui, glyph: Option<Glyph>, label: &str) -> Response {
    let p = theme::palette(ui);
    let look = Look {
        fill: [Color32::TRANSPARENT, p.danger_solid, p.danger_solid],
        text: [p.danger, p.on_solid, p.on_solid],
        edge: Some([
            Stroke::new(theme::BORDER_WIDTH, p.danger),
            Stroke::new(theme::BORDER_WIDTH, p.danger_solid),
            Stroke::new(theme::FOCUS_WIDTH, p.accent),
        ]),
    };
    text_button(ui, &look, glyph, label)
}

/// The primary look, disabled, with a spinner where the glyph goes: the
/// control that started a request (§5 Buttons).
#[must_use]
pub fn busy_button(ui: &mut Ui, label: &str) -> Response {
    let look = primary_look(theme::palette(ui));
    let spinner = Atom::paint(Vec2::splat(theme::ICON_SM), |ui, args| {
        egui::Spinner::new()
            .size(args.rect.height())
            .color(args.fallback_text_color)
            .paint_at(ui, args.rect);
    });
    // The label is a status message: keep it at full strength, not faded.
    ui.scope(|ui| {
        ui.visuals_mut().disabled_alpha = 1.0;
        styled_button(ui, &look, Some(spinner), Some(label), false, Vec2::ZERO)
    })
    .inner
}

fn icon_button_with(ui: &mut Ui, look: &Look, glyph: Glyph, label: &str) -> Response {
    let enabled = ui.is_enabled();
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(theme::SPACE_2, theme::SPACE_2);
            let lead = Some(icon::atom(glyph, IconSize::Sm));
            let size = Vec2::splat(theme::CONTROL_HEIGHT);
            styled_button(ui, look, lead, None, enabled, size)
        })
        .inner;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response.on_hover_text(label)
}

/// An action its glyph carries alone: 32x32, no fill until hover. The label
/// is the accessible name and the tooltip.
#[must_use]
pub fn icon_button(ui: &mut Ui, glyph: Glyph, label: &str) -> Response {
    let p = theme::palette(ui);
    let look = Look {
        fill: [Color32::TRANSPARENT, p.bg_hover, p.bg_selected],
        text: [p.text_muted, p.text, p.text],
        edge: Some([
            Stroke::NONE,
            Stroke::NONE,
            Stroke::new(theme::FOCUS_WIDTH, p.accent),
        ]),
    };
    icon_button_with(ui, &look, glyph, label)
}

/// An `icon_button` that turns `danger` on hover (Leave).
#[must_use]
pub fn danger_icon_button(ui: &mut Ui, glyph: Glyph, label: &str) -> Response {
    let p = theme::palette(ui);
    let look = Look {
        fill: [Color32::TRANSPARENT, p.bg_hover, p.bg_selected],
        text: [p.text_muted, p.danger, p.danger],
        edge: Some([
            Stroke::NONE,
            Stroke::NONE,
            Stroke::new(theme::FOCUS_WIDTH, p.accent),
        ]),
    };
    icon_button_with(ui, &look, glyph, label)
}

/// What a field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// Ordinary text.
    Text,
    /// Monospace: the server address, the room code.
    Mono,
    /// Masked.
    Secret,
}

/// A caps label, a full-width input, and an optional error under it. Returns
/// the input's response.
pub fn field(
    ui: &mut Ui,
    label: &str,
    text: &mut String,
    kind: FieldKind,
    error: Option<&str>,
) -> Response {
    let p = theme::palette(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme::SPACE_1;
        ui.label(
            RichText::new(label.to_uppercase())
                .text_style(theme::caps())
                .color(p.text_muted),
        );
        let font = if kind == FieldKind::Mono {
            TextStyle::Monospace
        } else {
            TextStyle::Body
        };
        let response = ui.add(
            TextEdit::singleline(text)
                .font(font)
                .password(kind == FieldKind::Secret)
                .desired_width(f32::INFINITY)
                .min_size(vec2(0.0, theme::CONTROL_HEIGHT)),
        );
        if let Some(error) = error {
            ui.label(
                RichText::new(error)
                    .text_style(TextStyle::Small)
                    .color(p.danger),
            );
        }
        response
    })
    .inner
}

/// A track of mutually exclusive choices (two or three). Not tabs: it sets a
/// value.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "two or three options")]
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str)],
) -> Response {
    let p = theme::palette(ui);
    let count = options.len().max(1) as f32;
    let width = (ui.available_width()
        - theme::SPACE_1 * 2.0 // the track's inner margin
        - theme::SPACE_1 * (count - 1.0))
        / count;
    let enabled = ui.is_enabled();
    let before = *value;
    let mut response = Frame::new()
        .fill(p.bg_input)
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(margin(theme::SPACE_1))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_1;
                for &(option, label) in options {
                    let selected = option == *value;
                    let look = if selected {
                        Look {
                            fill: [p.bg_selected; 3],
                            text: [p.text_strong; 3],
                            edge: Some([
                                Stroke::NONE,
                                Stroke::NONE,
                                Stroke::new(theme::FOCUS_WIDTH, p.accent),
                            ]),
                        }
                    } else {
                        Look {
                            fill: [Color32::TRANSPARENT, p.bg_hover, p.bg_selected],
                            text: [p.text_muted, p.text, p.text],
                            edge: Some([
                                Stroke::NONE,
                                Stroke::NONE,
                                Stroke::new(theme::FOCUS_WIDTH, p.accent),
                            ]),
                        }
                    };
                    let segment = ui
                        .scope(|ui| {
                            ui.spacing_mut().interact_size.y =
                                theme::CONTROL_HEIGHT - 2.0 * theme::SPACE_1;
                            let size = vec2(width, theme::CONTROL_HEIGHT - 2.0 * theme::SPACE_1);
                            styled_button(ui, &look, None, Some(label), enabled, size)
                        })
                        .inner;
                    segment.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::RadioButton,
                            enabled,
                            selected,
                            label,
                        )
                    });
                    if segment.clicked() && !selected {
                        *value = option;
                    }
                }
            });
        })
        .response;
    if *value != before {
        response.mark_changed();
    }
    response
}

/// A filled circle with the name's first letter, colored by `avatar_slot`.
pub fn avatar(ui: &mut Ui, name: &str, diameter: f32) -> Response {
    let p = theme::palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), diameter / 2.0, p.avatars[avatar_slot(name)]);
    if let Some(first) = name.chars().next() {
        let letter: String = first.to_uppercase().collect();
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            letter,
            FontId::new(diameter * theme::AVATAR_LETTER, theme::strong()),
            p.on_solid,
        );
    }
    response
}

/// Whether a member's connection is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// Online.
    Connected,
    /// Seat held, connection lost.
    Disconnected,
}

/// Paints the presence dot on `avatar`'s lower-right edge, cut out with a ring
/// of `surface`. It paints and returns nothing: the one component that
/// decorates another's response instead of returning its own.
pub fn presence_dot(ui: &Ui, avatar: Rect, presence: Presence, surface: Color32) {
    let p = theme::palette(ui);
    let r = avatar.width() / 2.0;
    let center = avatar.center() + Vec2::splat(r * std::f32::consts::FRAC_1_SQRT_2);
    let painter = ui.painter();
    painter.circle_filled(
        center,
        theme::PRESENCE_DOT / 2.0 + theme::PRESENCE_RING,
        surface,
    );
    match presence {
        Presence::Connected => {
            painter.circle_filled(center, theme::PRESENCE_DOT / 2.0, p.success);
        }
        Presence::Disconnected => {
            painter.circle_stroke(
                center,
                theme::PRESENCE_DOT / 2.0 - theme::BORDER_WIDTH,
                Stroke::new(2.0 * theme::BORDER_WIDTH, p.text_subtle),
            );
        }
    }
}

/// A small tinted status label. Text is `text`, the glyph carries the tone.
pub fn badge(ui: &mut Ui, tone: Tone, glyph: Option<Glyph>, label: &str) -> Response {
    let p = theme::palette(ui);
    let text_color = if tone == Tone::Neutral {
        p.text_muted
    } else {
        p.text
    };
    Frame::new()
        .fill(p.tone_soft(tone))
        .corner_radius(theme::RADIUS_SM)
        .inner_margin(margin(theme::SPACE_1))
        .show(ui, |ui| {
            // `horizontal` takes its row height from the parent's
            // `interact_size`, so this is set before it, not inside it.
            ui.spacing_mut().interact_size.y = theme::ICON_SM;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_1;
                if let Some(glyph) = glyph {
                    icon::glyph(ui, glyph, IconSize::Sm, p.tone(tone));
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(label)
                            .text_style(TextStyle::Small)
                            .color(text_color),
                    )
                    .wrap(),
                );
            });
        })
        .response
}

/// A section or field label: uppercase, `caps`, `text_muted`.
pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    let p = theme::palette(ui);
    ui.label(
        RichText::new(text.to_uppercase())
            .text_style(theme::caps())
            .color(p.text_muted),
    )
}

/// A full-width tinted message with a glyph.
pub fn banner(ui: &mut Ui, tone: Tone, glyph: Glyph, text: &str) -> Response {
    let p = theme::palette(ui);
    Frame::new()
        .fill(p.tone_soft(tone))
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(margin(theme::SPACE_3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icon::glyph(ui, glyph, IconSize::Md, p.tone(tone));
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .text_style(TextStyle::Body)
                            .color(p.text),
                    )
                    .wrap(),
                );
            });
        })
        .response
}

/// A floating message with a Close button. Returns the Close button's
/// response, so `toast(..).clicked()` dismisses it. Timing and placement are
/// the caller's.
pub fn toast(ui: &mut Ui, tone: Tone, glyph: Glyph, text: &str) -> Response {
    let p = theme::palette(ui);
    Frame::new()
        .fill(p.bg_floating)
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(margin(theme::SPACE_3))
        .shadow(theme::SHADOW_FLOAT)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                icon::glyph(ui, glyph, IconSize::Md, p.tone(tone));
                ui.label(
                    RichText::new(text)
                        .text_style(TextStyle::Body)
                        .color(p.text),
                );
                icon_button(ui, Glyph::Close, "Dismiss")
            })
            .inner
        })
        .inner
}

/// A centered glyph, title, line, and an optional action.
pub fn empty_state(
    ui: &mut Ui,
    glyph: Glyph,
    size: IconSize,
    title: &str,
    line: &str,
    action: impl FnOnce(&mut Ui),
) -> Response {
    let p = theme::palette(ui);
    ui.vertical_centered(|ui| {
        icon::glyph(ui, glyph, size, p.text_subtle);
        ui.add_space(theme::SPACE_2);
        ui.label(
            RichText::new(title)
                .text_style(theme::author())
                .color(p.text_strong),
        );
        ui.label(
            RichText::new(line)
                .text_style(TextStyle::Body)
                .color(p.text_muted),
        );
        action(ui);
    })
    .response
}

/// A message group: a 40-point avatar, the author's name, then each line
/// under the name with `SPACE_1` between lines. A hovered line gets
/// `bg_hover` (`RADIUS_SM`).
pub fn message_group(ui: &mut Ui, name: &str, lines: &[&str]) -> Response {
    let p = theme::palette(ui);
    ui.horizontal_top(|ui| {
        avatar(ui, name, theme::AVATAR_MESSAGE);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme::SPACE_1;
            ui.label(
                RichText::new(name)
                    .text_style(theme::author())
                    .color(p.text_strong),
            );
            for line in lines {
                let idx = ui.painter().add(Shape::Noop);
                let r = message_text(ui, line);
                if r.hovered() {
                    ui.painter().set(
                        idx,
                        RectShape::filled(
                            r.rect.expand(theme::SPACE_1 / 2.0),
                            theme::RADIUS_SM,
                            p.bg_hover,
                        ),
                    );
                }
            }
        });
    })
    .response
}

/// One message line's text, with inline markup (`domain::markup`) drawn: bold,
/// italic, strikethrough, code, and links. Wraps within the available width.
pub fn message_text(ui: &mut Ui, text: &str) -> Response {
    let p = theme::palette(ui);
    // The row's height comes from the parent's `interact_size`: take the text's.
    let row = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for span in markup::parse(text) {
                    match span {
                        markup::Span::Text { text, style } => {
                            let mut rich = RichText::new(text)
                                .text_style(TextStyle::Body)
                                .color(p.text);
                            if style.bold {
                                rich = rich.family(theme::strong());
                            }
                            if style.italic {
                                rich = rich.italics();
                            }
                            if style.strike {
                                rich = rich.strikethrough();
                            }
                            if style.code {
                                rich = rich.code();
                            }
                            ui.add(egui::Label::new(rich).wrap());
                        }
                        markup::Span::Link { url } => {
                            ui.hyperlink(url);
                        }
                    }
                }
            })
        })
        .inner;
    // `horizontal_wrapped` senses nothing; hovering the line highlights it.
    ui.interact(row.response.rect, row.response.id, Sense::hover())
}

/// A system row: a `Small` glyph and one `text_muted` line, no avatar.
pub fn system_row(ui: &mut Ui, glyph: Glyph, text: &str) -> Response {
    let p = theme::palette(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::SPACE_2;
        icon::glyph(ui, glyph, IconSize::Sm, p.text_muted);
        ui.label(
            RichText::new(text)
                .text_style(TextStyle::Small)
                .color(p.text_muted),
        );
    })
    .response
}
