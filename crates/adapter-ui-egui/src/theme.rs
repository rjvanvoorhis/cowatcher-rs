//! The visual tokens and `apply`: the only place a color, size, margin, or
//! radius literal may appear (`docs/ui-styleguide.md` §2).

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};
use std::collections::BTreeMap;

/// What a status means, which decides its color (guide §6): chosen by what a
/// state means to the user, never by taste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Nothing to report.
    Neutral,
    /// In progress, informational.
    Info,
    /// Online, matches, connected.
    Success,
    /// Needs attention, nothing broken.
    Warning,
    /// Failed, refused, destructive.
    Danger,
}

impl Tone {
    /// Every tone, for the styleguide example.
    pub const ALL: [Tone; 5] = [
        Tone::Neutral,
        Tone::Info,
        Tone::Success,
        Tone::Warning,
        Tone::Danger,
    ];
}

/// Every color token (guide §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Deepest layer.
    pub bg_rail: Color32,
    /// Sidebars.
    pub bg_sidebar: Color32,
    /// Conversation, header, cards.
    pub bg_chat: Color32,
    /// Tooltips, menus, toasts.
    pub bg_floating: Color32,
    /// Text fields, the composer.
    pub bg_input: Color32,
    /// A hovered row.
    pub bg_hover: Color32,
    /// A pressed or selected row.
    pub bg_selected: Color32,
    /// Names, headings, the room title.
    pub text_strong: Color32,
    /// Message bodies, UI body.
    pub text: Color32,
    /// Secondary text, section labels, placeholders.
    pub text_muted: Color32,
    /// Times, hints, a disconnected member's name.
    pub text_subtle: Color32,
    /// The 1px edge of text fields and outlined buttons.
    pub border_control: Color32,
    /// Decorative dividers.
    pub rule: Color32,
    /// Links, the focus ring, the selected toggle's text.
    pub accent: Color32,
    /// Primary button fill.
    pub accent_solid: Color32,
    /// Primary button, hovered.
    pub accent_solid_hover: Color32,
    /// Primary button, pressed.
    pub accent_solid_active: Color32,
    /// Text and glyphs on any `*_solid` fill.
    pub on_solid: Color32,
    /// Online, matches, connected.
    pub success: Color32,
    /// A confirming fill (rare).
    pub success_solid: Color32,
    /// In progress, informational.
    pub info: Color32,
    /// Needs attention, nothing broken; the host crown.
    pub warning: Color32,
    /// Failed, refused, destructive.
    pub danger: Color32,
    /// A destructive button, hovered.
    pub danger_solid: Color32,
    /// Success at 16% over `bg_chat`.
    pub success_soft: Color32,
    /// Warning at 16% over `bg_chat`.
    pub warning_soft: Color32,
    /// Danger at 16% over `bg_chat`.
    pub danger_soft: Color32,
    /// Info at 16% over `bg_chat`.
    pub info_soft: Color32,
    /// The 8 avatar fills, each carrying `on_solid` at 4.5:1 or better.
    pub avatars: [Color32; 8],
}

