# UI style guide

The visual contract for the Cowatcher window (`adapter-ui-egui`). Read this
before changing anything under `crates/adapter-ui-egui/src/`.

Three artifacts, kept in step:

| Artifact | Role |
|---|---|
| This document | The rules and the reasoning behind them |
| `crates/adapter-ui-egui/src/theme.rs` | The tokens (palette, type, spacing, radius) and `theme::apply(ctx)`, the single source of visual truth |
| `cargo run -p adapter-ui-egui --example styleguide` | Every token, glyph, and component drawn live, in every state, from fake data |

A written guide drifts the moment someone edits a color without reading it,
so the live example is how the rules are enforced. It draws from the same
`theme` and components the window uses. `cargo clippy --all-targets` (part
of `scripts/check.sh`) compiles it, so a renamed token or a removed
component breaks the build instead of failing silently. **Anything you add
to `theme.rs`, `icon.rs`, or `widgets.rs` belongs in that example too.**

egui is immediate mode, with no CSS and no stylesheet, so this guide is not
about selectors. The equivalent of "no raw literal outside the token block"
is: **no `Color32`, font size, margin, or radius literal outside
`theme.rs`.**

---

## 1. Visual direction

**A chat app with a shared screen.** The window looks and behaves like a
modern dark chat client of the Discord kind:
- Layered charcoal surfaces.
- A sidebar on the left, the conversation in the middle, and who's here on
  the right.
- Round avatars with presence dots.
- Messages grouped under one author header.
- A pill-shaped composer pinned to the bottom.

The video itself plays in mpv's own window, so this window never competes
with a picture. Its job is to be the place where the two of you are.

This matches where the product is heading (Roadmap item 8: **chat-first
rooms**). You open a room and talk, and a file is shared into it later. The
chat is the main surface. Playback is a card in the sidebar, not the page.

**Inspired by, not a copy of.** We borrow the layout, the density, and the
dark layered feel. We do not use Discord's brand:
- not its blurple (`#5865F2`)
- not its typeface (gg sans, which is proprietary)
- not its logo or icon artwork
- not its wording ("server", "channel", "Nitro")

Our accent is our own violet (see §2), our font is Inter, and our glyphs are
drawn by hand (§4).

### The three-surface rule

Discord-style UIs get their depth from **background layers, not borders or
shadows**. Each layer is a step lighter than the one behind it. This is
the most important convention in this document:

| Layer | Token | Where |
|---|---|---|
| Deepest | `bg_rail` | Window chrome, the user panel at the sidebar's foot, the setup screen's backdrop |
| Middle | `bg_sidebar` | Left sidebar, right member list |
| Front | `bg_chat` | The conversation, the header bar above it, the setup card |
| Floating | `bg_floating` | Tooltips, menus, toasts (the only things with a shadow) |

A panel shows that it is separate by sitting on a different layer, never
by a drawn outline. If two neighbors need a line between them, they are on
the same layer and one of them should move.

---

## 2. Tokens

Every color, size, and space comes from `theme.rs`. Two hard rules:

1. **No raw literal outside `theme.rs`.** Write
   `ui.add_space(theme::SPACE_3)`, never `ui.add_space(12.0)`. Write
   `palette.danger`, never `Color32::from_rgb(220, 70, 70)`. If the scale
   doesn't have the value you need, use a different step. Don't add a new
   literal.
2. **One palette, read through a struct.** Colors live in
   `pub struct Palette` with `pub const DARK: Palette`. Components take
   `&Palette`, or read it from `theme::palette(ui)`, never the constants
   directly. That way a light palette, if one ever comes (§3), is a second
   `const` and no component changes.

### Color

Contrast is measured against the surfaces each token is allowed on (WCAG
relative luminance; the script is in §10):

| Token | Value | Use | Contrast |
|---|---|---|---|
| `bg_rail` | `#1b1c21` | Deepest layer | — |
| `bg_sidebar` | `#232429` | Sidebars | — |
| `bg_chat` | `#2b2d33` | Conversation, header, cards | — |
| `bg_floating` | `#141519` | Tooltips, menus, toasts | — |
| `bg_input` | `#36383f` | Text fields, the composer | — |
| `bg_hover` | `#33353b` | A hovered row (message, member) | — |
| `bg_selected` | `#3d3f47` | A pressed or selected row | — |
| `text_strong` | `#f2f3f5` | Names, headings, the room title | 12.4:1 on chat |
| `text` | `#dbdde3` | Message bodies, UI body | 10.1:1 on chat, 8.6:1 on input |
| `text_muted` | `#b0b3bb` | Secondary text, section labels, placeholders | 6.6:1 on chat, 5.6:1 on input, 5.0:1 on selected |
| `text_subtle` | `#9a9da6` | Times, hints, a disconnected member's name | 5.1:1 on chat, 5.7:1 on sidebar |
| `border_control` | `#80838d` | The 1px edge of text fields and outlined buttons | 3.6:1 on chat, 4.1:1 on sidebar |
| `rule` | `#3b3d44` | Decorative dividers (rare; see the three-surface rule) | — |
| `accent` | `#aea8ff` | Links, the focus ring, the selected toggle's text | 6.5:1 on chat, 5.5:1 on input |
| `accent_solid` | `#5b4ee0` | Primary button fill | white on it: 5.8:1 |
| `accent_solid_hover` | `#6a5ef0` | Primary button, hovered | white on it: 4.7:1 |
| `accent_solid_active` | `#4c40cf` | Primary button, pressed | white on it: 7.1:1 |
| `on_solid` | `#ffffff` | Text and glyphs on any `*_solid` fill | — |
| `success` | `#45bd87` | Online, matches, connected | 5.8:1 on chat, 5.0:1 on input |
| `success_solid` | `#1f7f52` | A confirming fill (rare) | white on it: 5.0:1 |
| `info` | `#62b6ec` | In progress, informational | 6.2:1 on chat |
| `warning` | `#e3a63b` | Needs attention, nothing broken; the host crown | 6.4:1 on chat |
| `danger` | `#f27b73` | Failed, refused, destructive | 5.1:1 on chat, 5.8:1 on sidebar |
| `danger_solid` | `#c93a36` | A destructive button, hovered | white on it: 5.1:1 |

