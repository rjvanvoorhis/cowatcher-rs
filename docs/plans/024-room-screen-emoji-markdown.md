# Plan 024: The room screen, emoji and markdown in chat

## Context / why

`docs/ui-styleguide.md` §11 splits the window's restyle into steps. Plans
022 and 023 did steps 1 and 2. This plan is **step 3**: the room screen.
The user also asked for two chat features in the same plan, settled on
2026-12-13:
- **Emoji:** `:` shortcodes with a completion popup, plus a picker grid on
  the composer. See Decisions in `docs/architecture.md`, "Emoji in chat".
- **Markdown:** an inline subset (bold, italic, inline code,
  strikethrough, and bare URLs as links), parsed in-house. It is stripped
  to plain text in mpv's overlay. This answers open question 11.

The plan has **four phases**. Each one ends with `scripts/check.sh`
green. Report after each phase.
0. **Phase 0** adds permanent screenshot (snapshot) tests with
   `egui_kittest`, starting with the setup screen. The user wants these
   as permanent tests, not throwaway harnesses. Each later phase adds
   snapshots of what it draws. The verifier reviews the PNGs.
1. **Phase A** restyles the room screen.
2. **Phase B** adds emoji.
3. **Phase C** adds markdown.

Read `docs/ui-styleguide.md` §1, §2, §4, §5 (everything from "Screen
layout: the room" to "Banners and toasts"), §6 and §7 before starting.
CLAUDE.md requires this for any change in `adapter-ui-egui`. Where this
plan and the guide disagree, this plan wins, and step C6 fixes the guide.

**Decided while planning (do not re-decide):**
- **System rows and toasts are accumulated in a pure `RoomLog`** in
  `adapter-ui-egui`'s `model.rs`.
  - `bin-client`'s session loop owns one per session and feeds it each
    notice. It replaces today's single `status` string.
  - Each system row is anchored to the last `ChatSeq` seen when it
    arrived, so it stays in place when old chat drops out of the
    500-message history.
  - Join and leave have no `Notice`, so `RoomLog` derives them by diffing
    the member list between updates.
- **Toast expiry (5 s) and the copy confirmation (1.5 s)** use egui's
  frame time (`ui.input(|i| i.time)`) in `app.rs`. Clock reads are only
  banned in `domain` and `app`, so this is legal in the adapter.
- **The markdown parser lives in `domain` (`domain::markup`).**
  - Both `app` (the mpv overlay) and `adapter-ui-egui` (rendering) need
    it. Adapters can't share code, and `app` can't depend on an adapter,
    so `domain` is the only shared home.
  - It is pure text logic with no new dependency.
  - Tradeoff: `domain` gains a client-only module. That is acceptable,
    because `domain` already holds `chat`.
- **Emoji shortcodes come from the `emojis` crate, version `=0.9.1`.** It
  is a new external dependency of `adapter-ui-egui` only (allowed for
  adapters; the user decided it). Its only dependency is `phf`.
- **The `:` popup is egui 0.37's built-in `egui::CompletionPopup`. Don't
  build one.**
- **No "Share a file", "Stop sharing", "Open player" or "Pick your
  copy".** Those are item 8.
- **The snapshot tests use `egui_kittest = "=0.37.0"`** with features
  `["wgpu", "snapshot"]`, as a **dev-dependency** of `adapter-ui-egui`
  only.
  - They live in the crate (`src/snapshot_tests.rs`, `#[cfg(test)]`),
    because `App` is `pub(crate)`.
  - They are `#[cfg(target_os = "linux")]`. Font rasterization differs
    between platforms, and the reference PNGs are made on Linux.
  - They keep egui's default location, `crates/adapter-ui-egui/tests/snapshots/`.

**Verified for the snapshot tests (egui_kittest 0.37.0; do not
re-investigate):**
- **Rendering.**
  - eframe 0.37 here already renders through `wgpu` 30.0.2 (the default
    `wgpu` feature), and egui_kittest's `wgpu` feature uses that same
    version. So `Cargo.lock` only gains the test crates (`egui_kittest`,
    `kittest`, `dify`, `image` and their PNG dependencies, `tempfile`,
    `open`, `pollster`).
  - This machine has an AMD GPU and Mesa's lavapipe (`lvp_icd.json`),
    so wgpu finds an adapter even without a display.
- **Building and driving a harness.**
  - `egui_kittest::Harness::builder().with_size(egui::vec2(w, h)).wgpu().build_ui_state(|ui, state: &mut S| …, state)`
    builds one.
  - `harness.ctx` is a public `egui::Context`.
  - `harness.run()` steps until the UI settles.
  - `harness.snapshot("name")` compares against
    `tests/snapshots/name.png`, relative to the crate root. It fails on
    a mismatch and writes `name.new.png` and `name.diff.png`.
  - `UPDATE_SNAPSHOTS=1 cargo test -p adapter-ui-egui` writes (or
    rewrites) the references.
  - Queries come through `kittest`'s `Queryable`:
    `harness.get_by_label("…")` returns a node with `.click()`,
    `.focus()` and `.type_text("…")`. `harness.key_press(egui::Key::Enter)`
    presses a key.
- **No `eframe::Frame` in a harness.** A harness can't build one, so
  tests can't call `eframe::App::ui`. Step 0.2 moves its body into
  `App::draw(&mut self, ui)`.
- **No emoji in snapshots.** The harness doesn't load eframe's
  system-font fallback, so emoji draw as missing-glyph boxes. Emoji
  rendering stays a manual check. Snapshots of the emoji popup are still
  useful for the layout.

**Verified while planning against egui 0.37.0, `emojis` 0.9.1 and the
toolchain (do not re-investigate):**
- **Panels.**
  - `egui::Panel::{left, right, top, bottom}(id)` have
    `.resizable(bool)`, `.exact_size(f32)`, `.frame(Frame)`,
    `.show_separator_line(bool)` and `.show(ui, |ui| …)`.
  - Panels default to `resizable: true` and `show_separator_line: true`,
    so **set both to `false` on every panel**. Draw the header's one line
    yourself.
  - `CentralPanel::default()` uses egui's own frame. Always pass
    `.frame(…)`.
  - Side, top and bottom panels must be shown **before** the
    `CentralPanel` of the same `Ui`.
  - Panels nest: a `Panel::bottom` inside the sidebar's `show` closure
    works.
- **`egui::CompletionPopup::new(id).show(ui, text_edit, |query| -> Vec<Suggestion>) -> CompletionOutput`**
  (`egui/src/widgets/text_edit/completion.rs`).
  - It gives `text_edit` the popup's `id`.
  - `query.word` is the text from the last whitespace to the cursor, for
    example `":sm"`.
  - Accepting a suggestion **replaces that word** with
    `Suggestion::insert`. `Suggestion::new(insert).content(text)` sets
    what the row shows.
  - Enter and Tab accept, ↑/↓ move, and Esc hides the popup until the
    word changes. These keys are consumed before the `TextEdit` sees
    them, so an Enter that accepts doesn't also make the `TextEdit`
    lose focus.
  - `CompletionOutput { text_edit: TextEditOutput, accepted: Option<Suggestion>, is_open: bool }`.
  - The popup starts intercepting keys **the frame after** it opens.
- **Setting the cursor.**
  - `TextEditOutput` has `.response` (a `WidgetAtomResponse` that derefs
    to `Response`), `.state: TextEditState` and
    `.cursor_range: Option<CCursorRange>`.
  - `CCursorRange` has `.primary: CCursor`, and `CCursor` has
    `.index: CharIndex` (`CharIndex(pub usize)`, a **char** index).
  - To move the cursor:
    `state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(i))))`,
    then `state.store(ui.ctx(), id)`.
- **The picker.** `egui::Popup::from_toggle_button_response(&response).show(|ui| …)`
  opens a popup that toggles on the button's click. It closes on a click
  by default (`PopupCloseBehavior::CloseOnClick`). `.align(egui::RectAlign::TOP_END)`
  places it above the button.
- **Text styling.**
  - `RichText` has `.italics()`, `.strikethrough()`, `.code()` (monospace
    on `visuals.code_bg_color`, which `theme.rs` already sets to
    `bg_input`) and `.family(theme::strong())` for bold.
  - `ui.hyperlink(url)` draws in `hyperlink_color`, which is `accent`.
- **Painting behind a row.** To give a row a hover background drawn
  behind its contents: call `let idx = ui.painter().add(egui::Shape::Noop);`
  before drawing it, then `ui.painter().set(idx, …)` afterwards.
- **`emojis` 0.9.1.**
  - `emojis::iter()` yields 1 923 emoji (skin-tone variants excluded), in
    Unicode order.
  - `Emoji::as_str()`, `Emoji::shortcodes() -> impl Iterator<Item = &str>`
    and `emojis::get_by_shortcode(&str) -> Option<&'static Emoji>`.
  - Shortcodes use only `a–z 0–9 _ + -`, and are at most 40 characters.
  - Measured: the prefix query `sm` gives 😃 `smiley`, 😄 `smile`, … The
    exact query `fire` gives 🔥 when exact matches rank first. `+1` gives
    👍. Every shortcode in `FREQUENT_EMOJI` (step B2) resolves.

## Skills to load

`domain-modeling, rust-idioms, testing-patterns, ports-and-adapters`

## Files to touch (and nothing else)

Shared:
- `crates/domain/src/lib.rs`: add `pub mod markup;`.
- `crates/domain/src/markup.rs` (new): the parser (Phase C).

Client side:
- `crates/app/src/client/session.rs` and
  `crates/app/src/client/session/tests.rs`: the overlay strips markup
  (Phase C).
- `Cargo.toml` (workspace) and `Cargo.lock`: add `emojis = "=0.9.1"` to
  `[workspace.dependencies]` (Phase B).
- `crates/adapter-ui-egui/Cargo.toml`: add `emojis.workspace = true`
  (Phase B), and the `egui_kittest` dev-dependency (Phase 0). The root
  `Cargo.toml` gets `egui_kittest = { version = "=0.37.0", features = ["wgpu", "snapshot"] }`
  in `[workspace.dependencies]`.
- `crates/adapter-ui-egui/src/snapshot_tests.rs` (new) and
  `crates/adapter-ui-egui/tests/snapshots/*.png` (new, generated).
- `.gitignore`: add
  `crates/*/tests/snapshots/*.new.png`,
  `crates/*/tests/snapshots/*.diff.png` and
  `crates/*/tests/snapshots/*.old.png`.
- `crates/adapter-ui-egui/src/`: `theme.rs`, `icon.rs`, `widgets.rs`,
  `model.rs`, `app.rs`, `lib.rs`.
- `crates/adapter-ui-egui/examples/styleguide.rs`.
- `crates/bin-client/src/window.rs`.
- `docs/ui-styleguide.md` and `docs/architecture.md` (step C6).

**Two new external crates, both in `adapter-ui-egui` only:** `emojis`,
and `egui_kittest` (dev-only). Nothing else is new: no dependency edge,
port, protocol message or other crate.

**Must NOT be modified:**
- `protocol`, every server crate, `handle.rs`, `settings.rs`, `start.rs`
  and `event_loop.rs`.
- The setup screen's code in `app.rs`: `setup_screen`, `setup_card`,
  `setup_fields`, `file_row` and `start`. Step 0.2 moves
  `eframe::App::ui`'s body; that is allowed, but no other change is.
- `ChatText`'s rules. Markdown never changes what is valid to send.

## Steps

### Phase 0: snapshot tests

**0.1. Dependencies.** Add `egui_kittest` to the root `Cargo.toml` (see
Files to touch). In `adapter-ui-egui/Cargo.toml`, under
`[dev-dependencies]`, add `egui_kittest.workspace = true`. Add the
`.gitignore` lines.

**0.2. `app.rs`:** move the body of `eframe::App::ui` into
`pub(crate) fn draw(&mut self, ui: &mut egui::Ui)` on `App`, unchanged.
`eframe::App::ui` then just calls `self.draw(ui)`.

**0.3. `lib.rs`:** add `#[cfg(all(test, target_os = "linux"))] mod snapshot_tests;`.

**0.4. `src/snapshot_tests.rs`**, with these helpers:

```rust
use crate::app::App;
use crate::handle::UiHandle;
use crate::model::{Screen, SetupForm, StartFailure};
use crate::theme;
use egui_kittest::Harness;

/// A harness drawing the window at `size`, themed like `run` does.
fn harness(app: App, size: [f32; 2]) -> Harness<'static, App> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(size[0], size[1]))
        .wgpu()
        .build_ui_state(|ui, app: &mut App| app.draw(ui), app);
    theme::apply(&harness.ctx);
    harness.run();
    harness
}

/// An `App` showing `screen`, with `form` in the setup fields.
fn app(screen: Screen, form: SetupForm, connection_open: bool) -> App {
    let handle = UiHandle::new();
    handle.show(screen);
    let (actions, _rx) = tokio::sync::mpsc::unbounded_channel();
    App::new(handle, actions, form, connection_open)
}
```

Notes on the helpers:
- `_rx` drops at the end of `app`. That is fine: `App::send` ignores a
  closed channel.
- If the harness's lifetime or `'static` doesn't infer, follow the
  compiler. Keep the shape.
- `form` is
  `SetupForm { name: "Ana", server: "wss://watch.example.ts.net/ws", .. }`.
  Use a made-up host, never a real one.

**The setup-screen snapshots**, each at 480×640, today's window size:

| Snapshot | State |
|---|---|
| `setup_create` | `Screen::Setup { failure: None }`, Create, Connection closed |
| `setup_join_open` | Join selected (`form.join = true`), Connection open |
| `setup_field_errors` | empty form, Join, click "Join room", `run()` |
| `setup_refused` | `Setup { failure: Some(StartFailure { message: "The server refused: wrong passphrase".into(), connecting: true }) }`, Connection open |
| `setup_starting` | `Screen::Starting` |
| `setup_ended` | `Ended { message: "You left the room.".into(), failed: false }` |

`setup_starting` has a spinner. If it differs between runs, step a fixed
number of frames (`harness.step()` ×N) instead of `run()`, and say so in
the report.

**0.5.** Generate the references with
`UPDATE_SNAPSHOTS=1 cargo test -p adapter-ui-egui snapshot`. Then run
`scripts/check.sh` with no variable set, which must pass. Report Phase 0,
listing the PNG paths.

**A1. `theme.rs`: new size tokens** (Sizes block, after
`SETUP_CARD_WIDTH`):

```rust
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
```

In `lib.rs`'s `run`, use `.with_inner_size(theme::WINDOW_SIZE).with_min_inner_size(theme::WINDOW_MIN_SIZE)`.

**A2. `model.rs`: what the room screen shows.** Everything here is pure,
with doctests or table tests, and no egui types.

1. **`ChatLine`** becomes:
   ```rust
   pub struct ChatLine {
       pub seq: ChatSeq,
       pub author: MemberId,
       pub name: String,
       pub text: String,
       pub sent_at: ServerInstant,
   }
   ```
   `RoomScreen::new` fills it from the `ChatMessage`.

2. **System rows and toasts:**
   ```rust
   /// Something that happened in the room, shown inline in the conversation.
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct SystemRow {
       /// The newest chat message when it happened; `None` = before all chat.
       pub after: Option<ChatSeq>,
       pub kind: SystemKind,
   }

   #[derive(Debug, Clone, PartialEq, Eq)]
   pub enum SystemKind {
       Joined(String),
       Left(String),
       Dropped(String),
       Back(String),
       /// This client's connection came back.
       Rejoined,
   }

   impl SystemKind {
       /// The row's text (§6).
       #[must_use]
       pub fn text(&self) -> String
   }
   ```
   The texts are:
   - `Joined`: "{name} joined"
   - `Left`: "{name} left"
   - `Dropped`: "{name} lost connection"
   - `Back`: "{name} is back"
   - `Rejoined`: "You're back"

   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct Toast { pub id: u64, pub kind: ToastKind }

   #[derive(Debug, Clone, PartialEq, Eq)]
   pub enum ToastKind { Rejected(String), NotConnected }

   impl ToastKind {
       #[must_use]
       pub fn text(&self) -> String
   }
   ```
   The texts are:
   - `Rejected(reason)`: "The server refused: {reason}"
   - `NotConnected`: "Not connected; that wasn't sent"

3. **`RoomLog`:**
   ```rust
   /// The window's record of what happened in the room, built up from notices.
   #[derive(Debug, Clone, Default)]
   pub struct RoomLog {
       rows: Vec<SystemRow>,
       toasts: Vec<Toast>,
       next_toast: u64,
       members: Vec<Member>,
   }
   impl RoomLog {
       /// Starts from the room as it is: no rows for the members already there.
       #[must_use] pub fn new(view: &RoomView) -> Self
       /// Records `notice` (if any), then the members who joined or left since the last call.
       pub fn record(&mut self, notice: Option<&Notice>, view: &RoomView)
       #[must_use] pub fn rows(&self) -> &[SystemRow]
       #[must_use] pub fn toasts(&self) -> &[Toast]
   }
   ```
   In `record`:
   - Set `anchor = view.chat().last().map(|m| m.seq)`.
   - For the notice:
     - `MemberDropped { member }` → a `Dropped(member.name)` row
     - `MemberBack { member }` → a `Back` row
     - `Rejoined` → a `Rejoined` row
     - `Rejected(r)` → a toast `Rejected(r.message)`
     - `NotConnected` → a toast `NotConnected`
     - Anything else: nothing.
   - Then diff `view.members()` against `self.members` by `id`:
     - a `Joined(name)` row for each new member, in `view` order
     - then a `Left(name)` row for each member who is gone, in old order
   - Store the current members.
   - Toast ids count up from 0.
   - Keep at most `MAX_ROWS = 500` rows and `MAX_TOASTS = 10` toasts,
     dropping the oldest.

4. **`RoomScreen`:**
   - Drop `status`.
   - Add `rows: Vec<SystemRow>` and `toasts: Vec<Toast>`.
   - `RoomScreen::new(view, online, position, active_is_local, log: &RoomLog)`
     copies `log.rows()` and `log.toasts()`.

5. **Delete `notice_text`** and its export. `window.rs` is its only user.

6. **The timeline:**
   ```rust
   /// Consecutive messages within this gap by one author share a header.
   pub const GROUP_GAP: Millis = Millis(300_000);

   #[derive(Debug, Clone, PartialEq, Eq)]
   pub enum TimelineEntry<'a> {
       Group { name: &'a str, lines: Vec<&'a str> },
       System(&'a SystemRow),
   }

   /// Chat and system rows in arrival order, with messages grouped.
   #[must_use]
   pub fn timeline<'a>(chat: &'a [ChatLine], rows: &'a [SystemRow]) -> Vec<TimelineEntry<'a>>
   ```
   How it works:
   - **Placing rows.** A row goes after the last message whose
     `seq <= row.after`, and before the first one after that. A row with
     `after: None`, or an `after` older than every message, goes before
     all chat.
   - **Order.** Rows keep their order among themselves.
   - **Grouping.** A message joins the previous group only when all of
     these hold:
     - the previous entry is a group,
     - it has the same `author` (by `MemberId`, not by name),
     - `line.sent_at.saturating_since(prev.sent_at) <= GROUP_GAP`.
   - **Breaks.** A system row between two messages always breaks a group.

7. **`progress_permille(position: Millis, duration: Millis) -> u16`**
   gives `min(position * 1000 / duration, 1000)`, and 0 when `duration`
   is 0. Use `u64` arithmetic and `u16::try_from(..).unwrap_or(1000)`.
   This keeps it free of float casts: the window draws
   `f32::from(permille) / 1000.0`.

8. **`chars_left(draft: &str) -> Option<usize>`** gives
   `Some(ChatText::MAX_CHARS.saturating_sub(n))` when
   `n = draft.chars().count()` is over `COUNTDOWN_FROM = 1_800`, and
   `None` otherwise.

**Tests (A2):**
- **Doctests** on `progress_permille`:

  | `(position, duration)` | Result |
  |---|---|
  | `(0, 100)` | 0 |
  | `(50, 100)` | 500 |
  | `(1, 3)` | 333 |
  | `(150, 100)` | 1000 |
  | `(5, 0)` | 0 |

- **Doctests** on `chars_left`:

  | Characters typed | Result |
  |---|---|
  | 1 800 | `None` |
  | 1 801 | `Some(199)` |
  | 2 000 | `Some(0)` |
  | 2 005 | `Some(0)` |

- **A doctest** on `SystemKind::text` and on `ToastKind::text`.
- **A `timeline` table test** in `#[cfg(test)]`, with these rows:
  - 299 999 ms apart, same author: one group.
  - 300 000 ms apart: one group.
  - 300 001 ms apart: two groups.
  - A different author: two groups.
  - A row anchored between `seq` 1 and 2: group, system, group.
  - A row with `after: None`: it comes first.
- **`RoomLog` tests:**
  - Seeding gives no rows.
  - `MemberDropped` gives a `Dropped` row anchored to the last seq.
  - `Rejected` gives a toast with id 0, and the next one gets id 1.
  - A member added between two views gives `Joined`, and a removed one
    gives `Left`.
  - The 501st row drops the first.
- Use or extend the existing `view()` helper. Fix the existing
  `RoomScreen` tests that pass `status` so they pass a `&RoomLog`.

**A3. `icon.rs`:** no new glyphs in Phase A.

**A4. `widgets.rs`: two new widgets.** Add both to the styleguide example
(step A7).

```rust
/// A message group: a 40-point avatar, the author's name, then each line
/// under the name with `SPACE_1` between lines. A hovered line gets
/// `bg_hover` (`RADIUS_SM`).
pub fn message_group(ui: &mut Ui, name: &str, lines: &[&str]) -> Response

/// One message line's text. Plain `Body` `text` for now (markdown in Phase C).
pub fn message_text(ui: &mut Ui, text: &str) -> Response

/// A system row: a `Small` glyph and one `text_muted` line, no avatar.
pub fn system_row(ui: &mut Ui, glyph: Glyph, text: &str) -> Response
```

How to build `message_group`:
- Use `ui.horizontal(|ui| { avatar(ui, name, AVATAR_MESSAGE); ui.vertical(|ui| { … }) })`.
- The name is `RichText::new(name).text_style(theme::author()).color(p.text_strong)`.
- For each line:
  1. `let idx = ui.painter().add(Shape::Noop);`
  2. `let r = message_text(ui, line);`
  3. `if r.hovered()`, paint
     `ui.painter().set(idx, RectShape::filled(r.rect.expand(theme::SPACE_1 / 2.0), theme::RADIUS_SM, p.bg_hover))`.
- `message_text` returns its label's response, with `Sense::hover()`.
  Make the label wrap.

**A5. `app.rs`: the room screen.** Delete `status_ui`, `playback_ui`,
`members_ui` and the old `chat_ui`/`room_ui`. Keep `send_draft` as is.

**New `App` state:**

```rust
/// The member list was toggled open on a narrow window (kept for the session).
members_toggled: bool,
/// When the room code was last copied (egui time, seconds).
copied_at: Option<f64>,
/// When each toast was first shown (egui time, seconds).
toast_seen: HashMap<u64, f64>,
/// Toasts closed with their Close button.
toast_dismissed: HashSet<u64>,
```

In `eframe::App::ui`, when the screen is **not** `Room`, clear
`toast_seen`, `toast_dismissed` and `copied_at`. Toast ids restart at 0
with each session's `RoomLog`.

Constants in `app.rs`: `TOAST_SECONDS: f64 = 5.0` and
`COPIED_SECONDS: f64 = 1.5`. They are durations, not visual tokens.

**`room_ui(&mut self, ui, room)`**, in this order (each panel
`.resizable(false)` and `.show_separator_line(false)`):

```rust
let p = theme::palette(ui);
let wide = ui.available_width() >= theme::MEMBERS_BREAKPOINT;
Panel::left("sidebar").exact_size(theme::SIDEBAR_WIDTH)
    .frame(Frame::new().fill(p.bg_sidebar))
    .show(ui, |ui| {
        Panel::bottom("user").exact_size(theme::USER_PANEL_HEIGHT)
            .frame(Frame::new().fill(p.bg_rail).inner_margin(theme::margin(theme::SPACE_2)))
            .show(ui, |ui| self.user_panel(ui, room));
        CentralPanel::default().frame(Frame::new().inner_margin(theme::margin(theme::SPACE_4)))
            .show(ui, |ui| self.sidebar(ui, room));
    });
if wide || self.members_toggled {
    Panel::right("members").exact_size(theme::MEMBERS_WIDTH)
        .frame(Frame::new().fill(p.bg_sidebar).inner_margin(theme::margin(theme::SPACE_4)))
        .show(ui, |ui| Self::members(ui, room));
}
CentralPanel::default().frame(Frame::new().fill(p.bg_chat)).show(ui, |ui| {
    Panel::top("header").exact_size(theme::HEADER_HEIGHT)
        .frame(Frame::new().fill(p.bg_chat).inner_margin(theme::margin(theme::SPACE_4)))
        .show(ui, |ui| self.header(ui, room, wide));
    let composer = Panel::bottom("composer")
        .frame(Frame::new().fill(p.bg_chat).inner_margin(theme::margin(theme::SPACE_4)))
        .show(ui, |ui| self.composer(ui)).response.rect;
    CentralPanel::default().frame(Frame::new().fill(p.bg_chat).inner_margin(theme::margin(theme::SPACE_4)))
        .show(ui, |ui| self.conversation(ui, room));
    self.toasts(ui, room, composer);
});
```

The `Room` arm in `eframe::App::ui` calls `self.room_ui(ui, room)`
directly, with no wrapping `CentralPanel`.

**`header(ui, room, wide)`:**
- On the left, the room's title in `theme::title()` `text_strong`:
  `room.title` if present, else `format!("Room {}", room.code)`.
- When `!wide`, a right-aligned `icon_button(Glyph::Users, "Show members")`
  (or "Hide members"). It toggles `members_toggled`.
- After the panel, paint the 1px `bg_rail` line along the panel's bottom
  edge (`theme::BORDER_WIDTH`):
  `ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(theme::BORDER_WIDTH, p.bg_rail))`.

**`sidebar(ui, room)`:**
1. `section_label(ui, "Room")`. Then, in a row: the code in `Monospace`
   `text_strong`, then the copy control.
   - Normally it is `icon_button(Glyph::Copy, "Copy room code")`. On a
     click, `ui.ctx().copy_text(room.code.clone())` and set `copied_at`
     to now.
   - While `now - copied_at < COPIED_SECONDS`, draw instead
     `icon::glyph(ui, Glyph::Check, IconSize::Sm, p.success)` inside
     `ui.allocate_ui(Vec2::splat(theme::CONTROL_HEIGHT), …)`, and call
     `ui.ctx().request_repaint_after(remaining)`.
2. `add_space(SPACE_5)`, then `section_label(ui, "Now playing")`.
3. **With `room.title` set,** a card:
   `Frame::new().fill(p.bg_chat).corner_radius(theme::RADIUS_LG).inner_margin(theme::margin(theme::SPACE_3))`.
   Inside it:
   1. The title as a `Label` in `title()` style, `.truncate()`.
   2. A row:
      - `icon_button(Play/Pause, "Play"/"Pause")`, sending
        `PlaybackIntent::Play`/`Pause` exactly as today;
      - then, if both `position` and `duration` are known,
        `"{} / {}"` from `clock_text`, in `Monospace` at `Small` size
        (`RichText::new(..).monospace().size(theme::SIZE_SMALL)`) and
        `text_muted`.
   3. The progress line. Allocate `(available_width, PROGRESS_HEIGHT)`.
      Fill the track `bg_input`, then the elapsed part `accent`, both
      with `RADIUS_SM`. The elapsed width is
      `width * f32::from(progress_permille(..)) / 1000.0`. Draw it only
      when both times are known.
   4. A badge:
      - `room.mismatch`: `badge(Tone::Warning, Some(Glyph::Warning), "Doesn't match \u{2014} your player is paused")`
      - otherwise: `badge(Tone::Success, Some(Glyph::Check), "Your copy matches")`
4. **Without `room.title`,** `empty_state(ui, Glyph::File, IconSize::Md, "Nothing playing", line, |_| {})`.
   `line` depends on whether you are the host (`room.members` has an
   entry with `me && host`):
   - the host: "Share a file to start watching."
   - anyone else: "The host hasn't shared a file yet."

**`user_panel(ui, room)`:** your row is `room.members.iter().find(|m| m.me)`.
If there is none, draw nothing.
- `ui.horizontal`, holding:
  1. `avatar(AVATAR_MEMBER)`, then `presence_dot` (`Connected` when
     `room.online`, on `p.bg_rail`).
  2. A vertical block:
     - the name in `author()` `text_strong`;
     - under it, in `Small`: "Connected" in `success` when online, else
       `ui.spinner()` and "Reconnecting\u{2026}" in `warning`.
- Then, right-aligned
  (`ui.with_layout(Layout::right_to_left(Align::Center), …)`),
  `danger_icon_button(Glyph::Leave, "Leave the room")`. It sends
  `UiAction::Leave`.

**`members(ui, room)`:**
- `section_label(ui, &format!("Members \u{2014} {}", room.members.len()))`.
- For each member, a `MEMBER_ROW_HEIGHT` row with `SPACE_2` between rows:
  - `avatar(AVATAR_MEMBER)` and `presence_dot`, on `p.bg_sidebar`.
  - The name in `author()`, coloured `text` when connected and
    `text_subtle` when not. A disconnected name also gets
    `on_hover_text("Lost connection, may rejoin")`.
  - For the host, `icon::glyph(Glyph::Crown, IconSize::Sm, p.warning)`
    with the tooltip "Host". Use `ui.interact(rect, id, Sense::hover())`
    on the glyph's rect for the tooltip.
  - For your own row, "you" in `Small` `text_subtle`.
- Hovering a row gives it `bg_hover` (`RADIUS_SM`), with the `Shape::Noop`
  trick from A4.
- Keep `room.members`' order: `RoomView::members()` already puts the host
  first.

**`conversation(ui, room)`:**
- **Banners first, full width:**
  - when `!room.online`:
    `banner(Tone::Warning, Glyph::Offline, "Connection lost \u{2014} the room is paused until you're back")`
  - when `room.mismatch`:
    `banner(Tone::Warning, Glyph::Warning, "Your copy doesn't match the room's file \u{2014} your player is paused")`
  - `add_space(SPACE_2)` after each.
- **With no `room.chat` and no `room.rows`:**
  `empty_state(Glyph::Send, IconSize::Lg, "No messages yet", "Say hi \u{2014} the room code is in the sidebar.", |_| {})`.
- **Otherwise:** a `ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true)`
  over `timeline(&room.chat, &room.rows)`, with `add_space(SPACE_4)`
  between entries:
  - `Group` → `message_group(ui, name, &lines)`;
  - `System(row)` → `system_row(ui, glyph, &row.kind.text())`. The glyphs
    are:
    - `Joined` → `Users`
    - `Left` → `Leave`
    - `Dropped` → `Offline`
    - `Back` and `Rejoined` → `Check`

**`composer(ui)`** (Phase A; Phase B extends it):
- The pill:
  `Frame::new().fill(p.bg_input).corner_radius(theme::RADIUS_MD).inner_margin(theme::margin(theme::SPACE_2))`.
- Inside it, `ui.horizontal`, holding:
  1. A `TextEdit::singleline(&mut self.draft).id(composer_id).frame(Frame::NONE).hint_text("Message the room")`.
     Give it `.desired_width(ui.available_width() - reserved)`, where
     `reserved` is the width of the controls to its right:
     `theme::CONTROL_HEIGHT` for Send, plus the countdown's width when
     it shows. Use `ui.set_min_height(theme::COMPOSER_MIN_HEIGHT - 2.0 * theme::SPACE_2)`
     for the pill's height.
  2. If `chars_left(&self.draft)` is `Some(n)`: `n` with " left", in
     `Small`, `text_subtle`, or `danger` when `n == 0`.
  3. `icon_button(Glyph::Send, "Send")`.
- `composer_id` is `ui.make_persistent_id("composer")`.
- **Sending:** send on a Send click, or on
  `edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))`. After
  an Enter send, `edit.request_focus()`.
- **`draft_error`** shows under the pill in `danger` `Small`.
- **The hint text's colour:** egui draws it in the weak text colour. Only
  if that isn't `text_muted`, pass
  `RichText::new("Message the room").color(p.text_muted)` as the hint.

**`toasts(ui, room, composer: Rect)`:**
- `now = ui.input(|i| i.time)`.
- For each toast **not** in `toast_dismissed`:
  - insert `now` into `toast_seen` if absent;
  - skip it if `now - seen >= TOAST_SECONDS`;
  - otherwise collect it, and `request_repaint_after` the remaining
    time.
- Draw the collected toasts, newest last, in one
  `egui::Area::new(Id::new("toasts")).order(Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(pos2(composer.center().x, composer.top() - theme::SPACE_2))`.
  Use `SPACE_2` between toasts. The tone and glyph per §6 are:
  - `Rejected` → `Danger` with `Warning`
  - `NotConnected` → `Warning` with `Offline`
- A toast's close button (`widgets::toast` returns its response) inserts
  its id into `toast_dismissed`.

**A6. `window.rs`:**
- Replace `let mut status: Option<String> = None;` with
  `let mut log = RoomLog::new(running.session.view());`.
- In the first `ui.show(..)` and in the `after` closure, call
  `RoomScreen::new(.., &log)`.
- In `after`, first do `log.record(notice.as_ref(), session.view());`.
- Drop the `notice_text` import, and add `RoomLog`.

**A7. The styleguide example:** add a "Message groups" section and a
"System rows" section.
- **Message groups:** "Ana" with two lines, then "Bo" with one.
- **System rows:** one row per `SystemKind` glyph.
- Use `Ana`/`Bo` sample data like the rest of the example.

**A8. Snapshots** (in `snapshot_tests.rs`). Add a helper that builds a
`RoomScreen` literal. Its fields are `pub`, so no `RoomView` is needed.
The data:
- `code` `"K7Q2XM"`, the title `"Film night"`, `online: true`;
- position 12:04 of 1:30:00;
- members Ana (the host, connected) and Bo (`me`, connected);
- four chat lines: Ana ×2 within 5 minutes, then Bo, then Ana 6 minutes
  later;
- one `Joined("Bo")` row anchored before Bo's line;
- no toasts.

| Snapshot | Size | State |
|---|---|---|
| `room_wide` | 1000×640 | as above |
| `room_narrow` | 800×640 | as above: no member list, with the `Users` toggle |
| `room_narrow_members` | 800×640 | after clicking "Show members" |
| `room_offline` | 1000×640 | `online: false`, Bo disconnected: the banner, the user panel's spinner, the hollow dot |
| `room_mismatch` | 1000×640 | `mismatch: true`: the banner and the Warning badge |
| `room_empty` | 1000×640 | no chat, no rows, no title: both empty states |
| `room_toasts` | 1000×640 | toasts `Rejected("not the host")` and `NotConnected` |

Generate the references, then run `scripts/check.sh` with no variable
set, which must pass. Report Phase A, listing the PNG paths.

### Phase B: emoji

**B1. Dependency.** Add `emojis = "=0.9.1"` to the root
`[workspace.dependencies]` (next to `dirs`), and `emojis.workspace = true`
to `adapter-ui-egui`. `Cargo.lock` gains `emojis` and `phf` entries, and
nothing else.

**B2. `model.rs`:**

```rust
/// The most suggestions the `:` popup shows.
pub const EMOJI_SUGGESTIONS: usize = 8;

/// The picker grid's emoji, as shortcodes, in grid order (3 rows of 8).
pub const FREQUENT_EMOJI: [&str; 24] = [
    "joy", "rofl", "heart_eyes", "smile", "wink", "thinking", "sob", "scream",
    "+1", "-1", "clap", "pray", "wave", "eyes", "fire", "100",
    "heart", "tada", "popcorn", "skull", "sweat_smile", "grimacing", "sleeping", "partying_face",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmojiMatch { pub emoji: &'static str, pub shortcode: &'static str }

/// Suggestions for the word at the cursor: `:` then at least two shortcode
/// characters (`a–z 0–9 _ + -`, case ignored). Exact shortcodes first, then
/// prefixes, then substrings, each in `emojis::iter()` order; one entry per
/// emoji (its first matching shortcode); at most `EMOJI_SUGGESTIONS`.
#[must_use]
pub fn emoji_suggestions(word: &str) -> Vec<EmojiMatch>

/// Turns a complete `:shortcode:` that ends at `cursor` (a char index) into
/// its emoji. The opening `:` must be at the start or after whitespace, and
/// the shortcode must exist. Returns the new text and cursor.
#[must_use]
pub fn complete_shortcode(text: &str, cursor: usize) -> Option<(String, usize)>

/// The emoji for each of `FREQUENT_EMOJI`, in order.
#[must_use]
pub fn frequent_emoji() -> Vec<&'static str>
```

How `emoji_suggestions` works: it makes three passes over
`emojis::iter()` (exact, prefix, contains), and skips an emoji it has
already taken. Lowercase the query once. A query with any character
outside the set, including a second `:`, returns empty.

How `frequent_emoji` works: it uses `filter_map(emojis::get_by_shortcode)`
(`as_str`). A test asserts that its length is 24.

**Doctests:**
- `emoji_suggestions`:
  - `":sm"[0..2]` is 😃 `smiley`, 😄 `smile`;
  - the first result for `":fire"` is 🔥;
  - the first result for `":+1"` is 👍;
  - `":s"`, `"sm"`, `":smile:"` and `":zzzzq"` give empty;
  - `":heart"` gives `len() <= 8`.
- `complete_shortcode`:

  | Input | Result |
  |---|---|
  | `("hi :smile:", 10)` | `Some(("hi 😄", 4))` |
  | `(":fire:", 6)` | `Some(("🔥", 1))` |
  | `("x :smile: y", 9)` | `Some(("x 😄 y", 3))` |
  | `("a:smile:", 8)` | `None` |
  | `(":nope:", 6)` | `None` |
  | `(":smile", 6)` | `None` |

**B3. `icon.rs`:** a new `Glyph::Smiley` ("Insert an emoji"). Add it to
`ALL`, which becomes `[Glyph; 15]`:

```rust
Glyph::Smiley => {
    pen.ring(12.0, 12.0, 9.0);
    pen.dot(9.0, 10.0, 1.25);
    pen.dot(15.0, 10.0, 1.25);
    pen.arc(12.0, 12.0, 5.0, 30.0, 150.0);
}
```

**B4. `app.rs`'s composer:**
1. **Wrap the `TextEdit`:**
   ```rust
   let output = egui::CompletionPopup::new(composer_id).show(ui, text_edit, |query| {
       emoji_suggestions(query.word).into_iter()
           .map(|m| egui::Suggestion::new(m.emoji).content(format!("{}  :{}:", m.emoji, m.shortcode)))
           .collect()
   });
   ```
   The `TextEdit` must not set its own `.id` any more: `CompletionPopup`
   gives it `composer_id`. Use `output.text_edit.response` where the
   edit's response was used before.
2. **Sending:** Enter sends only when `output.accepted.is_none()`.
3. **Typing a whole shortcode:**
   - When `output.text_edit.response.changed()`, read the cursor:
     `output.text_edit.cursor_range.map(|r| r.primary.index.0)`.
   - If `complete_shortcode(&self.draft, cursor)` is
     `Some((text, at))`: set `self.draft = text`, move the cursor to `at`
     (see Context, "Setting the cursor"), and store the state under
     `composer_id`.
4. **The picker:**
   - Between the countdown and Send, add
     `icon_button(Glyph::Smiley, "Insert an emoji")`.
   - `Popup::from_toggle_button_response(&response).align(RectAlign::TOP_END).show(|ui| …)`
     draws `frequent_emoji()` in an `egui::Grid::new("emoji_grid")` of 8
     columns. Each emoji is a frameless `Button` whose text is the
     emoji in `Body` style.
   - A click inserts the emoji at the cursor:
     - Load `egui::TextEdit::load_state(ui.ctx(), composer_id)` for the
       char index. Use the end of the text when there is no state.
     - Insert at that char index: convert it to a byte index with
       `char_indices`.
     - Move the cursor to just after the emoji, and store the state.
     - Call `ui.memory_mut(|m| m.request_focus(composer_id))`.

**B5. The styleguide example:** the new glyph appears through `ALL`. Add
an "Emoji" section that shows `frequent_emoji()` as the grid, and
`emoji_suggestions(":sm")` as `emoji  :shortcode:` rows.

**B6. Snapshots,** all at 1000×640 on the A8 room:
- `room_emoji_popup`: focus the composer by its label, `type_text(":sm")`,
  then `run()`. The popup shows with boxes where the emoji would be (see
  Context).
- `room_emoji_picker`: click "Insert an emoji", then `run()`.

Also add a **behavior test** (no snapshot): type `":fire:"` into the
composer, `run()`, and assert that `harness.state().draft` is `"🔥"`.
Make `draft` `pub(crate)` if it needs to be, or add a `#[cfg(test)]`
accessor.

`scripts/check.sh` must pass. Report Phase B, listing the PNG paths.

### Phase C: markdown

**C1. `domain/src/markup.rs`** (load `domain-modeling`; doctests first).
`domain/src/lib.rs` gets `pub mod markup;`.

```rust
//! Inline chat markup: **bold**, *italic* / _italic_, `code`, ~~strike~~,
//! and bare http(s) URLs. Rendering only: the wire carries the raw text.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style { pub bold: bool, pub italic: bool, pub strike: bool, pub code: bool }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text { text: String, style: Style },
    Link { url: String },
}

/// Splits `text` into styled spans. Unmatched markers stay literal text.
#[must_use]
pub fn parse(text: &str) -> Vec<Span>

/// The text without markup: span texts and URLs joined.
#[must_use]
pub fn plain(text: &str) -> String
```

**The algorithm** is a recursive scan over `chars: &[char]` with the
current `style` and a text buffer. "Flush" means: push the buffer as a
`Text` span with the current `style` if it is non-empty, then clear it.
At position `i`, try these in order:
1. **Escape:** `\` followed by one of `` *_~`\ `` → push that next
   character literally, and `i += 2`.
2. **Code:** `` ` ``. Find the next `` ` `` at `j > i + 1`.
   - If there is one: flush, push `Text { chars[i+1..j], style with code: true }`
     with no further parsing inside, and `i = j + 1`.
   - Otherwise it is literal.
3. **URL:** `chars[i..]` starts with `https://` or `http://`, and `i == 0`
   or `chars[i-1]` is whitespace or `(`.
   - The URL ends at the next whitespace or the end of the text. Then
     trim any trailing `.,;:!?)'"` from it.
   - If anything is left after the scheme: flush, push `Link`, and set
     `i` to the end.
4. **Emphasis markers,** tried as `**`, `~~`, `*`, `_`, in that order.
   - **Opener:** `chars[i..]` starts with the marker; the character after
     it exists and is not whitespace; and for `_`, `i == 0` or
     `chars[i-1]` is not alphanumeric.
   - **Closer:** the smallest `k >= i + len + 1` where `chars[k..]` starts
     with the marker; `chars[k-1]` is not whitespace; and for `_`,
     `chars[k+len]` is absent or not alphanumeric.
   - If both are found: flush, recurse on `chars[i+len..k]` with the
     style plus the marker's flag (`**` bold, `~~` strike, `*`/`_`
     italic), and set `i = k + len`.