impl Palette {
    /// The dark palette.
    pub const DARK: Palette = Palette {
        bg_rail: Color32::from_rgb(0x1b, 0x1c, 0x21),
        bg_sidebar: Color32::from_rgb(0x23, 0x24, 0x29),
        bg_chat: Color32::from_rgb(0x2b, 0x2d, 0x33),
        bg_floating: Color32::from_rgb(0x14, 0x15, 0x19),
        bg_input: Color32::from_rgb(0x36, 0x38, 0x3f),
        bg_hover: Color32::from_rgb(0x33, 0x35, 0x3b),
        bg_selected: Color32::from_rgb(0x3d, 0x3f, 0x47),
        text_strong: Color32::from_rgb(0xf2, 0xf3, 0xf5),
        text: Color32::from_rgb(0xdb, 0xdd, 0xe3),
        text_muted: Color32::from_rgb(0xb0, 0xb3, 0xbb),
        text_subtle: Color32::from_rgb(0x9a, 0x9d, 0xa6),
        border_control: Color32::from_rgb(0x80, 0x83, 0x8d),
        rule: Color32::from_rgb(0x3b, 0x3d, 0x44),
        accent: Color32::from_rgb(0xae, 0xa8, 0xff),
        accent_solid: Color32::from_rgb(0x5b, 0x4e, 0xe0),
        accent_solid_hover: Color32::from_rgb(0x6a, 0x5e, 0xf0),
        accent_solid_active: Color32::from_rgb(0x4c, 0x40, 0xcf),
        on_solid: Color32::from_rgb(0xff, 0xff, 0xff),
        success: Color32::from_rgb(0x45, 0xbd, 0x87),
        success_solid: Color32::from_rgb(0x1f, 0x7f, 0x52),
        info: Color32::from_rgb(0x62, 0xb6, 0xec),
        warning: Color32::from_rgb(0xe3, 0xa6, 0x3b),
        danger: Color32::from_rgb(0xf2, 0x7b, 0x73),
        danger_solid: Color32::from_rgb(0xc9, 0x3a, 0x36),
        success_soft: Color32::from_rgb(0x2f, 0x44, 0x40),
        warning_soft: Color32::from_rgb(0x48, 0x40, 0x34),
        danger_soft: Color32::from_rgb(0x4b, 0x39, 0x3d),
        info_soft: Color32::from_rgb(0x34, 0x43, 0x51),
        avatars: [
            Color32::from_rgb(0xc0, 0x39, 0x2b),
            Color32::from_rgb(0xb8, 0x5a, 0x14),
            Color32::from_rgb(0x8a, 0x6d, 0x00),
            Color32::from_rgb(0x2e, 0x7d, 0x4f),
            Color32::from_rgb(0x13, 0x75, 0x6f),
            Color32::from_rgb(0x2f, 0x6d, 0xb5),
            Color32::from_rgb(0x6a, 0x4f, 0xc9),
            Color32::from_rgb(0xb0, 0x3a, 0x7a),
        ],
    };

    /// Every color token with its name, for the styleguide example. The array
    /// length makes a new field a compile error here until it is listed.
    #[must_use]
    pub const fn swatches(&self) -> [(&'static str, Color32); 28] {
        [
            ("bg_rail", self.bg_rail),
            ("bg_sidebar", self.bg_sidebar),
            ("bg_chat", self.bg_chat),
            ("bg_floating", self.bg_floating),
            ("bg_input", self.bg_input),
            ("bg_hover", self.bg_hover),
            ("bg_selected", self.bg_selected),
            ("text_strong", self.text_strong),
            ("text", self.text),
            ("text_muted", self.text_muted),
            ("text_subtle", self.text_subtle),
            ("border_control", self.border_control),
            ("rule", self.rule),
            ("accent", self.accent),
            ("accent_solid", self.accent_solid),
            ("accent_solid_hover", self.accent_solid_hover),
            ("accent_solid_active", self.accent_solid_active),
            ("on_solid", self.on_solid),
            ("success", self.success),
            ("success_solid", self.success_solid),
            ("info", self.info),
            ("warning", self.warning),
            ("danger", self.danger),
            ("danger_solid", self.danger_solid),
            ("success_soft", self.success_soft),
            ("warning_soft", self.warning_soft),
            ("danger_soft", self.danger_soft),
            ("info_soft", self.info_soft),
        ]
    }

    /// The color of a status: its glyph, its dot, its text on a plain surface.
    #[must_use]
    pub const fn tone(&self, tone: Tone) -> Color32 {
        match tone {
            Tone::Neutral => self.text_muted,
            Tone::Info => self.info,
            Tone::Success => self.success,
            Tone::Warning => self.warning,
            Tone::Danger => self.danger,
        }
    }

    /// A tinted background for a status (banners, badges). Only on `bg_chat`.
    #[must_use]
    pub const fn tone_soft(&self, tone: Tone) -> Color32 {
        match tone {
            Tone::Neutral => self.bg_input,
            Tone::Info => self.info_soft,
            Tone::Success => self.success_soft,
            Tone::Warning => self.warning_soft,
            Tone::Danger => self.danger_soft,
        }
    }
}

/// The palette for this `Ui`. Dark only for now (§3); the parameter is
/// where a light palette would be chosen.
#[must_use]
pub fn palette(_ui: &egui::Ui) -> &'static Palette {
    &Palette::DARK
}

/// 4: glyph to label, inside a badge.
pub const SPACE_1: f32 = 4.0;
/// 8: controls in a row, list rows.
pub const SPACE_2: f32 = 8.0;
/// 12: padding inside a row, a card's inner gaps.
pub const SPACE_3: f32 = 12.0;
/// 16: panel padding, between form fields.
pub const SPACE_4: f32 = 16.0;
/// 24: the setup card's padding, between sections.
pub const SPACE_5: f32 = 24.0;
/// 32: the setup screen's outer gutter.
pub const SPACE_6: f32 = 32.0;

