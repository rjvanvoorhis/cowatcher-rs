# Plan 022: The UI foundation (theme, glyphs, widgets, styleguide example)

## Context / why

`docs/ui-styleguide.md` is the window's visual contract. Its §11 splits the
migration into four plans, and this plan is **step 1, the foundation**:
- `theme.rs`: the palette, the vendored Inter fonts, the text styles, the
  spacing, and `theme::apply`.
- `icon.rs`: the painted glyphs.
- `widgets.rs`: the components that encode a convention.
- `examples/styleguide.rs`: every token, glyph, and component drawn live.

**No screen changes.** `app.rs` is not touched, and `run` does not call
`theme::apply` yet: the existing window looks exactly as it does today.
Step 2 (the setup screen) wires `apply` in and starts using the widgets.

Read the guide's §1–§5 and §10 before starting. This plan gives the exact
values and APIs; the guide gives the reasons. Where the two disagree, this
plan wins, and the last step fixes the guide.

**Verified while planning against the egui 0.37.0 source in
`~/.cargo/registry/src/*/egui-0.37.0` (do not re-investigate):**
- **Emoji fonts are not bundled by default in 0.37.** The guide says to keep
  egui's emoji fonts as fallbacks, but `NotoEmoji-Regular` and
  `emoji-icon-font` only exist with egui's `monochrome_emoji_fonts` feature,
  which is off. `FontDefinitions::default()` gives
  `Proportional = ["Ubuntu-Light", "egui-icons"]`. eframe's default
  `system_fonts` feature, with `NativeOptions::system_font_fallback: true`,
  loads system fonts on demand for missing characters. So: put Inter in
  front of the default Proportional list and keep the rest as fallbacks.
  Do not add an `egui` dependency or a feature to get the bundled emoji.
- **`egui::WidgetType` is deprecated** (`#[deprecated]` alias of
  `egui::Role`). Use `egui::WidgetInfo::labeled(egui::Role::Button,
  enabled, label)` and `WidgetInfo::selected(egui::Role::RadioButton,
  enabled, selected, label)`. The guide's §4 snippet is wrong on this.
- **Painted glyphs go inside real buttons** with
  `egui::Atom::paint(size, |ui, args| ...)`. `args.rect` is where to
  paint, and `args.fallback_text_color` is the button's text color for its
  current state (so a glyph follows the hover color for free). A tuple
  `(atom, "label")` is `IntoAtoms`, so `Button::new((atom, label))` works.
- **Button text ignores `override_text_style`.** The default `ButtonStyle`
  resolves `TextStyle::Body` explicitly, and only `style.override_font_id`
  wins over it. To draw a button in the `Button` text style, set
  `ui.style_mut().override_font_id = Some(egui::TextStyle::Button.resolve(ui.style()))`
  inside a `ui.scope`.
- **Widget states:** `Widgets::style(response)` picks `active` for a
  widget that is pressed **or has keyboard focus**, `hovered` on hover,
  else `inactive`. A **focused `TextEdit`** draws its edge with
  `visuals.selection.stroke`; otherwise it uses its state's `bg_stroke`.
  Its fill is `visuals.text_edit_bg_color()`, and its hint text is drawn in
  `visuals.weak_text_color()`.
- **No round line caps in epaint 0.37** (`Stroke` has no cap setting).
  Round ends are faked by a filled circle of radius `width / 2` at each
  open end (step 3).
- `Margin` fields are `i8` (`Margin::same(i8)` is a `const fn`).
  `CornerRadius::same(u8)`. `Shadow { offset: [i8; 2], blur: u8, spread:
  u8, color }`.
- `egui::Spinner::new().size(f32).color(c).paint_at(ui: &Ui, rect)` paints
  without allocating and requests its own repaint.