5. **Otherwise:** push `chars[i]` to the buffer, and `i += 1`.

At the end, flush. Do not merge spans afterwards: the tests pin the exact
output.

**Tests:**
- **Doctests on `parse`:** one success example and the literal fallback.
- **Doctests on `plain`:** `plain("**hi** _there_ https://a.b")`
  is `"hi there https://a.b"`.
- **A `#[cfg(test)]` table**, where `T` is `Text` and `L` is `Link`:

  | Input | Expected spans |
  |---|---|
  | `"plain"` | `[T("plain")]` |
  | `"**bold** text"` | `[T("bold", bold), T(" text")]` |
  | `"a *it* b"` | `[T("a "), T("it", italic), T(" b")]` |
  | `"_it_"` | `[T("it", italic)]` |
  | `"snake_case_name"` | `[T("snake_case_name")]` |
  | `"~~gone~~"` | `[T("gone", strike)]` |
  | `` "`a*b*`" `` | `[T("a*b*", code)]` |
  | `"**a *b* c**"` | `[T("a ", bold), T("b", bold+italic), T(" c", bold)]` |
  | `"2 * 3 * 4"` | `[T("2 * 3 * 4")]` |
  | `"**"` | `[T("**")]` |
  | `"*a"` | `[T("*a")]` |
  | `` "`unclosed" `` | `` [T("`unclosed")] `` |
  | `"\\*not\\*"` | `[T("*not*")]` |
  | `"see https://example.com/x."` | `[T("see "), L("https://example.com/x"), T(".")]` |
  | `"(https://a.b/c)"` | `[T("("), L("https://a.b/c"), T(")")]` |
  | `"**x** **y**"` | `[T("x", bold), T(" "), T("y", bold)]` |