**Every text token meets WCAG AA (≥4.5:1) on each surface listed for it,
and `border_control` meets the 3:1 non-text rule on every surface a field
sits on.** The numbers are measured, not assumed. If you change a color,
re-measure it rather than judging by eye.

Where the measured numbers forbid things:
- `text_subtle` is 4.3:1 on `bg_input`, so **placeholders use
  `text_muted`, not `text_subtle`**.
- `danger` is 4.4:1 on `bg_input`, so an error message goes **under** the
  field, on the panel's surface, never inside it.
- Nothing but `text_strong`, `text`, and `text_muted` goes on
  `bg_selected`.

A Discord-style field is a fill with no edge. Here, fields also get a 1px
`border_control` edge. The fill alone is 1.2:1 against `bg_chat`, which
fails the 3:1 rule for telling a control apart. The edge brightens to
`accent` when the field has focus.

Each status color has a soft partner for tinted backgrounds, its status color
at 16% over `bg_chat`, rounded per channel:

| Token | Value | Use | Contrast |
|---|---|---|---|
| `success_soft` | `#2f4440` | Tinted background | text on it: 7.5–7.9:1; status glyph ≥4.0:1 |
| `warning_soft` | `#484034` | Tinted background | text on it: 7.5–7.9:1; status glyph ≥4.0:1 |
| `danger_soft` | `#4b393d` | Tinted background | text on it: 7.5–7.9:1; status glyph ≥4.0:1 |
| `info_soft` | `#344351` | Tinted background | text on it: 7.5–7.9:1; status glyph ≥4.0:1 |

The status color on its own soft fill measures success 4.39, warning 4.75,
danger 4.03, info 4.56, so success and danger fail 4.5:1 as text (even 10%
alpha leaves danger at 4.41). The rule: **text on a soft fill is `text`**, the
**glyph** carries the status color (3:1 non-text rule), and soft fills are
used only on `bg_chat`.

### Type

**Inter**, vendored as `assets/Inter-Regular.ttf` and
`assets/Inter-SemiBold.ttf` (SIL OFL 1.1; the license text ships next to
them), and loaded with `include_bytes!`.
- **Why Inter:** egui's default proportional face is a light Ubuntu cut. It
  looks thin and washed out on a dark background, and it has no bold. A
  chat UI needs a semibold for author names and headings.
- **Weights are separate families:** egui picks a weight by font family, not
  by a weight property. So `Inter-SemiBold` is registered as
  `FontFamily::Name("strong")`.
- **Fallbacks:** egui 0.37 bundles no emoji font by default (its
  `monochrome_emoji_fonts` feature is off). Inter goes in front of egui's
  default proportional list, which stays as the fallback in both families,
  and emoji come from eframe's system-font fallback (`system_fonts`,
  `system_font_fallback`). In the example, the emoji line renders
  🍿 👋 🎬 in colour through the system-font
  fallback on Linux (GNOME, Wayland). Windows is not checked yet.
- **Offline:** like the book converter, the app makes no network request
  for a font and renders the same offline.

| Text style | Family | Size | Use |
|---|---|---|---|
| `Heading` | strong | 24 | The setup card's title |
| `Name("title")` | strong | 16 | The header bar's room title, the now-playing title |
| `Body` | regular | 15 | Message text, UI body |
| `Name("author")` | strong | 15 | The author line of a message group, member names |
| `Button` | strong | 14 | Buttons, toggles |
| `Small` | regular | 12 | Times, hints, field errors |
| `Name("caps")` | strong | 12 | Section labels, typed in UPPERCASE by `widgets::section_label` |
| `Monospace` | egui's Hack | 14 | The room code, the server address |

Sizes are egui points (logical pixels). Set them all in `theme::apply` with
`style.text_styles`. A component picks a `TextStyle`, never a size.

- **Numbers that tick** (the position `12:04 / 1:30:00`) use a monospace
  digit style. Inter's figures are proportional, so a ticking position
  would jiggle sideways every second. Use `Monospace` at `Small` size for
  the position line. Inter's `tnum` feature isn't reachable through egui's
  text layout.
- **The room code** is always `Monospace`, and is always shown with a Copy
  icon button beside it (§5).

### Spacing

A 4px scale. **These are the only legal gaps** (`theme::SPACE_*`, `f32`):

| Token | Value | Use |
|---|---|---|
| `SPACE_1` | 4 | Glyph to label, inside a badge, between the lines of a message group |
| `SPACE_2` | 8 | Controls in a row, list rows, avatar to name |
| `SPACE_3` | 12 | Padding inside a row, a card's inner gaps |
| `SPACE_4` | 16 | Panel padding, between form fields, between message groups |
| `SPACE_5` | 24 | The setup card's padding, between sidebar sections |
| `SPACE_6` | 32 | The setup screen's outer gutter |

`egui::Margin` takes `i8`. Build margins with
`theme::margin(SPACE_4)`, which casts once and documents the cast, rather
than writing `Margin::same(16)` at call sites.