- `ui.allocate_space(size) -> (Id, Rect)` allocates no `Response`, so
  AccessKit does not see it (the guide's "decorative glyph").
- `Context::set_theme`, `set_visuals_of(Theme::Dark, ..)`, `set_fonts`,
  and `all_styles_mut` all exist as the guide's §3 describes.
  `egui::Visuals::dark()` exists.

**Measured while planning** (WCAG script in the guide's §10; the numbers
go into the guide in the last step):
- **Soft fills** (the status color at 16% over `bg_chat`, rounded per
  channel): `success_soft #2f4440`, `warning_soft #484034`,
  `danger_soft #4b393d`, `info_soft #344351`. The status color on its own
  soft fill measures success 4.39, warning 4.75, danger 4.03, info 4.56,
  so **success and danger fail 4.5:1 as text**. Even 10% alpha leaves
  danger at 4.41. Decision: **text on a soft fill is `text`** (7.5–7.9:1
  on all four), and the **glyph** carries the status color (every one is
  ≥4.0:1 there, above the 3:1 non-text rule). Soft fills are used only on
  `bg_chat`.
- **Avatar colors**, each measured with `on_solid` (white) on it:
  `#c0392b` 5.44, `#b85a14` 4.66, `#8a6d00` 4.92, `#2e7d4f` 5.05,
  `#13756f` 5.52, `#2f6db5` 5.28, `#6a4fc9` 5.87, `#b03a7a` 5.63.
- **FNV-1a 32-bit** (offset basis `0x811c9dc5`, prime `0x0100_0193`) mod 8
  over UTF-8 bytes: `"Ana"` → 5, `"Bo"` → 6, `"Zoë"` → 4, `""` → 5.

**Inter, verified:** release `v4.1` from
`https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip`
(33.7 MB). Inside it, `extras/ttf/Inter-Regular.ttf` (411 640 bytes) and
`extras/ttf/Inter-SemiBold.ttf` (419 744 bytes), and `LICENSE.txt` (SIL
OFL 1.1). SHA-256:
- `Inter-4.1.zip`: `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`
- `Inter-Regular.ttf`: `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82`
- `Inter-SemiBold.ttf`: `78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3`
- `LICENSE.txt`: `262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a`

## Skills to load

`rust-idioms, testing-patterns`

## Files to touch (and nothing else)

Client side, the UI adapter only:
- `crates/adapter-ui-egui/assets/Inter-Regular.ttf` (new, binary, from the
  release).
- `crates/adapter-ui-egui/assets/Inter-SemiBold.ttf` (new, binary).
- `crates/adapter-ui-egui/assets/Inter-LICENSE.txt` (new: the release's
  `LICENSE.txt`, unchanged).
- `crates/adapter-ui-egui/src/theme.rs` (new).
- `crates/adapter-ui-egui/src/icon.rs` (new).
- `crates/adapter-ui-egui/src/widgets.rs` (new).
- `crates/adapter-ui-egui/src/model.rs`: add `avatar_slot` only.
- `crates/adapter-ui-egui/src/lib.rs`: the three `pub mod`s, the
  `avatar_slot` re-export, and one sentence in the crate doc.
- `crates/adapter-ui-egui/examples/styleguide.rs` (new).
- `docs/ui-styleguide.md` and `docs/architecture.md`: the last step.

No new external crate, no new workspace dependency, no `Cargo.toml` edit,
no port, no protocol message, no dependency edge. `Cargo.lock` must not
change.

**Must NOT be modified:**
- `crates/adapter-ui-egui/src/app.rs` and `handle.rs`. `ERROR_COLOR`,
  the `"\u{25cf}"` dot, and the rest of the §9 anti-patterns stay until
  steps 2 and 3. Do not "fix" them.
- `run` in `lib.rs` (no `theme::apply` call, no window size change).
- Every other crate, including `bin-client`.

## Steps

### 1. The font files

From a scratch directory (not the repo):

```bash
curl -sSL -o Inter-4.1.zip https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
sha256sum Inter-4.1.zip   # must match the hash above
unzip -q Inter-4.1.zip extras/ttf/Inter-Regular.ttf extras/ttf/Inter-SemiBold.ttf LICENSE.txt -d x
```

Check the three extracted hashes, then copy them to
`crates/adapter-ui-egui/assets/` as `Inter-Regular.ttf`,
`Inter-SemiBold.ttf`, and `Inter-LICENSE.txt`. If a hash differs, stop and
report it. Do not use another version.

### 2. `theme.rs`

Module doc: "The visual tokens and `apply`: the only place a color, size,
margin, or radius literal may appear (`docs/ui-styleguide.md` §2)."

**Palette.** `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct
Palette` with one `pub` `Color32` field per token in the guide's §2 table,
in that order and with those names (`bg_rail` … `danger_solid`, 23
fields), then `success_soft`, `warning_soft`, `danger_soft`, `info_soft`,
then `pub avatars: [Color32; 8]`. Each field gets a one-line doc with its
use. `impl Palette { pub const DARK: Palette = Palette { ... }; }` with
the guide's hex values via `Color32::from_rgb(0x1b, 0x1c, 0x21)`, the
soft values above, and the avatar values above in that order.

Also on `Palette`:

```rust
/// Every color token with its name, for the styleguide example. The array
/// length makes a new field a compile error here until it is listed.
pub const fn swatches(&self) -> [(&'static str, Color32); 27] { ... }

/// The color of a status: its glyph, its dot, its text on a plain surface.
pub const fn tone(&self, tone: Tone) -> Color32
// Neutral -> text_muted, Info -> info, Success -> success,
// Warning -> warning, Danger -> danger

/// A tinted background for a status (banners, badges). Only on `bg_chat`.
pub const fn tone_soft(&self, tone: Tone) -> Color32
// Neutral -> bg_input, Info -> info_soft, ... Danger -> danger_soft
```

`swatches` lists the 27 non-avatar fields (23 + 4 soft). If `const fn`
fights you on any of these, a plain `fn` is fine.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone { Neutral, Info, Success, Warning, Danger }
impl Tone { pub const ALL: [Tone; 5] = [...]; }
```

Doc `Tone` with the guide's §6 rule (chosen by what a state means).

```rust
/// The palette for this `Ui`. Dark only for now (§3); the parameter is
/// where a light palette would be chosen.
#[must_use]
pub fn palette(_ui: &egui::Ui) -> &'static Palette { &Palette::DARK }
```

**Constants** (all `pub const`, each with a one-line doc from the guide):
- `f32`: `SPACE_1 = 4.0` … `SPACE_6 = 32.0` (4, 8, 12, 16, 24, 32).
- `f32`: `CONTROL_HEIGHT = 32.0`, `AVATAR_MESSAGE = 40.0`,
  `AVATAR_MEMBER = 32.0`, `PRESENCE_DOT = 10.0`, `PRESENCE_RING = 3.0`,
  `SIDEBAR_WIDTH = 240.0`, `MEMBERS_WIDTH = 220.0`,
  `HEADER_HEIGHT = 48.0`, `COMPOSER_MIN_HEIGHT = 44.0`.
- `f32`: `ICON_SM = 16.0`, `ICON_MD = 20.0`, `ICON_LG = 32.0`,
  `BORDER_WIDTH = 1.0`, `FOCUS_WIDTH = 2.0`,
  `AVATAR_LETTER = 0.45` (the letter's size as a share of the diameter).
- `u8`: `RADIUS_SM = 4`, `RADIUS_MD = 8`, `RADIUS_LG = 12`.
- `SHADOW_FLOAT: egui::Shadow = Shadow { offset: [0, 4], blur: 16,
  spread: 0, color: Color32::from_black_alpha(102) }` (40% of 255).
- Text sizes, `f32`: `SIZE_HEADING = 24.0`, `SIZE_TITLE = 16.0`,
  `SIZE_BODY = 15.0`, `SIZE_AUTHOR = 15.0`, `SIZE_BUTTON = 14.0`,
  `SIZE_SMALL = 12.0`, `SIZE_CAPS = 12.0`, `SIZE_MONO = 14.0`.

**Margins:**

```rust
/// A uniform margin from a `SPACE_*` step (`Margin` takes `i8`).
#[must_use]
#[expect(clippy::cast_possible_truncation, reason = "SPACE_* steps are small whole numbers")]
pub fn margin(space: f32) -> egui::Margin { egui::Margin::same(space as i8) }
```

If clippy also asks for `cast_sign_loss`, it does not apply (`i8` is
signed); add whatever lint it actually names to the same `expect`.

**Text styles and families:**

```rust
const INTER_REGULAR: &[u8] = include_bytes!("../assets/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/Inter-SemiBold.ttf");

/// The semibold family (egui picks weight by family, §2 Type).
#[must_use] pub fn strong() -> egui::FontFamily { egui::FontFamily::Name("strong".into()) }
/// The room title and the now-playing title.
#[must_use] pub fn title() -> egui::TextStyle { egui::TextStyle::Name("title".into()) }
/// A message group's author line and member names.
#[must_use] pub fn author() -> egui::TextStyle { egui::TextStyle::Name("author".into()) }
/// Section and field labels (typed uppercase by the widget).
#[must_use] pub fn caps() -> egui::TextStyle { egui::TextStyle::Name("caps".into()) }

/// Inter regular in front of egui's default proportional fallbacks, and a
/// `strong` family with Inter SemiBold in front of the same fallbacks.
#[must_use]
pub fn fonts() -> egui::FontDefinitions {
    use std::sync::Arc;
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("Inter-Regular".to_owned(), Arc::new(FontData::from_static(INTER_REGULAR)));
    fonts.font_data.insert("Inter-SemiBold".to_owned(), Arc::new(FontData::from_static(INTER_SEMIBOLD)));
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let family = |first: &str| std::iter::once(first.to_owned()).chain(fallbacks.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, family("Inter-Regular"));
    fonts.families.insert(strong(), family("Inter-SemiBold"));
    fonts
}
```

The Monospace family stays egui's (`Hack`). Check that `egui::FontData`
and `egui::FontDefinitions` are the re-export paths (`eframe::egui::...`);
they are re-exported from epaint.

**`apply`:**

```rust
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
```

`text_styles() -> BTreeMap<TextStyle, FontId>` (private, or `pub` if the
example needs it; it should not): exactly these 8 entries:

| Key | `FontId::new(size, family)` |
|---|---|
| `Heading` | `SIZE_HEADING`, `strong()` |
| `title()` | `SIZE_TITLE`, `strong()` |
| `Body` | `SIZE_BODY`, `Proportional` |
| `author()` | `SIZE_AUTHOR`, `strong()` |
| `Button` | `SIZE_BUTTON`, `strong()` |
| `Small` | `SIZE_SMALL`, `Proportional` |
| `caps()` | `SIZE_CAPS`, `strong()` |
| `Monospace` | `SIZE_MONO`, `Monospace` |

`spacing(&mut egui::Spacing)` (private):
- `item_spacing = vec2(SPACE_2, SPACE_2)`
- `button_padding = vec2(SPACE_3, SPACE_1)`
- `interact_size.y = CONTROL_HEIGHT`
- `icon_spacing = SPACE_1`
- `window_margin = margin(SPACE_3)`, `menu_margin = margin(SPACE_2)`

`visuals(p: &Palette) -> egui::Visuals` (private): start from
`egui::Visuals::dark()` and set the guide's §3 table, plus these (the
table is silent on them):
- `weak_text_color = Some(p.text_muted)` (hint text and placeholders;
  `text_subtle` fails on `bg_input`).
- `code_bg_color = p.bg_input`, `window_stroke = Stroke::NONE`,
  `window_shadow = popup_shadow = SHADOW_FLOAT`.
- `selection.bg_fill = p.accent_solid.gamma_multiply(0.5)`,
  `selection.stroke = Stroke::new(BORDER_WIDTH, p.accent)` (the focused
  field edge).
- `widgets.noninteractive`: `fg_stroke` color `p.text`, `bg_stroke =
  Stroke::new(BORDER_WIDTH, p.rule)` (separators).
- `widgets.inactive`: `bg_fill = weak_bg_fill = p.bg_input`, `bg_stroke =
  Stroke::new(BORDER_WIDTH, p.border_control)`, `fg_stroke` color
  `p.text`.
- `widgets.hovered`: `bg_fill = weak_bg_fill = p.bg_selected`, `bg_stroke
  = Stroke::new(BORDER_WIDTH, p.border_control)`, `fg_stroke` color
  `p.text_strong`.
- `widgets.active` (pressed **or focused**): `bg_fill = weak_bg_fill =
  p.bg_selected`, `bg_stroke = Stroke::new(FOCUS_WIDTH, p.accent)` (the
  focus outline, §8), `fg_stroke` color `p.text_strong`.
- `widgets.open`: same as `hovered`.
- For all five: `corner_radius = CornerRadius::same(RADIUS_MD)`,
  `expansion = 0.0`.
- `window_corner_radius = menu_corner_radius = CornerRadius::same(RADIUS_MD)`.
- Keep `fg_stroke` widths as egui has them; set only the color.

### 3. `icon.rs`

Module doc: the guide's §4 rules in two lines (painted on a 24 grid, one
color, never a Unicode character).

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph { Play, Pause, Copy, Check, Send, Leave, File, Users,
                 Crown, Warning, Close, Offline, ChevronDown, ChevronRight }
impl Glyph { pub const ALL: [Glyph; 14] = [ /* in this order */ ]; }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize { Sm, Md, Lg }
impl IconSize {
    pub const ALL: [IconSize; 3] = [Sm, Md, Lg];
    #[must_use] pub const fn points(self) -> f32 { /* theme::ICON_SM / ICON_MD / ICON_LG */ }
}
```

`Share`, `Stop`, and `Monitor` are **not** added: they are item 8's
(guide §4 marks them planned), and arrive with the screens that use them.

Public functions:

```rust
/// Paints `glyph` into `rect` (square) in `color`.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, glyph: Glyph, color: egui::Color32)

/// A decorative glyph beside its own label: allocates space, no Response,
/// so AccessKit ignores it (§4 Accessibility).
pub fn glyph(ui: &mut egui::Ui, glyph: Glyph, size: IconSize, color: egui::Color32) {
    let (_, rect) = ui.allocate_space(egui::Vec2::splat(size.points()));
    paint(ui.painter(), rect, glyph, color);
}

/// A glyph as a button atom, painted in the button's current text color.
#[must_use]
pub fn atom(glyph: Glyph, size: IconSize) -> egui::Atom<'static> {
    egui::Atom::paint(egui::Vec2::splat(size.points()), move |ui, args| {
        paint(ui.painter(), args.rect, glyph, args.fallback_text_color);
    })
}
```

Inside `paint`: a private `Pen { painter, rect, s, color }` where
`s = rect.width() / 24.0`, with:
- `p(x, y) -> Pos2` = `rect.min + vec2(x, y) * s` (grid → screen).
- `stroke() -> Stroke` = `Stroke::new(2.0 * s, color)`.
- `line(&[(f32, f32)])`: an open polyline (`painter.line(points, stroke)`)
  plus `circle_filled(end, s, color)` at **both ends** (round caps; the
  radius is half the 2·s stroke).
- `closed(&[(f32, f32)])`: `Shape::closed_line(points, stroke)` (no caps
  needed).
- `fill(&[(f32, f32)])`: `Shape::convex_polygon(points, color,
  Stroke::NONE)`.
- `dot(x, y, r)`: `circle_filled(p(x, y), r * s, color)`.
- `ring(x, y, r)`: `circle_stroke(p(x, y), r * s, stroke)`.
- `arc(cx, cy, r, from_deg, to_deg)`: an open polyline of 13 points along
  the circle (screen coordinates: y grows down, so the top of a circle is
  −90°), with the same round caps.

The literals `2.0` and `24.0` here are glyph geometry, not theme tokens:
name them `const GRID: f32 = 24.0;` and `const STROKE: f32 = 2.0;` at the
top of `icon.rs` with a doc line saying so. Grid coordinates below are
geometry too.

Geometry (24 grid; "line" = open with round caps):

| Glyph | Shapes |
|---|---|
| `Play` | fill (8,5) (19,12) (8,19) |
| `Pause` | fill (6,5) (10,5) (10,19) (6,19); fill (14,5) (18,5) (18,19) (14,19) |
| `Copy` | closed (9,9) (20,9) (20,20) (9,20); line (15,5) (4,5) (4,15) |
| `Check` | line (5,12.5) (10,17.5) (19,7) |
| `Send` | closed (4,4) (21,12) (4,20) (7,12); line (7,12) (13,12) |
| `Leave` | line (10,4) (4,4) (4,20) (10,20); line (10,12) (20,12); line (16,8) (20,12) (16,16) |
| `File` | closed (6,3) (14,3) (19,8) (19,21) (6,21); line (14,3) (14,8) (19,8) |
| `Users` | ring (9,8,3.5); arc (9,21,6.5,−180,0); ring (17,9,2.5); arc (17,21,4.5,−90,0) |
| `Crown` | closed (3,18) (3,7) (8,12) (12,5) (16,12) (21,7) (21,18); line (3,21) (21,21) |
| `Warning` | closed (12,3) (22,20) (2,20); line (12,9) (12,13); dot (12,16.5,1.25) |
| `Close` | line (6,6) (18,18); line (18,6) (6,18) |
| `Offline` | arc (12,19,4,−135,−45); arc (12,19,8,−135,−45); arc (12,19,12,−135,−45); dot (12,19,1.5); line (3,3) (21,21) |
| `ChevronDown` | line (6,9) (12,15) (18,9) |
| `ChevronRight` | line (9,6) (15,12) (9,18) |

The table is a starting point: adjust a coordinate if a glyph reads
badly in the example at `Sm`, but stay on the grid, keep one color, and
keep outlines (only `Play` and `Pause` are filled).

`paint` is a `match glyph { ... }`; no wildcard arm, so a new variant is
a compile error until it is drawn.

### 4. `model.rs`: `avatar_slot`

Add next to the other pure helpers, with this doctest (it runs: the item
is reachable as `adapter_ui_egui::avatar_slot`):

```rust
/// Which of the 8 avatar colors a display name gets: FNV-1a (32-bit) over
/// its UTF-8 bytes, modulo 8. Stable across runs and Rust releases (not
/// `DefaultHasher`), and keyed on the name, not the member id, so a person
/// keeps their color from one room to the next.
///
/// ```
/// use adapter_ui_egui::avatar_slot;
///
/// assert_eq!(avatar_slot("Ana"), 5);
/// assert_eq!(avatar_slot("Bo"), 6);
/// assert_eq!(avatar_slot("Zoë"), 4);
/// assert_eq!(avatar_slot(""), 5);
/// ```
#[must_use]
pub fn avatar_slot(name: &str) -> usize {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    // 8 divides 256, so the low byte mod 8 is the hash mod 8: no cast.
    usize::from(hash.to_le_bytes()[0] % 8)
}
```

### 5. `widgets.rs`

Module doc: "Components that encode a rule (`docs/ui-styleguide.md` §5).
Each reads the palette from the `Ui` and returns its `Response`." No
color, size, margin, or radius literal here: everything comes from
`theme`. `Color32::TRANSPARENT` is allowed (it is not a color choice).

Shared private helper, used by all four text buttons:

```rust
struct Look { fill: [Color32; 3], text: [Color32; 3], edge: Option<[Stroke; 3]> }
// index 0 = inactive, 1 = hovered, 2 = active

fn styled_button(ui: &mut Ui, look: &Look, glyph: Option<Glyph>, label: &str) -> Response {
    ui.scope(|ui| {
        let style = ui.style_mut();
        style.override_font_id = Some(egui::TextStyle::Button.resolve(style));
        let widgets = &mut style.visuals.widgets;
        for (i, w) in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active].into_iter().enumerate() {
            w.weak_bg_fill = look.fill[i];
            w.bg_fill = look.fill[i];
            w.fg_stroke.color = look.text[i];
            if let Some(edge) = look.edge { w.bg_stroke = edge[i]; }
        }
        let button = match glyph {
            Some(glyph) => egui::Button::new((icon::atom(glyph, IconSize::Sm), label)),
            None => egui::Button::new(label),
        };
        ui.add(button)
    }).inner
}
```

When `edge` is `None`, the theme's strokes stay, so `active` keeps the
2px `accent` focus outline on every button.

Public API (all `pub fn`). Put `#[must_use]` only on the five text
buttons, the two icon buttons, and `segmented`: callers often ignore the
response of a decorative widget.