**C2. `app/src/client/session.rs`** (client side): `overlay_text` cuts
`markup::plain(message.text.as_str())` instead of the raw text. Update
its doc comment.

Add a test to `session/tests.rs`, after `uf_…`:

```rust
#[tokio::test]
async fn ug_markup_is_stripped_over_the_video() -> TestResult {
    // chat_from(1, "Ana", "**hi** `x`") → shown "Ana: hi x"
}
```

**C3. `widgets::message_text`** parses with `domain::markup::parse` and
draws in `ui.horizontal_wrapped` with `item_spacing.x = 0.0`:
- **`Text`:** a `Label` with
  `RichText::new(text).text_style(TextStyle::Body).color(p.text)`, plus:
  - bold → `.family(theme::strong())`
  - italic → `.italics()`
  - strike → `.strikethrough()`
  - code → `.code()`
- **`Link`:** `ui.hyperlink(url)`.

It returns the `horizontal_wrapped` response, with hover sense. Check by
eye that a long message still wraps within the conversation.

**C4. The styleguide example:** a "Markdown" section that draws
`message_text` for `"**bold**, *italic*, `code`, ~~gone~~ and https://example.com"`.

**C5. Snapshot `room_markdown`** (1000×640): the A8 room, with Ana's
first line replaced by
`"**bold**, *italic*, `code`, ~~gone~~ and https://example.com"`.