/// Every button, field, and toggle.
pub const CONTROL_HEIGHT: f32 = 32.0;
/// The avatar on a message group.
pub const AVATAR_MESSAGE: f32 = 40.0;
/// The avatar in the member list and the user panel.
pub const AVATAR_MEMBER: f32 = 32.0;
/// The presence dot.
pub const PRESENCE_DOT: f32 = 10.0;
/// The ring of surface color around the presence dot.
pub const PRESENCE_RING: f32 = 3.0;
/// The left sidebar.
pub const SIDEBAR_WIDTH: f32 = 240.0;
/// The right member list.
pub const MEMBERS_WIDTH: f32 = 220.0;
/// The header bar over the chat.
pub const HEADER_HEIGHT: f32 = 48.0;
/// The composer.
pub const COMPOSER_MIN_HEIGHT: f32 = 44.0;
/// The setup card's maximum width.
pub const SETUP_CARD_WIDTH: f32 = 420.0;
/// The user panel at the sidebar's foot.
pub const USER_PANEL_HEIGHT: f32 = 52.0;
/// A member list row.
pub const MEMBER_ROW_HEIGHT: f32 = 44.0;
/// The now-playing progress line.
pub const PROGRESS_HEIGHT: f32 = 4.0;
/// Below this window width the member list hides behind a toggle.
pub const MEMBERS_BREAKPOINT: f32 = 900.0;
/// The window's default inner size.
pub const WINDOW_SIZE: [f32; 2] = [1000.0, 640.0];
/// The window's minimum inner size.
pub const WINDOW_MIN_SIZE: [f32; 2] = [720.0, 480.0];
/// The emoji popup's height cap: `EMOJI_SUGGESTIONS` rows, unscrolled.
pub const COMPLETION_MAX_HEIGHT: f32 = 340.0;

/// Small icon, beside `Small`/`Button` text.
pub const ICON_SM: f32 = 16.0;
/// Medium icon, beside `Body` text.
pub const ICON_MD: f32 = 20.0;
/// Large icon, empty states.
pub const ICON_LG: f32 = 32.0;
/// A control's edge.
pub const BORDER_WIDTH: f32 = 1.0;
/// The focus outline.
pub const FOCUS_WIDTH: f32 = 2.0;
/// An avatar letter's size as a share of the diameter.
pub const AVATAR_LETTER: f32 = 0.45;

/// Badges, hover highlights on rows.
pub const RADIUS_SM: u8 = 4;
/// Buttons, fields, the composer, toasts.
pub const RADIUS_MD: u8 = 8;
/// The setup card, the now-playing card.
pub const RADIUS_LG: u8 = 12;

/// The shadow of floating things (black at 40%).
pub const SHADOW_FLOAT: egui::Shadow = egui::Shadow {
    offset: [0, 4],
    blur: 16,
    spread: 0,
    color: Color32::from_black_alpha(102),
};

/// `Heading` size.
pub const SIZE_HEADING: f32 = 24.0;
/// Title style size.
pub const SIZE_TITLE: f32 = 16.0;
/// `Body` size.
pub const SIZE_BODY: f32 = 15.0;
/// Author style size.
pub const SIZE_AUTHOR: f32 = 15.0;
/// `Button` size.
pub const SIZE_BUTTON: f32 = 14.0;
/// `Small` size.
pub const SIZE_SMALL: f32 = 12.0;
/// Caps style size.
pub const SIZE_CAPS: f32 = 12.0;
/// `Monospace` size.
pub const SIZE_MONO: f32 = 14.0;

/// A uniform margin from a `SPACE_*` step (`Margin` takes `i8`).
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "SPACE_* steps are small whole numbers"
)]
pub fn margin(space: f32) -> egui::Margin {
    egui::Margin::same(space as i8)
}

const INTER_REGULAR: &[u8] = include_bytes!("../assets/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/Inter-SemiBold.ttf");

/// The semibold family (egui picks weight by family, §2 Type).
#[must_use]
pub fn strong() -> egui::FontFamily {
    egui::FontFamily::Name("strong".into())
}

/// The room title and the now-playing title.
#[must_use]
pub fn title() -> TextStyle {
    TextStyle::Name("title".into())
}

/// A message group's author line and member names.
#[must_use]
pub fn author() -> TextStyle {
    TextStyle::Name("author".into())
}

/// Section and field labels (typed uppercase by the widget).
#[must_use]
pub fn caps() -> TextStyle {
    TextStyle::Name("caps".into())
}