| Function | Look (inactive → hovered → active) |
|---|---|
| `primary_button(ui, glyph: Option<Glyph>, label: &str) -> Response` | fill `accent_solid` → `accent_solid_hover` → `accent_solid_active`; text `on_solid` ×3 |
| `secondary_button(ui, glyph, label)` | fill `bg_input` → `bg_selected` → `bg_selected`; text `text` → `text_strong` → `text_strong` |
| `ghost_button(ui, glyph, label)` | fill `TRANSPARENT` → `bg_hover` → `bg_selected`; text `text_muted` → `text` → `text`; edge `Stroke::NONE` → `Stroke::NONE` → theme's active stroke (`FOCUS_WIDTH`, `accent`) |
| `danger_button(ui, glyph, label)` | fill `TRANSPARENT` → `danger_solid` → `danger_solid`; text `danger` → `on_solid` → `on_solid`; edge `BORDER_WIDTH` `danger` → `BORDER_WIDTH` `danger_solid` → `FOCUS_WIDTH` `accent` |

`busy_button(ui, label: &str) -> Response`: the primary look, disabled,
with a spinner where the glyph goes. The control that started a request
(§5 Buttons). Build it as `styled_button`'s body with
`egui::Atom::paint(Vec2::splat(ICON_SM), |ui, args| Spinner::new()
.size(args.rect.height()).color(args.fallback_text_color).paint_at(ui,
args.rect))` as the first atom, and add it with
`ui.add_enabled(false, button)`. Factor `styled_button` so it takes the
leading atom (`Option<Atom<'static>>`) and an `enabled: bool` rather than
copying it.