`room_wide` doesn't change, because none of its lines contain markers.
If it does change, stop and report. Then `scripts/check.sh` must pass.

**C6. Docs.**

`docs/ui-styleguide.md`:
- **§2 Sizes:** add rows for the six new tokens in A1.
- **§4:**
  - Add `Smiley` to the glyph table: "The composer's emoji picker".
  - Mark `Users`' use as "the header's member toggle, and the join system
    row", and `Leave`'s as "Leave the room, and the left system row".
- **§5, Message list:** after "System rows", add:
  - `RoomLog` keeps them, anchored to the last `ChatSeq`;
  - join and leave are derived from the member list;
  - the glyph per kind (A5).
- **§5, Composer:** add:
  - The `:` popup (`CompletionPopup`): `:` and two characters, up to 8
    rows of `emoji  :shortcode:`. Enter and Tab accept, Esc hides.
  - A typed `:shortcode:` converts.
  - The `Smiley` picker of 24 frequent emoji.
  - Markdown: the subset in C1, rendered by `message_text`. It is
    stripped in mpv's overlay.
- **§6:** add rows:

  | Concept | Condition | Tone | Glyph | Label | Where |
  |---|---|---|---|---|---|
  | Member | joined | — | `Users` | system row "Ana joined" | Conversation |
  | Member | left | — | `Leave` | system row "Ana left" | Conversation |