/// Inter regular in front of egui's default proportional fallbacks, and a
/// `strong` family with Inter `SemiBold` in front of the same fallbacks.
#[must_use]
pub fn fonts() -> egui::FontDefinitions {
    use egui::{FontData, FontDefinitions, FontFamily};
    use std::sync::Arc;
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Inter-Regular".to_owned(),
        Arc::new(FontData::from_static(INTER_REGULAR)),
    );
    fonts.font_data.insert(
        "Inter-SemiBold".to_owned(),
        Arc::new(FontData::from_static(INTER_SEMIBOLD)),
    );
    let fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let family = |first: &str| {
        std::iter::once(first.to_owned())
            .chain(fallbacks.iter().cloned())
            .collect::<Vec<_>>()
    };
    fonts
        .families
        .insert(FontFamily::Proportional, family("Inter-Regular"));
    fonts.families.insert(strong(), family("Inter-SemiBold"));
    fonts
}

/// Installs the dark theme, the fonts, the text styles, and the spacing.
/// Call once, from the eframe creation closure (§3).
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&Palette::DARK));
    ctx.set_fonts(fonts());
    ctx.all_styles_mut(|style| {
        style.text_styles = text_styles();
        spacing(&mut style.spacing);
    });
}

fn text_styles() -> BTreeMap<TextStyle, FontId> {
    use egui::FontFamily::{Monospace, Proportional};
    BTreeMap::from([
        (TextStyle::Heading, FontId::new(SIZE_HEADING, strong())),
        (title(), FontId::new(SIZE_TITLE, strong())),
        (TextStyle::Body, FontId::new(SIZE_BODY, Proportional)),
        (author(), FontId::new(SIZE_AUTHOR, strong())),
        (TextStyle::Button, FontId::new(SIZE_BUTTON, strong())),
        (TextStyle::Small, FontId::new(SIZE_SMALL, Proportional)),
        (caps(), FontId::new(SIZE_CAPS, strong())),
        (TextStyle::Monospace, FontId::new(SIZE_MONO, Monospace)),
    ])
}

fn spacing(spacing: &mut egui::Spacing) {
    spacing.item_spacing = egui::vec2(SPACE_2, SPACE_2);
    spacing.button_padding = egui::vec2(SPACE_3, SPACE_1);
    spacing.interact_size.y = CONTROL_HEIGHT;
    spacing.icon_spacing = SPACE_1;
    spacing.window_margin = margin(SPACE_3);
    spacing.menu_margin = margin(SPACE_2);
}

fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = p.bg_chat;
    v.window_fill = p.bg_floating;
    v.extreme_bg_color = p.bg_input;
    v.text_edit_bg_color = Some(p.bg_input);
    v.faint_bg_color = p.bg_hover;
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.danger;
    v.warn_fg_color = p.warning;
    v.weak_text_color = Some(p.text_muted);
    v.code_bg_color = p.bg_input;
    v.window_stroke = Stroke::NONE;
    v.window_shadow = SHADOW_FLOAT;
    v.popup_shadow = SHADOW_FLOAT;
    v.selection.bg_fill = p.accent_solid.gamma_multiply(0.5);
    v.selection.stroke = Stroke::new(BORDER_WIDTH, p.accent);

    let edge = Stroke::new(BORDER_WIDTH, p.border_control);
    let focus = Stroke::new(FOCUS_WIDTH, p.accent);
    let w = &mut v.widgets;
    w.noninteractive.fg_stroke.color = p.text;
    w.noninteractive.bg_stroke = Stroke::new(BORDER_WIDTH, p.rule);

    w.inactive.bg_fill = p.bg_input;
    w.inactive.weak_bg_fill = p.bg_input;
    w.inactive.bg_stroke = edge;
    w.inactive.fg_stroke.color = p.text;

    w.hovered.bg_fill = p.bg_selected;
    w.hovered.weak_bg_fill = p.bg_selected;
    w.hovered.bg_stroke = edge;
    w.hovered.fg_stroke.color = p.text_strong;

    w.active.bg_fill = p.bg_selected;
    w.active.weak_bg_fill = p.bg_selected;
    w.active.bg_stroke = focus;
    w.active.fg_stroke.color = p.text_strong;

    w.open = w.hovered;

    for state in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        state.corner_radius = CornerRadius::same(RADIUS_MD);
        state.expansion = 0.0;
    }
    v.window_corner_radius = CornerRadius::same(RADIUS_MD);
    v.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    v
}