### Sizes

| Token | Value | Use |
|---|---|---|
| `CONTROL_HEIGHT` | 32 | Every button, field, and toggle (`spacing.interact_size.y`) |
| `AVATAR_MESSAGE` | 40 | The avatar on a message group |
| `AVATAR_MEMBER` | 32 | The avatar in the member list and the user panel |
| `PRESENCE_DOT` | 10 | The presence dot, plus a 3px ring of the surface it sits on |
| `SIDEBAR_WIDTH` | 240 | The left sidebar |
| `MEMBERS_WIDTH` | 220 | The right member list |
| `HEADER_HEIGHT` | 48 | The header bar over the chat |
| `COMPOSER_MIN_HEIGHT` | 44 | The composer |
| `SETUP_CARD_WIDTH` | 420 | The setup card's maximum width |
| `USER_PANEL_HEIGHT` | 52 | The user panel at the sidebar's foot |
| `MEMBER_ROW_HEIGHT` | 44 | A member list row |
| `PROGRESS_HEIGHT` | 4 | The now-playing progress line |
| `MEMBERS_BREAKPOINT` | 900 | Below this window width the member list hides behind a toggle |
| `WINDOW_SIZE` | 1000 x 640 | The window's default inner size |
| `WINDOW_MIN_SIZE` | 720 x 480 | The window's minimum inner size |
| `COMPLETION_MAX_HEIGHT` | 340 | The emoji popup's height cap: 8 rows, unscrolled |

### Radius, elevation, motion

- **Radius** (`egui::CornerRadius`, `u8`):
  - `RADIUS_SM` 4: badges, hover highlights on rows.
  - `RADIUS_MD` 8: buttons, fields, the composer, toasts.
  - `RADIUS_LG` 12: the setup card, the now-playing card.
  - Avatars and presence dots are circles.
- **Elevation:** surfaces show depth by their layer (§1), with no shadow.
  Only `bg_floating` things (tooltips, menus, toasts) get
  `theme::SHADOW_FLOAT`, which is black at 40% alpha with a 16px blur and
  a 4px y offset. Set it as `visuals.popup_shadow` and
  `visuals.window_shadow`.
- **Motion:** keep egui's `style.animation_time` at its default (about
  83 ms) for hover and open/close. Nothing else animates. The only
  continuous motion is `ui.spinner()`, which is reserved for in-flight
  work (§5, Buttons).

---

## 3. Theming

**Dark only, for now.** The reasons:
- The window sits beside a video, usually in a dim room.
- The look we're aiming for is dark-first.
- One palette is half the measuring.

The `Palette` struct exists so a light palette can be added later as a
second `const` without touching components. It is not a promise to do it.

`theme::apply(ctx)` is called once from `adapter_ui_egui::run`, in the
`run_native_ext` creation closure. It:

1. Calls `ctx.set_theme(egui::ThemePreference::Dark)`. **This is not
   optional.** eframe follows the OS theme by default, so on a system set
   to light it would silently swap in egui's stock light visuals, a white
   window with none of our tokens.
2. Builds `egui::Visuals::dark()`, overwrites it from the palette (below),
   and installs it with `ctx.set_visuals_of(egui::Theme::Dark, visuals)`.
3. Sets the fonts (`ctx.set_fonts`), the text styles, and the spacing
   through `ctx.all_styles_mut`.

Where the palette lands in egui 0.37's `Visuals`:

| `Visuals` field | Token |
|---|---|
| `panel_fill` | `bg_chat` (each side panel sets its own `Frame` fill) |
| `window_fill` | `bg_floating` |
| `extreme_bg_color`, `text_edit_bg_color` | `bg_input` |
| `faint_bg_color` | `bg_hover` |
| `hyperlink_color` | `accent` |
| `error_fg_color` / `warn_fg_color` | `danger` / `warning` |
| `selection.bg_fill` / `selection.stroke` | `accent_solid` at 50% alpha / `accent` |
| `widgets.noninteractive.fg_stroke` | `text` |
| `widgets.inactive.weak_bg_fill` / `.bg_fill` | `bg_input` |
| `widgets.inactive.bg_stroke` | 1px `border_control` |
| `widgets.hovered.weak_bg_fill` | `bg_selected` |
| `widgets.active.weak_bg_fill` | `bg_selected` |
| `widgets.*.corner_radius` | `RADIUS_MD` |
| `widgets.*.expansion` | `0.0` (egui's hover grow shifts layout in dense rows) |
| `window_corner_radius`, `menu_corner_radius` | `RADIUS_MD` |

A primary or danger button does not rely on these. It sets its own fill
through `widgets::primary_button` / `widgets::danger_button` (§5), because
`Visuals` has one button look, not three.

---

## 4. Icons

**Never use a Unicode character as an icon.** The current window draws its
connection dot as `"\u{25cf}"` (●). It renders in whatever glyph the font
happens to have, sits on a different baseline on Windows than on Linux,
and can't be sized or colored apart from its text. egui's bundled
`emoji-icon-font` doesn't count as an icon set either: a missing glyph
renders as a blank box, with no warning. An ellipsis `…` or an em dash `—`
in *text* is fine. This rule is about characters standing in for icons.

Icons are `crates/adapter-ui-egui/src/icon.rs`: a `Glyph` enum, where each
variant draws itself with `egui::Painter` (line segments, circles, convex
polygons, and `CubicBezierShape`):
- Geometry is authored on a 24×24 grid and scaled to the rect.
- Strokes are 2px at 24, scaled with the size, with round ends.
- Every glyph is drawn in one color, which the caller passes.

```rust
icon::glyph(ui, Glyph::Copy, IconSize::Sm, palette.text_muted);
```

Why painted, not vendored SVGs through `egui_extras`' `svg` feature:
- It adds no dependency (`resvg` is large).
- It has no loader to install.
- **A glyph that doesn't exist is a compile error, not a blank square.**

Adding a glyph means adding a variant, its paint code, and an entry in
`Glyph::ALL`. The styleguide example lists `ALL` automatically.

The set the window needs, current and planned:

| Glyph | Use |
|---|---|
| `Play`, `Pause` | Transport (solid, filled, not outlined) |
| `Copy`, `Check` | Copy the room code (a clipboard); the 1.5 s "copied" confirmation |
| `Send` | The composer's send button |
| `Leave` | Leave the room, and the left system row (an open door with an arrow out) |
| `File` | Choosing a file, the shared-file card |
| `Share` | The host's "Share a file" (planned, item 8) |
| `Stop` | The host's "Stop sharing" (planned, item 8) |
| `Monitor` | Open the player (planned, item 8) |
| `Users` | The header's member toggle, and the join system row |
| `Crown` | The host, beside their name |
| `Warning` | A file mismatch, a refused request |
| `Close` | Dismiss a toast |
| `Offline` | Reconnecting, a disconnected member |
| `ChevronDown`, `ChevronRight` | The connection settings disclosure |
| `Smiley` | The composer's emoji picker |

### Sizing

| `IconSize` | Points | Pair with |
|---|---|---|
| `Sm` | 16 | `Small`/`Button` text, inside 32px icon buttons |
| `Md` | 20 | `Body` text, the composer's send button, the header bar |
| `Lg` | 32 | Empty states |

### Accessibility

eframe turns on AccessKit (screen readers) by default. A painted glyph has
no text, so:
- **Decorative:** the glyph sits beside its own label. Draw it with
  `ui.painter()` and allocate no response, so AccessKit doesn't see it.
- **Meaningful:** the glyph is a control's only content. Use
  `widgets::icon_button(ui, Glyph::Copy, "Copy room code")`. It sets
  `response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled,
  label))` **and** `on_hover_text(label)`. An icon-only button without both
  is unusable with a screen reader and a mystery to a mouse user.

---

## 5. Components

Components live in two places, split by whether they encode a convention:

- **`widgets.rs`:** anything that encodes a rule that must not be
  re-decided per screen. That is `primary_button`, `secondary_button`,
  `ghost_button`, `danger_button`, `icon_button`, `danger_icon_button`,
  `busy_button`, `field` (label + input + error), `segmented`, `avatar`,
  `presence_dot`, `badge`, `section_label`, `banner`, `toast`,
  `empty_state`, and `message_group`.
- **Inline in `app.rs`:** layout with no decisions in it, such as which
  panel holds what. Wrapping that in functions adds indirection without
  preventing a mistake.

Every widget takes `&Palette` (or reads it from the `Ui`) and returns its
`egui::Response`, so callers can chain `.clicked()`. The one exception is
`presence_dot`, which paints onto the avatar's rect and returns nothing.

### Screen layout: the room

```
┌──────────────┬────────────────────────────────────┬─────────────┐
│ ROOM K7Q2XM ⧉│ # Film night            [users]    │ MEMBERS — 2 │  ← header 48
│              ├────────────────────────────────────┤             │
│ NOW PLAYING  │ (A) Ana                            │ (A)• Ana  ♛ │
│ ┌──────────┐ │     hi! ready?                     │ (B)• Bo     │
│ │ Film     │ │     got my popcorn                 │             │
│ │ ▶  12:04 │ │ (B) Bo                             │             │
│ │ ✓ match  │ │     yes                            │             │
│ └──────────┘ │ → Ana is back                      │             │
│              │                                    │             │
│              │ ┌────────────────────────────────┐ │             │
├──────────────┤ │ Message the room          [>]  │ │             │
│(B)• Bo   [⇥] │ └────────────────────────────────┘ │             │
└──────────────┴────────────────────────────────────┴─────────────┘
  bg_sidebar        bg_chat                            bg_sidebar
  user panel: bg_rail
```
(The glyphs in this sketch only stand in for painted `Glyph`s.)

Built with egui 0.37's `Panel` API (`SidePanel` and `TopBottomPanel` no longer exist):
- `Panel::left("sidebar").exact_size(SIDEBAR_WIDTH)` with a
  `bg_sidebar` frame. Inside it, a `Panel::bottom("user")` holds the
  user panel on `bg_rail`.
- `Panel::right("members").exact_size(MEMBERS_WIDTH)` with a
  `bg_sidebar` frame. It is shown only when the window is at least
  **900 points** wide, or when the user toggles it with the header's
  `Users` icon button. Below 900 points it is hidden by default and the
  toggle remembers its state for the session.
- `Panel::top("header").exact_size(HEADER_HEIGHT)` on `bg_chat`, with a
  1px `bg_rail` line under it. This is the one place a line separates two
  same-layer surfaces, because the header must read as a bar.
- `Panel::bottom("composer")` on `bg_chat`.
- `CentralPanel` on `bg_chat`: the message list.

Window: default size 1000×640, minimum 720×480. That fits the sidebar plus
a 480-point conversation, the narrowest a message line stays readable.
Panels are not resizable: one less thing to get into a bad state.

**Why there is no "server rail"** (the far-left column of round icons in
Discord): it switches between many communities, and Cowatcher is in one
room at a time. A rail with one icon would be decoration.

### Screen layout: setup

A single card on `bg_chat`, `RADIUS_LG`, `SPACE_5` padding, at most 420
points wide, centered on a `bg_rail` backdrop. This is the login-modal
look. The card is centered both ways, and the backdrop scrolls when the
window is shorter than the card. Top to bottom:
1. `Heading`: "Watch together". Under it, one `text_muted` line: "Start a
   room or join one with its code."
2. `segmented`: **Create a room | Join a room**. It replaces the two radio
   buttons, because the choice is one of two values (see Segmented toggle).
3. `field` "YOUR NAME".
4. `field` "ROOM CODE", **only in Join**. Don't render a disabled code
   field in Create mode (see the rules under Buttons).
5. The file row: `secondary_button` with `File` "Choose file…" and the
   chosen name, or "or drop a file here" in `text_subtle`. *(When item 8
   ships, the file leaves the setup card: you pick it after joining.)*
6. A **Connection** disclosure, a `ghost_button` with the chevron
   (`ChevronRight`/`ChevronDown`), holding
   `field` "SERVER" (monospace) and `field` "PASSPHRASE" (masked):
   - It starts **collapsed** when saved settings exist (plan 021).
   - It starts **open** when there are none, or when the last start failed
     while connecting, since one of the two values is then the likely
     cause.
   - Collapsed, it shows the server's host in `text_subtle`, so you can see
     where you're connecting without opening it.
7. `primary_button`, full width: "Create room" or "Join room". While
   starting it reads "Connecting…" with a spinner, and is disabled.

A `Server` problem opens the disclosure, or its error would be hidden.
A failed start shows a `banner` (Danger) at the top of the card, with the
error text as the session produced it. A form problem shows under its own
field in `danger` `Small` text, never in a list at the bottom.
`SetupProblem::field()` maps each problem to its field.

### Buttons

| Widget | Look | Use |
|---|---|---|
| `primary_button` | `accent_solid` fill, `on_solid` text | The one affirmative action |
| `secondary_button` | `bg_input` fill, 1px `border_control` edge, `text` | Default |
| `ghost_button` | No fill until hover (`bg_hover`), `text_muted` | In-row and tertiary actions |
| `danger_button` | Outlined: `danger` text, 1px `danger` edge; filled `danger_solid` only while hovered | Destructive: Leave, Stop sharing |
| `busy_button` | The primary look, disabled, with a spinner; its label is not faded (4.5:1) | The control that started a request |
| `icon_button` | 32×32, no fill until hover, glyph in `text_muted` → `text` on hover | An action its glyph carries alone |
| `danger_icon_button` | `icon_button` look, glyph `text_muted` → `danger` on hover | Leave |

Rules:
- **At most one `primary_button` per screen.** Two primaries means neither
  is primary.
- **Destructive buttons are outlined until hover**, never a standing red
  block. "Leave" sits in the user panel as an `icon_button` (`Leave`,
  tooltip "Leave the room"). It turns `danger` on hover.
- **A control that started a request stays disabled until it ends**, with
  a spinner and a present-tense label ("Connecting…", "Checking your
  file…"), so the same click can't be sent twice.
- **Don't label what the glyph already says.** Play/Pause, Copy, Send,
  Leave, and Close are `icon_button`s with an accessible label and no
  visible text. Visible text is for actions a glyph can't carry alone:
  "Share a file", "Open player", "Pick your copy".
- **Don't render a control for something that can't happen.**
  - A guest sees no "Share a file" or "Stop sharing".
  - Without an active item, no Play/Pause is drawn.
  - Create mode has no room code field.
  - Reserve `add_enabled_ui(false, …)` for an action that *is* available
    but is blocked for a moment, usually by its own request in flight.

### Fields

`widgets::field(ui, label, &mut text, FieldKind::{Text, Mono, Secret})`
draws:
- A `caps` label in `text_muted`.
- Then a full-width `TextEdit` with a `bg_input` fill, a 1px
  `border_control` edge (`accent` when focused), and `CONTROL_HEIGHT`.
- Then, if the caller passes an error, the error in `danger` `Small`
  text.

`Secret` uses `.password(true)`. `Mono` uses `TextStyle::Monospace` and is
for the server address and the room code.

### Segmented toggle

`segmented(ui, &mut value, &[(A, "Create a room"), (B, "Join a room")])`
picks one of a few values that exclude each other. It is a `bg_input`
track. The selected segment is `bg_selected` with `text_strong`, and the
others are `text_muted`. Use it instead of radio buttons for two or three
choices. It is not tabs: it sets a value, it doesn't switch views.

### Avatars and presence

`avatar(ui, name, size)` is a filled circle with the name's first letter
(uppercased) in `on_solid`, `strong`, at 45% of the diameter:
- **The fill comes from a fixed list of 8 avatar colors** in `theme.rs`.
  Each is a mid-saturation hue that carries `on_solid` at ≥4.5:1, measured
  when they're added. The color is picked by a stable hash of the
  **display name** (FNV-1a over its UTF-8 bytes, modulo 8).
- **The 8 colors**, each measured with `on_solid` on it: `#c0392b` 5.44,
  `#b85a14` 4.66, `#8a6d00` 4.92, `#2e7d4f` 5.05, `#13756f` 5.52,
  `#2f6db5` 5.28, `#6a4fc9` 5.87, `#b03a7a` 5.63.
- **Not by member id:** ids are minted per room, so the same person would
  change color from one evening to the next. Don't use `std`'s
  `DefaultHasher`, which isn't stable across Rust releases.

`presence_dot` sits on the avatar's lower-right edge. It is a
`PRESENCE_DOT` circle with a 3px ring in the color of the surface behind
it, which cuts the dot out of the avatar the Discord way:

| Presence | Dot | Name |
|---|---|---|
| Connected | `success`, filled | `text` |
| Disconnected (seat held) | `text_subtle` ring, hollow | `text_subtle`, and a tooltip: "Lost connection, may rejoin" |

### Member list

Its heading is a `section_label`: "MEMBERS — 2" (caps, an em dash, and the
count). The rows are 44 points tall, with `SPACE_2` between them:
- avatar + presence
- `author`-style name
- then, inline: `Crown` in `warning` for the host (tooltip "Host"), and a
  `text_subtle` "you" on your own row

Hovering a row gives it `bg_hover` (`RADIUS_SM`). Rows are not clickable
(there is nothing to open), so they get no pointer cursor. Order: the
host first, then in join order (the order `RoomView::members()` already
gives).

### Message list

The conversation is a `ScrollArea::vertical().stick_to_bottom(true)`,
which sticks only while you are already at the bottom. Scroll up to read
history and new messages won't yank you down.

**Message groups.** Consecutive messages by the same author, each within
**5 minutes** (300 000 ms) of the previous one, share one header:
- a `AVATAR_MESSAGE` avatar on the left
- the name in `author` style beside it
- each message as a `Body` line under the name, indented to the name's x,
  with `SPACE_1` between lines and `SPACE_4` between groups

Hovering a message line gives it `bg_hover`.

The 5-minute rule compares `ChatMessage::sent_at` values, which are both
`ServerInstant`s, so it is legal (see architecture.md, Sync semantics:
never compare across clocks). **No wall-clock timestamps are shown.**
`sent_at` is milliseconds since the server process started, not a time of
day. Turning it into "8:42 PM" would need the server's wall clock, which
the protocol doesn't carry. Don't fake one from the local clock.

**System rows.** Membership and presence notices go inline in the
conversation, in arrival order, not in a status line:
- `Notice::MemberDropped`
- `Notice::MemberBack`
- join and leave
- planned: "Ana shared *Film*" and "Stopped sharing"

Each is one `text_muted` line with a leading `Small` glyph (`Offline`,
`Check`, …) and no avatar. Being things that happened in the room, they
belong in its history. This needs the window to keep its own
arrival-ordered list of system rows interleaved with `RoomView::chat()`.
That is UI state (in `adapter-ui-egui`), not domain state.
- `RoomLog` (in `model.rs`) keeps them, each anchored to the last
  `ChatSeq` seen when it arrived, so it stays in place when old chat drops
  out of the history.
- Join and leave have no `Notice`, so `RoomLog` derives them by diffing the
  member list between updates.
- Glyph per kind: `Joined` is `Users`, `Left` is `Leave`, `Dropped` is
  `Offline`, `Back` and `Rejoined` are `Check`.

**Empty.** Before the first message: `empty_state` with `Lg`
`Send`, "No messages yet", and "Say hi — the room code is in the
sidebar."

### Composer

Pinned to the bottom, with `SPACE_4` around it:
- **The pill:** a `bg_input` pill (`RADIUS_MD`, `COMPOSER_MIN_HEIGHT`)
  holding a frameless `TextEdit` and a `Send` `icon_button` at its right
  end.
- **Placeholder:** "Message the room" in `text_muted`.
- **Sending:** Enter sends and keeps focus. Blank text does nothing.
- **Length:** past 1 800 characters, `text_subtle` "*n* left" appears at the
  pill's right, counting down to `ChatText::MAX_CHARS` (2 000). It turns
  `danger` at 0.
- **Errors:** a send that fails parsing (too long) shows its error under the
  pill in `danger` `Small` text.
- **Emoji:** typing `:` and two characters opens the `:` popup
  (`egui::CompletionPopup`) with up to 8 rows of `emoji  :shortcode:`.
  Enter and Tab accept, and Esc hides it. A typed `:shortcode:` converts to
  its emoji. The `Smiley` button opens a picker of 24 frequent emoji.
- **Markdown:** the inline subset (bold, italic, inline code,
  strikethrough, and bare URLs as links; parsed by `domain::markup`) is
  rendered by `message_text`. It is stripped to plain text in mpv's
  overlay.
- **While reconnecting:** the composer stays usable, because a message sent
  then gets `Notice::NotConnected`, which shows as a toast. Don't disable
  it: the outage is usually a second long, and a disabled box loses what
  you were typing.

### Header bar

On the left is the room's name: the active item's title once something is
shared, else "Room" + the code, in `title` style. On the right are icon
buttons: `Users` (narrow windows only, toggles the member list).

### Sidebar: room card and now-playing

Top of the sidebar, at `SPACE_4` padding:
- `section_label` "ROOM".
- The code in `Monospace` `text_strong`, then an `icon_button` `Copy`
  ("Copy room code"). Clicking it swaps the glyph to `Check` in `success`
  for 1.5 s (via `ctx.request_repaint_after`) and copies the canonical
  code. The word "Copy" on a text button (today) is replaced.

Then `section_label` "NOW PLAYING" and a card (`bg_chat` on the sidebar,
`RADIUS_LG`, `SPACE_3` padding):
- The title in `title` style, cut to one line with an ellipsis
  (`Label::truncate()`).
- A row: the `Play`/`Pause` `icon_button` (filled, `Md`), then the
  position `12:04 / 1:30:00` in monospace `Small` `text_muted`.
- A thin progress line: 4 points tall, a `bg_input` track, and the elapsed
  part in `accent`. It is not a seek control yet. Seeking happens in mpv.
- The file's status as a badge (§6).
- *(Item 8)* "Open player" (`secondary_button` + `Monitor`) when your
  player is closed, and the host's "Stop sharing" (`danger_button`).

When nothing is active, the card is an `empty_state` (`Md` `File`,
"Nothing playing"). The host gets a `primary_button` "Share a file", and a
guest gets "The host hasn't shared a file yet." This is the one screen
where the primary action is in the sidebar.

### User panel

At the sidebar's foot, on `bg_rail`, 52 points tall:
- your `AVATAR_MEMBER` avatar with your presence dot
- your name in `author` style, and under it, in `Small`, the connection
  state from §6 ("Connected" in `success`, "Reconnecting…" in `warning`
  with a spinner)
- then, right-aligned, the `Leave` `icon_button`

The connection state lives here, where Discord shows voice status, and
**not** in a top status line.

### Banners and toasts

| Pattern | Means | Where |
|---|---|---|
| `text_muted` copy | Standing explanation, always there | In place |
| `badge` | The state of a thing (a member, the file) | Beside the thing |
| `banner` | A condition that holds until it doesn't ("Reconnecting", "Your file doesn't match") | Top of the conversation, full width, `*_soft` fill, glyph + text |
| `toast` | Something just happened and needs no action ("Not connected; that wasn't sent", "The server refused: …") | Floating above the composer, `bg_floating`, `SHADOW_FLOAT`, gone after 5 s or on `Close` |

The current window's single status line does all four jobs. Splitting it
is most of the migration (§11).

### Empty states

A collection with nothing in it says so, with `empty_state(ui, glyph,
title, line)` and, where there is one, the action as a child. A blank area
can't be told apart from one that failed to load.

### The "Connecting" and "Ended" screens

- **Starting** keeps the setup card with its button in the pending state
  (above). It doesn't swap the whole window for a lone spinner, so the
  form, and what you typed, stays in view.
- **Ended** is the setup card again, with an Info `banner` holding the
  ending's message ("You left the room.", "The player was closed, so you
  left the room."), in Danger for an error. It has no separate screen and
  no "Start again" button: the form is right there.

---

## 6. Status vocabulary

The fixed mapping from a condition to a tone, glyph, and label. **It is
decided here, once, so the same condition never looks different in two
places.** Add a row before inventing a status.

| Concept | Condition | Tone | Glyph | Label | Where |
|---|---|---|---|---|---|
| Connection | online | Success | — (dot) | Connected | User panel |
| Connection | `ConnectionLost` until `Rejoined` | Warning | spinner | Reconnecting… | User panel + Warning banner "Connection lost — the room is paused until you're back" |
| Connection | `Rejoined` | — | — | system row "You're back" | Conversation |
| Member | connected | Success | dot | — | Member list |
| Member | disconnected, seat held | Neutral | hollow dot | name in `text_subtle` | Member list |
| Member | joined | — | `Users` | system row "Ana joined" | Conversation |
| Member | left | — | `Leave` | system row "Ana left" | Conversation |
| Member | `MemberDropped` / `MemberBack` | — | `Offline` / `Check` | system row "Ana lost connection" / "Ana is back" | Conversation |
| Member | host | — | `Crown` (`warning`) | tooltip "Host" | Member list |
| File | matches the active item | Success | `Check` | Your copy matches | Now-playing badge |
| File | doesn't match | Warning | `Warning` | Doesn't match — your player is paused | Now-playing badge + Warning banner |
| File | being checked (item 8) | Info | spinner | Checking your file… | Now-playing badge |
| File | not picked yet (item 8) | Neutral | `File` | "Pick your copy" button | Now-playing card |
| Player | closed (item 8) | Neutral | `Monitor` | "Open player" button | Now-playing card |
| Playback | playing / paused | — | `Pause` / `Play` button | — | Now-playing card |
| Request | `Rejected` | Danger | `Warning` | The server refused: *reason* | Toast |
| Request | `NotConnected` | Warning | `Offline` | Not connected; that wasn't sent | Toast |
| Session | ended normally | Info | `Leave` | the ending message | Setup banner |
| Session | ended in error | Danger | `Warning` | The session ended: *error* | Setup banner |
| Start | failed | Danger | `Warning` | the error, as produced | Setup banner |

Tones are chosen by what a state **means**, never by how it should look:
- **Neutral:** no judgement (not picked yet, a member away).
- **Info:** in progress or informational.
- **Success:** the good steady state.
- **Warning:** needs attention, nothing is broken.
- **Danger:** actually failed, or destructive.

**A file mismatch is Warning, not Danger.** Nothing is broken: the session
is protecting you by holding your player paused. **Reconnecting is Warning**, because
the client is handling it.

---

## 7. Content and voice

- **Sentence case** everywhere: headings, buttons, labels, toasts. The only
  uppercase is `section_label` and field labels, which the widget
  uppercases. Don't type caps into the string.
- **Buttons are verbs:** "Create room", "Join room", "Share a file", "Open
  player". A pending button switches to the present participle:
  "Connecting…".
- **Second person, plain words.** It's "Your copy doesn't match", not
  "Fingerprint mismatch". Domain words stay in the code: the UI never says
  *fingerprint*, *revision*, *intent*, *seat*, *active item*, or *media*. It
  says *your copy*, *the file*, *what's playing*.
- **Errors say what failed and what to do**, and name the thing:
  "Couldn't reach wss://….ts.net/ws. Check the server address under
  Connection." Show the server's reason as it is; don't replace it.
- **Names are the people's own.** Show `DisplayName` exactly as typed, with
  no capitalizing and no truncating below its 32-character limit (the
  member list wraps rather than cuts).
- Use the ellipsis character `…` in pending labels and the em dash `—` for
  breaks. Both are text, not icons.

---

## 8. Accessibility checklist

- **Contrast:** text ≥4.5:1 and control edges ≥3:1 on every surface they
  are used on (§2). Measure when you change a color.
- **Focus:** keyboard focus shows as the `accent` edge on fields and an
  `accent` 2px outline on buttons (`visuals.selection.stroke` plus the
  widget's focused stroke). Never hide it.
- **Icon-only controls** carry an AccessKit label and a hover tooltip, both
  set by `icon_button` (§4).
- **Color is never the only signal.** Presence pairs the dot's fill with
  hollow/filled and the name's color. A badge pairs its tone with a glyph
  and a label.
- **Hit targets** are 32×32 at least (`CONTROL_HEIGHT`).
- **Keyboard:** Tab reaches every control in reading order. Enter in the
  composer sends, and Enter in any setup field starts.

---

## 9. Anti-patterns

These were in plan 020's window. Plan 023 removed `ERROR_COLOR`, the
radio buttons, the disabled code field, the problem list and the OS-theme
row; plan 024 (step 3) removed the rest, which are marked done:

| Don't | Do |
|---|---|
| `const ERROR_COLOR: Color32 = Color32::from_rgb(…)` in `app.rs` | A `Palette` token |
| `"\u{25cf} Connected"` | The user panel's presence dot + "Connected" (done, plan 024) |
| A "Copy" text button | `icon_button(Copy)` with the `Check` confirmation (done, plan 024) |
| `"(host)"`, `"(you)"` in parentheses | `Crown` + tooltip; a `text_subtle` "you" (done, plan 024) |
| One status line for every notice | System rows, banners, and toasts (§5) (done, plan 024) |
| A file mismatch in red | A Warning badge and banner (done, plan 024) |
| Two radio buttons for Create/Join | `segmented` |
| A disabled room code field in Create mode | Don't render it |
| A problem list under the Start button | Each problem under its own field |
| Everything stacked in one `CentralPanel` | The three-column layout (§5) (done, plan 024) |
| egui's default light theme on a light OS | `ctx.set_theme(ThemePreference::Dark)` |
| `ui.add_space(12.0)`, `Margin::same(16)` | `theme::SPACE_*`, `theme::margin` |

---

## 10. Extending the system

**A new color.** Add it to `Palette` and to `DARK`, add a swatch to the
styleguide example, and measure it first if it is text or an edge:

```python
# python3 -I contrast.py  (relative luminance, WCAG 2.x)
def lum(h):
    c = [int(h.lstrip('#')[i:i+2], 16) / 255 for i in (0, 2, 4)]
    c = [x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c]
    return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
def ratio(a, b):
    hi, lo = sorted([lum(a), lum(b)], reverse=True)
    return (hi + 0.05) / (lo + 0.05)
```

Record the measured ratio in §2's table, against every surface the color
may be used on.

**A new glyph.** Add a `Glyph` variant, its paint code, and an entry in
`Glyph::ALL`. Match the geometry: a 24-point grid, a 2-point stroke at 24
scaled with size, round ends, one color, and outlined unless it is a
transport control.

**A new component.** Ask first whether it encodes a convention. If yes, it
goes in `widgets.rs`; if it's plain layout, it stays inline. Either way, add
it to the styleguide example in every state it has, and state its rule
here if it has one.

**A new status.** Add a row to §6 before using it in a screen. Then add
it to the example's status section.

**Pure helpers are tested.** Hash-to-avatar-color, message grouping (the
5-minute boundary: 299 999 ms groups, 300 000 ms does too, 300 001 ms
starts a new group), the composer's countdown threshold, and the
status-to-tone mapping are pure functions in `model.rs`, with doctests
like the rest of the model (see skill `testing-patterns`). Drawing is
checked by eye in the example.

Screens are pinned by snapshot tests (`src/snapshot_tests.rs`). A visual
change regenerates them with `UPDATE_SNAPSHOTS=1`, and the changed PNGs are
reviewed like code.

---

## 11. Migration status

**Steps 1–3 done (plans 022, 023, 024).** The window from plan 020 predates this guide (see §9).
The foundation goes first, so that Roadmap item 8's new screens (a room
without media, sharing, the player opened and closed) are built on it
rather than restyled later:

1. **Foundation:** `theme.rs` (palette, type with the vendored Inter,
   spacing, `apply`), `icon.rs` (the current glyphs), `widgets.rs` (the
   buttons, `field`, `segmented`, `avatar`, `presence_dot`, `badge`,
   `section_label`, `banner`, `toast`, `empty_state`), and the styleguide
   example. No screen changes yet.
2. **Setup screen:** the card, `segmented`, per-field errors, the
   Connection disclosure. This builds on plan 021, whose Server and
   Passphrase fields arrive unstyled first.
3. **Room screen:** the three-column layout, the user panel, the member
   list, message groups, system rows, the composer, banners, and toasts.
   This needs the window model to keep an arrival-ordered list of system
   rows.
4. **Item 8's screens**, built on the above: share a file, pick your copy,
   open and close the player, stop sharing.

Each step is its own plan, verified by running the example and the window
against a local server, with snapshot tests on Linux. Windows is
checked when the zip is built.

### Still open

- **A light palette:** not planned (§3).
- **Wall-clock message times:** they need the server's time of day on the
  wire, which is a protocol change. Not planned.
- **Seeking from the window:** the progress line is display-only until
  there is a reason to seek anywhere but in mpv.