- **§9:** mark the rows that step 3 fixed: ●, the "Copy" text button,
  `(host)`/`(you)`, the single status line, the red mismatch, and the
  one `CentralPanel`.
- **§10:** after "Drawing is checked by eye in the example", add:
  "Screens are pinned by snapshot tests (`src/snapshot_tests.rs`). A
  visual change regenerates them with `UPDATE_SNAPSHOTS=1`, and the
  changed PNGs are reviewed like code."
- **§11:**
  - "Steps 1–3 done (plans 022, 023, 024)."
  - Replace "with screenshots of both on Linux" with "with snapshot tests
    on Linux".

`docs/architecture.md`:
- **Decisions:**
  - Extend "Emoji in chat" with: `CompletionPopup`, `FREQUENT_EMOJI`,
    and `emojis = "=0.9.1"`.
  - Add a "Markdown in chat" decision: the subset; parsed in
    `domain::markup` (and why `domain`); rendering only; stripped in the
    overlay.
- **Decisions:** also add "The window has snapshot tests":
  - `egui_kittest` with `wgpu`, as a dev-dependency;
  - Linux only;
  - the references live in `crates/adapter-ui-egui/tests/snapshots/`;
  - `UPDATE_SNAPSHOTS=1` regenerates them, and every changed PNG is
    reviewed;
  - emoji aren't covered (no system fonts in the harness).