`icon_button(ui, glyph: Glyph, label: &str) -> Response`: the ghost look
(text `text_muted` → `text` → `text`, so the glyph follows), the glyph at
`IconSize::Sm` as the button's only atom, and `.min_size(Vec2::splat(
CONTROL_HEIGHT))`. Set `ui.spacing_mut().button_padding =
vec2(SPACE_2, SPACE_2)` in the scope so it is 32×32 (8 + 16 + 8). Then:

```rust
let enabled = ui.is_enabled();
let response = /* the scoped button */;
response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
response.on_hover_text(label)
```

`danger_icon_button(ui, glyph, label) -> Response`: the same, with text
`text_muted` → `danger` → `danger` (Leave, §5 Buttons).

`#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum FieldKind { Text,
Mono, Secret }`.

`field(ui, label: &str, text: &mut String, kind: FieldKind, error:
Option<&str>) -> Response` (the `TextEdit`'s response):
- `ui.vertical`, with `item_spacing.y = SPACE_1` inside it.
- The label: `RichText::new(label.to_uppercase()).text_style(theme::caps()).color(p.text_muted)`.
- `TextEdit::singleline(text)`, `.font(TextStyle::Monospace)` for `Mono`
  else `TextStyle::Body`, `.password(kind == FieldKind::Secret)`,
  `.desired_width(f32::INFINITY)`, `.min_size(vec2(0.0, CONTROL_HEIGHT))`.
  Fill, edge, focus edge, and hint color all come from `apply`.
- If `error` is `Some`, a `Small` label in `p.danger` under it.

`segmented<T: Copy + PartialEq>(ui, value: &mut T, options: &[(T, &str)])
-> Response`:
- A `Frame::new().fill(p.bg_input).corner_radius(RADIUS_MD).inner_margin(margin(SPACE_1))`
  holding a `ui.horizontal` with `item_spacing.x = SPACE_1`.
- Each segment is a button `styled_button`-style in a scope:
  `interact_size.y = CONTROL_HEIGHT - 2.0 * SPACE_1` (so the track is 32
  tall), equal width `(available_width - SPACE_1 * (n - 1)) / n` computed
  **before** the horizontal layout, via `.min_size`. Selected: fill
  `bg_selected` ×3, text `text_strong` ×3. Not selected: fill
  `TRANSPARENT` → `bg_hover` → `bg_selected`, text `text_muted` → `text`
  → `text`.
- Each segment: `widget_info(|| WidgetInfo::selected(Role::RadioButton,
  enabled, selected, label))`. A click on an unselected segment sets
  `*value`.
- Return the frame's response; call `mark_changed()` on it when `*value`
  changed this frame.
- `options.len() as f32` needs `#[expect(clippy::cast_precision_loss,
  reason = "two or three options")]`.

`avatar(ui, name: &str, diameter: f32) -> Response`:
`allocate_exact_size(Vec2::splat(diameter), Sense::hover())`, a
`circle_filled` in `p.avatars[avatar_slot(name)]`, and the first `char`
of `name` uppercased (`chars().next()` then `to_uppercase()`, which can
be more than one char: collect it to a `String`) centered with
`painter.text(center, Align2::CENTER_CENTER, letter,
FontId::new(diameter * AVATAR_LETTER, theme::strong()), p.on_solid)`. An
empty name draws no letter.

`#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Presence {
Connected, Disconnected }`.

`presence_dot(ui: &Ui, avatar: Rect, presence: Presence, surface:
Color32)`: paints only, returns nothing (it decorates the avatar's
response; document this as the one exception). The dot sits on the
circle's lower-right edge: center = `avatar.center() + Vec2::splat(r *
std::f32::consts::FRAC_1_SQRT_2)` where `r = avatar.width() / 2.0`. Draw a `circle_filled` of radius
`PRESENCE_DOT / 2.0 + PRESENCE_RING` in `surface` (the cut-out), then:
- `Connected`: `circle_filled(PRESENCE_DOT / 2.0, p.success)`.
- `Disconnected`: `circle_stroke(PRESENCE_DOT / 2.0 - BORDER_WIDTH,
  Stroke::new(2.0 * BORDER_WIDTH, p.text_subtle))` (hollow).

`badge(ui, tone: Tone, glyph: Option<Glyph>, label: &str) -> Response`:
`Frame::new().fill(p.tone_soft(tone)).corner_radius(RADIUS_SM)
.inner_margin(margin(SPACE_1))`. Inside, `ui.horizontal` with
`item_spacing.x = SPACE_1`: the glyph at `Sm` in `p.tone(tone)` (via
`icon::glyph`), then the label in `Small` and `p.text` (see the
measurements in Context; `Neutral` uses `p.text_muted` for both).

`section_label(ui, text: &str) -> Response`: one label,
`text.to_uppercase()`, `caps()`, `p.text_muted`.

`banner(ui, tone: Tone, glyph: Glyph, text: &str) -> Response`: full
width (`ui.set_width(ui.available_width())` inside the frame), fill
`tone_soft`, `RADIUS_MD`, `margin(SPACE_3)`; the glyph at `Md` in
`p.tone(tone)`, then the text in `Body` and `p.text`, wrapping.

`toast(ui, tone: Tone, glyph: Glyph, text: &str) -> Response` (the
**Close button's** response, so `toast(..).clicked()` dismisses it):
`Frame::new().fill(p.bg_floating).corner_radius(RADIUS_MD)
.inner_margin(margin(SPACE_3)).shadow(SHADOW_FLOAT)`; glyph `Md` in
`p.tone(tone)`, the text in `Body` `p.text`, then `icon_button(ui,
Glyph::Close, "Dismiss")`. The 5-second timeout and where it floats are
step 3's; this draws it inline wherever it is called.

`empty_state(ui, glyph: Glyph, size: IconSize, title: &str, line: &str,
action: impl FnOnce(&mut Ui)) -> Response`: `ui.vertical_centered` (its
response): the glyph in `p.text_subtle`, `SPACE_2`, the title in
`author()` `p.text_strong`, the line in `Body` `p.text_muted`, then
`action(ui)`. Callers with no action pass `|_| {}`.

Not in this plan: `message_group` (step 3).

### 6. `lib.rs`

- `pub mod icon; pub mod theme; pub mod widgets;` (alphabetical, with the
  existing private mods).
- Add `avatar_slot` to the `pub use model::{...}` list.
- Add one sentence to the crate doc: "Its look is `theme`, `icon`, and
  `widgets`, per `docs/ui-styleguide.md`; `examples/styleguide.rs` draws
  them all."

### 7. `examples/styleguide.rs`

`cargo run -p adapter-ui-egui --example styleguide`. Doc comment at the
top: what it is and the guide's rule that anything added to `theme.rs`,
`icon.rs`, or `widgets.rs` is added here.

```rust
use adapter_ui_egui::{icon, theme, widgets};
use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cowatcher styleguide")
            .with_inner_size([1000.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native("Cowatcher styleguide", options, Box::new(|cc| {
        theme::apply(&cc.egui_ctx);
        Ok(Box::new(Styleguide::default()))
    }))
}
```

Check `run_native`'s exact closure signature in
`eframe-0.37.0/src/lib.rs` (`AppCreator`); mirror how `lib.rs`'s
`run_native_ext` closure is written. The window size literals are fine
here: the example is not the window.

`Styleguide` holds the interactive state: three field strings, a
`segmented` value (a small local `enum Mode { Create, Join }`), and a
`bool` for "show field errors". `impl eframe::App` with `fn ui(&mut self,
ui: &mut egui::Ui, _: &mut eframe::Frame)` like `app.rs`: a
`CentralPanel` with a `ScrollArea::vertical()`, sections in this order,
each introduced by `widgets::section_label`:
1. **Palette:** every `Palette::DARK.swatches()` entry: a 40×24 filled
   rect (`allocate_exact_size` + `rect_filled`), the name, and the hex
   as `format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())` (not
   `to_hex()`, which may sit behind an ecolor feature). Then the 8
   `avatars` the same way.
2. **Surfaces:** the three-surface rule: four `Frame`s side by side
   filled `bg_rail`, `bg_sidebar`, `bg_chat`, `bg_floating`, each holding
   its token name in `text`.
3. **Type:** one line per text style (the 8 from step 2) naming itself,
   e.g. `"Body, 15: The quick brown fox"`, plus a line with an emoji
   ("Emoji fallback: 🍿 👋 🎬") to check the system-font fallback.
4. **Spacing:** for each `SPACE_*`, a bar of that width.
5. **Radius:** three 64×40 rects with `RADIUS_SM/MD/LG`.
6. **Glyphs:** a grid: one row per `IconSize::ALL`, one column per
   `Glyph::ALL`, drawn with `icon::glyph` in `text`; a header row with
   `format!("{glyph:?}")`. Then one row of `Glyph::ALL` at `Md` in each
   `Tone`'s color.
7. **Buttons:** for each of primary, secondary, ghost, danger: plain,
   with a glyph (`File`), and disabled (`ui.add_enabled_ui(false, ..)`).
   Then `busy_button("Connecting…")`, `icon_button(Copy, "Copy room
   code")`, `icon_button(Play, "Play")`, `danger_icon_button(Leave,
   "Leave the room")`.
8. **Fields:** `field` "Your name" (Text), "Server" (Mono), "Passphrase"
   (Secret), each with an error when the "show field errors" checkbox is
   on (the checkbox is the example's own control, plain egui).
9. **Segmented:** the `Mode` toggle and a label showing its value.
10. **Avatars and presence:** names "Ana", "Bo", "Cy", "Dee", "Eli",
    "Fay", "Gus", "Hal" at `AVATAR_MESSAGE` and `AVATAR_MEMBER`; then
    connected/disconnected dots on `AVATAR_MEMBER` avatars, once on a
    `bg_sidebar` frame and once on `bg_chat`, passing that surface color.
11. **Badges:** every `Tone::ALL`, with the §6 labels ("Your copy
    matches" Success + `Check`, "Doesn't match — your player is paused"
    Warning + `Warning`, "Checking your file…" Info, no glyph, a Neutral
    one, a Danger one).
12. **Banners:** one per tone (Warning: "Connection lost — the room is
    paused until you're back", with `Offline`).
13. **Toasts:** a Warning one ("Not connected; that wasn't sent",
    `Offline`) and a Danger one ("The server refused: …", `Warning`).
    Clicking Close may do nothing in the example.
14. **Empty states:** `Lg` `Send` "No messages yet" / "Say hi — the room
    code is in the sidebar." with no action; `Md` `File` "Nothing playing"
    with a `primary_button(None, "Share a file")` action.

Wrap each section's body so it sits on `bg_chat` (the `CentralPanel`
default after `apply`). Use `ui.add_space(theme::SPACE_5)` between
sections. Every number in the example that is a gap, size, or radius
comes from `theme`, except the swatch and radius-demo rect sizes
(document them as example-only constants at the top of the file).

### 8. Docs

`docs/ui-styleguide.md`:
- §2 Color, the soft-fill paragraph: replace "The status color stays
  readable on its own soft fill, so banners and badges need no separate
  text color. Add them to the contrast table when they are first used."
  with the measured values (Context above) and the rule: text on a soft
  fill is `text`; the glyph carries the status color; soft fills only on
  `bg_chat`. Add the four soft tokens as table rows (value, use, "text on
  it: 7.5–7.9:1; status glyph ≥4.0:1").
- §2, after the avatar sentence in §5 Avatars: list the 8 avatar colors
  with their measured white-on ratios (Context above).
- §2 Type, the "Fallbacks" bullet: egui 0.37 bundles no emoji font by
  default; Inter goes in front of egui's default proportional list, and
  emoji come from eframe's system-font fallback (`system_fonts`,
  `system_font_fallback`). Say what you saw in the example's emoji line.
- §4 Accessibility: `WidgetType::Button` → `egui::Role::Button`.
- §5 Components: add `busy_button` and `danger_icon_button` to the
  `widgets.rs` list and the Buttons table, and note that `presence_dot`
  paints onto the avatar's rect and returns nothing.
- §11: "**Step 1 done (plan 022).**" in place of "**Not started.**",
  keeping the rest.

`docs/architecture.md`, Crate layout table, the `adapter-ui-egui` row's
status: append "; theme, glyphs, and widgets per
`docs/ui-styleguide.md` (plan 022), not yet used by the screens".

## Acceptance checks

- `scripts/check.sh` passes (it compiles the example via `clippy
  --all-targets` and builds it in `cargo test`).
- `cargo test -p adapter-ui-egui --doc avatar_slot` runs and passes the
  new doctest.
- `scripts/check-windows.sh` passes (the `include_bytes!` paths and
  fonts must work on the Windows target too).
- `git status` shows only the files listed above. `git diff --quiet --
  Cargo.lock crates/adapter-ui-egui/src/app.rs crates/adapter-ui-egui/src/handle.rs`
  succeeds.
- `sha256sum crates/adapter-ui-egui/assets/*` matches the three hashes
  in Context (the license file's name differs; its content hash is the
  `LICENSE.txt` one).
- Literal check: `grep -nE 'Color32::from_rgb|from_black_alpha|Margin::same\(|CornerRadius::same\(' crates/adapter-ui-egui/src/widgets.rs crates/adapter-ui-egui/src/icon.rs`
  prints nothing.
- `cargo run -p adapter-ui-egui --example styleguide` opens a window
  with all 14 sections. The implementer only needs it to start without a
  panic (close it after a few seconds, or run it under `timeout 5`);
  the look is checked by the verifier with screenshots.

## Out of scope

- Any change to `app.rs`, the setup or room screens, `run`, the window
  size, or `ERROR_COLOR` (steps 2 and 3).
- Calling `theme::apply` from `run`.
- `message_group`, message grouping, the composer countdown, the
  status-to-tone mapping, system rows, toast timing and placement (step
  3).
- The `Share`, `Stop`, and `Monitor` glyphs (step 4).
- A light palette, egui's `monochrome_emoji_fonts` feature, any
  `egui_extras`/SVG loader, any new dependency.

## Risks / notes for the implementer

- **A glyph looks off.** Adjust its coordinates in the table; do not
  switch to a Unicode character or an emoji font, and do not add an SVG
  loader.
- **The emoji line in the example shows boxes.** Do not add a dependency
  or a feature to fix it. Record it in the §2 Type note (step 8) and
  report it; the verifier decides.
- **`icon_button`'s accessible label.** `Button` registers its own
  (empty) widget info first; calling `response.widget_info` afterwards is
  what sets the label. If clippy or the compiler complain about
  `on_hover_text` consuming the response, call `widget_info` first, as in
  the sketch.
- **Button text in the wrong font.** If buttons render in `Body`, the
  `override_font_id` was set outside the scope or after the `Button` was
  built. It must be set on the scoped `ui.style_mut()` before `ui.add`.
- **The theme leaking.** Every visuals or spacing change in `widgets.rs`
  happens inside `ui.scope`. Never call `ui.style_mut()` or
  `ui.spacing_mut()` on the caller's `ui` outside a scope.
- **`segmented` widths.** Compute the segment width from
  `ui.available_width()` before entering `ui.horizontal`, or the first
  segment eats the row.
- **`swatches` length.** If the array length is off, the compiler says
  so; fix the list, not the length check.
- **Dead code warnings.** `theme`, `icon`, and `widgets` are `pub`, so
  unused items in them don't warn. A private helper only the example
  would use is a sign it belongs in the example.
- **Do not wire `apply` into `run`** even though it seems natural: the
  window's current colors (`ERROR_COLOR`) were not measured against the
  new surfaces. Step 2 does both together.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 2 round-trips. The first
  run used about 108k tokens, 21 tool uses and 4 minutes. The follow-up
  used about 114k tokens cumulative, 4 tool uses and 1 minute.
- **Verification (Opus):** read the whole diff against steps 1–8.
  - Only the listed files changed. `app.rs`, `handle.rs`, `run` and
    `Cargo.lock` are untouched.
  - The only new `#[expect]`s are the two the plan asked for
    (`cast_possible_truncation` in `margin`, `cast_precision_loss` in
    `segmented`).
- **Visual check:** a temporary copy of the example scrolled the page
  and saved each view with `Context::request_screenshot`, 7 pages at
  1000×800, scale 1. The copy was deleted afterwards. Contrast was
  measured from the pixels: each region's most common color as the
  fill, and the farthest pixel from it as the ink.
  - **Matches the guide:**
    - Primary label 5.82:1, secondary 8.62, ghost 6.56, danger 5.15.
    - Field caps label 6.56, field error 5.15, field edge 3.64.
    - Segmented: selected 9.46, unselected 5.58.
    - Text on a soft fill 7.48–7.92. Status glyphs on a soft fill:
      success 4.39, danger 4.03, warning 4.75.
  - **Emoji line:** 🍿 👋 🎬 render in color through the system-font
    fallback (Linux, GNOME, Wayland). Windows is not checked.
  - **Glyphs:** all 14 read at Md and Lg. `Crown` and `Offline` were
    muddy at Sm and were fixed in round 2 (below).
- **Round 2 (verifier-found; the plan or the first run got these wrong):**
  - **Primary and busy buttons had a grey ring.** With `edge: None` they
    kept the theme's `border_control` stroke. Now the edge is none,
    with the focus stroke when active. Secondary keeps its edge on
    purpose: `bg_input` alone is 1.2:1 on `bg_chat`. The guide's table
    now says so.
  - **Segments were each outlined.** Now no edge, and the focus stroke
    when active.
  - **The `busy_button` label was 3.66:1** because of egui's disabled
    fade. It now sets `disabled_alpha = 1.0` in its own scope and
    measures 5.82:1. Other disabled buttons keep the fade (2.82–3.66,
    which WCAG exempts).
  - **Badges were 40 px tall.**
    - The first attempt set `interact_size.y` inside `ui.horizontal`,
      which is too late. The verifier moved it before the row by hand
      (a one-line move), and the badges are now 24 px.
  - **`Crown`:** the body's bottom moved from y=18 to y=16.5.
  - **`Offline`:** two arcs (r 5.5 and 11) instead of three.
  - **Docs:** a `danger_icon_button` row in the Buttons table, the
    Fallbacks bullet records the emoji result, and two long lines are
    rewrapped.
- **Deviations, accepted:**
  - **`swatches` is `[_; 28]`, not 27.** The guide's §2 table has 24
    base tokens, not 23, so the plan miscounted.
  - **`styled_button` also styles `noninteractive`.** Without it a
    disabled button shows egui's grey look.
  - **The segment width subtracts the track's inner margin.** Without
    it the last segment overflows.
  - **The example is split into helper fns** for `too_many_lines`, and
    uses `CentralPanel::show`, since `show_inside` is deprecated in 0.37.
- **Not a defect:** the spinner sometimes shows as a dot. egui's arc
  length is 240°·sin(t), so some frames catch it near zero.
- **Checks (re-run here after round 2):**
  - `scripts/check.sh` passes 4/4, with 435 tests.
  - `scripts/check-windows.sh` passes clippy, build and dlls.
  - The `avatar_slot` doctest passes.
  - The asset hashes match.
  - The literal grep prints nothing.
  - The protected files are unchanged.
- **Lesson for plans:** a plan that specifies widget looks should give
  every stroke, not "the theme's stays". Two of the round-2 defects
  (the rings and the outlined segments) came from `edge: None`
  inheriting the field edge.