- **Open questions:** mark 11 answered, as in the existing ~~struck~~
  style.
- **The Crate layout row for `adapter-ui-egui`:** end it with "the setup
  screen (plan 023) and the room screen, emoji and markdown (plan 024)
  use them".

## Acceptance checks

- `scripts/check.sh` passes after each phase.
- The new doctests and tests run:
  - `cargo test -p domain markup`
  - `cargo test -p app ug_markup_is_stripped_over_the_video`
  - `cargo test -p adapter-ui-egui` (doctests on `progress_permille`,
    `chars_left`, `emoji_suggestions`, `complete_shortcode`, the
    `timeline` and `RoomLog` tests, and the `frequent_emoji` length).
- `scripts/check-windows.sh` passes.
- `grep -n notice_text -r crates/` prints nothing.
- `grep -nE 'Color32::|Margin::same\(|CornerRadius::same\(|"\\u\{25cf\}"|\(host\)|\(you\)' crates/adapter-ui-egui/src/app.rs`
  prints nothing.
- `git diff --name-only` lists only the files in "Files to touch".
  `git diff Cargo.lock` adds only `emojis` and `phf*` packages.
- `timeout 5 cargo run -p bin-client --bin cowatcher` exits 124 with no
  panic.
- `cargo test -p adapter-ui-egui snapshot` passes with no
  `UPDATE_SNAPSHOTS`. Every PNG named in steps 0.4, A8, B6 and C5 exists
  under `crates/adapter-ui-egui/tests/snapshots/`, with no `.new`,
  `.diff` or `.old` files left behind.
- **The verifier reads every PNG** and checks it against the guide.
- **A manual test by the user** covers only what snapshots can't:
  - real emoji glyphs;
  - two windows against `cargo run -p bin-server`, with join, leave,
    drop and back arriving live;
  - copy pasting the code;
  - the mpv overlay showing stripped text;
  - clicking a link opening the browser.

## Out of scope

- Item 8: "Share a file", "Stop sharing", "Open player", "Pick your copy",
  the file leaving the setup card, and any wire or server change.
- Named links `[text](url)`, headings, lists, code blocks and images.
- Clickable seeking on the progress line, and wall-clock times.
- Skin-tone selection and custom emoji.
- Remembering the member toggle between runs.
- Any change to `ChatText`, `protocol`, the server, or `handle.rs`.

## Risks / notes for the implementer

- **Panels with lines or drag handles between them.** You left
  `show_separator_line` or `resizable` at its default (`true`). Set both
  to `false` on every `Panel`.
- **The member panel appears and disappears while resizing near 900.**
  This is expected. Decide `wide` once per frame, before the panels, from
  `ui.available_width()`.
- **Enter both picks an emoji and sends.** The send check must require
  `output.accepted.is_none()`. The popup consumes Enter only the frame
  **after** it opened, so in a fast test, type `:sm`, wait a frame, then
  press Enter.
- **The cursor jumps after `:fire:` converts.** You set the cursor by
  byte index. `CCursor` counts **chars**, and so does
  `complete_shortcode`.
- **Borrow errors in `room_ui`.** Panels take `FnOnce` closures that
  borrow `self` mutably one after another, not at the same time. Keep
  `room: &RoomScreen` a separate clone, as `eframe::App::ui` already
  does with `screen`. Make the `members` drawing an associated fn that
  takes no `self`.
- **Composite emoji draw in pieces.** For example ❤️‍🔥 or a flag may
  show as several glyphs: egui has no complex text shaping. Don't work
  around it. Every emoji in `FREQUENT_EMOJI` is a single emoji or emoji
  plus FE0F.
- **The domain lints.** `domain` allows only `thiserror`, and no
  `unwrap` outside tests. The parser indexes a `Vec<char>`: use `get` or
  bounds checks, not `chars[i]` where `i` could be out of range.
- **Snapshots differ between two runs with no code change.** Something
  is time-dependent: the spinner, toasts or the copy check. Use a fixed
  number of `harness.step()` calls for that snapshot, and say so in the
  report. Don't raise the threshold to hide it.
- **`wgpu` finds no adapter in the tests.** Stop and report the error.
  Don't make the tests skip themselves.
- **Never regenerate a reference to make a failing test pass** without
  saying which PNG changed and why. The verifier reviews every changed
  PNG.
- **Don't touch the setup screen**, and don't refactor `widgets.rs`
  beyond adding `message_group`, `message_text` and `system_row`.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), one agent resumed phase by
  phase: 4 dispatches (Phase 0; fix + A; fixes + B; fix + C). That is
  about 650k subagent tokens in all (72k, 165k, 190k, 226k, each
  cumulative for its leg), 123 tool uses and about 30 minutes.
- **Verification (Opus):** after each phase, read every new or changed
  PNG and the full diff against the plan steps. Only files in "Files to
  touch" changed. Protected code (the setup screen, `send_draft`,
  `protocol`, server crates, `handle.rs`) is untouched. The only new lint
  suppression is `#[expect(clippy::struct_excessive_bools)]` on
  `markup::Style`, whose four bools the plan fixes.
- **Found in verification and sent back (all fixed by the implementer):**
  - Phase 0: the snapshots had an 8px border. `build_ui_state` wraps the
    UI in a margin. The plan's "a harness can't build an `eframe::Frame`"
    was wrong: `build_eframe` (egui_kittest feature `eframe`) draws the
    root `Ui`, like the real window.
  - Phase A: `check.sh` crashed with SIGSEGV in the test binary (the
    implementer had seen it once and called it unreproducible). Fixed
    with a `GPU` mutex serializing the harnesses. Also `room_offline`
    disconnected Ana instead of Bo.
  - Phase B: the `:` popup showed 5 of 8 suggestions, because
    `CompletionPopup` caps its height at 200px by default. Added the
    `COMPLETION_MAX_HEIGHT` token.
- **Deviations (accepted):** the theme goes in through
  `with_context_setup`, and the accessibility check is off (the setup
  inputs have no accessible names; fixing that would touch the setup
  screen). Spinner and toast screens use `run_steps(5)`. Other changes:
  - the header's vertical margin is `SPACE_2`, and its line is painted
    after the central panel;
  - `badge` wraps;
  - the composer text is centred, and the composer is found by role;
  - `allow_missing_glyphs()` lets emoji draw as boxes;
  - `message_text` zeroes `interact_size.y`, and the URL trim also drops
    `"`.
- **Plan errors:** the `build_ui_state` claim and the popup height above.
  Also "`Cargo.lock` adds only `emojis` and `phf*`" ignored Phase 0's
  test crates (egui_kittest, kittest, dify, rayon, toml, …). They are
  dev-only and expected.
- **Checks (re-run by the verifier):** `scripts/check.sh` twice, 472
  passed, 1 ignored. Also `cargo test -p domain markup`, the 16 PNGs with
  no `.new`/`.diff`/`.old` files, and the `notice_text` grep. The
  implementer reports `check-windows.sh`, the `app.rs` grep (only the
  setup screen's `server_host`) and the `timeout` run as passing.
- **Left for the user's manual test:** real emoji glyphs; two windows
  against a local server (join, leave, drop and back live); pasting the
  copied code; the mpv overlay's stripped text; links opening the browser;
  the hover highlight on message lines (no snapshot covers a hover).
