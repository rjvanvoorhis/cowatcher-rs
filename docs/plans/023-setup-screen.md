# Plan 023: The setup screen (theme wired in, `ERROR_COLOR` gone)

## Context / why

`docs/ui-styleguide.md` §11 splits the window's restyle into four plans.
Plan 022 (step 1) built `theme.rs`, `icon.rs`, `widgets.rs` and the
styleguide example. No screen uses them yet, and `run` does not call
`theme::apply`. This plan is **step 2**:
- Call `theme::apply` from `run`.
- Rebuild the setup screen as the guide's card (§5, "Screen layout:
  setup").
- Render `Starting` and `Ended` as that same card (§5, "The Connecting and
  Ended screens").
- Remove `ERROR_COLOR` everywhere, including its three uses on the room
  screen.

The rest of the room screen stays as it is until step 3.

Read `docs/ui-styleguide.md` §2, §5 (Setup, Buttons, Fields, Segmented,
Banners, the Connecting and Ended screens), §6 and §7 before starting.
CLAUDE.md requires this for any change in `adapter-ui-egui`. Where this
plan and the guide disagree, this plan wins, and step 6 fixes the guide.

**Decided while planning (do not re-decide):**
- **The Connection disclosure needs two facts the window doesn't have
  today:**
  - Whether saved settings exist. `run` gets a new `connection_open: bool`
    parameter, and `bin-client` passes `saved.is_none()`.
  - Whether the last start failed *while connecting*. `Screen::Setup`
    now carries `Option<StartFailure>`, and `StartFailure` has a
    `connecting: bool`. `bin-client/src/window.rs` sets it to `true` only
    for a failure of `connect_and_remember`. A wrong passphrase is
    refused there too, by `WsGateway::connect`'s `hello`.
- **`Ended` must say whether the session failed:**
  - It becomes `Screen::Ended { message, failed }`.
  - A normal ending is an Info banner with the `Leave` glyph, because
    `widgets::banner` requires a glyph. The guide's §6 row said "—", and
    step 6 changes it.
  - An error ending is Danger with `Warning`.
  - The "Start again" button goes away, because the form is right there.
- **Field errors use the field's own wording.** `SetupProblem`'s
  `Display` drops the `"Name: "`, `"Room code: "` and `"Server: "`
  prefixes and rewords the domain errors in the guide's voice (§7). A
  new `SetupProblem::field()` maps each problem to the field it goes
  under. Nothing outside `adapter-ui-egui` uses `SetupProblem`'s text
  (checked with grep).
- **Enter in any setup field starts**, not only in the last one, because
  which field is last depends on the disclosure. Step 6 updates §8.
- **No window size change.** The guide's 1000×640 belongs to the room
  layout (step 3). At today's 480×640 the card is 416 wide.

**Verified while planning against egui 0.37.0, in a headless scratch
program (do not re-investigate):**
- **Centering the card.** `Frame::show` lays its content out from the
  *left* of the available rect, so `vertical_centered` does not center
  a frame. What works: compute the card's rect and use
  `ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)), …)`.
  With a 300-wide card in a 480-wide panel, this gave a card at
  x 90..390.
- **Full-width buttons.** A `Button` inside
  `ui.with_layout(Layout::top_down_justified(Align::Center), …)` takes
  the full width (8..472 of 464 available). `widgets::primary_button`
  and `busy_button` are `Button`s, so wrapping them in that layout makes
  them full width.
- **A disabled parent fades its children.** `Ui::disable` multiplies the
  painter's opacity by `disabled_alpha`, and children inherit it. So
  `busy_button` must **not** sit inside the `add_enabled_ui(false, …)`
  that disables the fields while starting, or its label fades to
  ~3.7:1 again (plan 022's round-2 fix). Keep the button outside that
  block.
- **The card can be taller than the window.** With Join selected,
  Connection open, every field error showing and a banner, the card is
  about 690 points tall; the window is 640. So the backdrop holds a
  vertical `ScrollArea`. Vertical centering uses the card's height from
  the previous frame, and `ctx.request_discard` when it changes, so it
  never flashes off-center.

## Skills to load

`rust-idioms, testing-patterns`

## Files to touch (and nothing else)

Client side only:
- `crates/adapter-ui-egui/src/theme.rs`: add one constant,
  `SETUP_CARD_WIDTH`.
- `crates/adapter-ui-egui/src/model.rs`:
  - add `SetupField`, `SetupProblem::field`, `StartFailure` and
    `server_host`
  - reword `SetupProblem`'s messages
  - change `Screen::Setup` and `Screen::Ended`
  - update the tests
- `crates/adapter-ui-egui/src/lib.rs`: re-exports, and `run`'s new
  parameter and `theme::apply` call.
- `crates/adapter-ui-egui/src/app.rs`: the setup, starting and ended
  card, and the `ERROR_COLOR` replacements.
- `crates/bin-client/src/window.rs`: `StartFailure` in
  `show_setup_error`, and `Ended`'s `failed`.
- `crates/bin-client/src/bin/cowatcher.rs`: pass `connection_open`.
- `docs/ui-styleguide.md` and `docs/architecture.md` (step 6).

No new crate, dependency, feature, port, protocol message, or dependency
edge. `Cargo.toml` files and `Cargo.lock` must not change.

**Must NOT be modified:**
- `widgets.rs`, `icon.rs`, `handle.rs`, `examples/styleguide.rs`. The
  example gets no new section: size tokens such as `SIDEBAR_WIDTH` have
  none either, and `SETUP_CARD_WIDTH` follows them.
- `bin-client/src/settings.rs` (`initial_form` stays as it is).
- The room screen beyond the three `ERROR_COLOR` lines: `status_ui`'s
  `"\u{25cf} Connected"`, the "Copy" text button, `"(host)"`/`"(you)"`,
  `chat_ui`'s `input_height = 40.0`, and the window size in `run` all
  stay until step 3.

## Steps

### 1. `theme.rs`

Add this in the Sizes block, after `COMPOSER_MIN_HEIGHT`:

```rust
/// The setup card's maximum width.
pub const SETUP_CARD_WIDTH: f32 = 420.0;
```

### 2. `model.rs`

**2a. `SetupField` and the reworded `SetupProblem`.** Keep the variants.
Replace the `#[error]` strings and add `field`:

```rust
/// Which setup field a problem is shown under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupField { Name, Code, File, Server }

pub enum SetupProblem {
    #[error("{}", name_problem(.0))]
    Name(MemberError),
    #[error("{}", code_problem(.0))]
    Code(RoomCodeError),
    #[error("Choose the file to watch")]
    NoFile,
    #[error("{} is not a file", .0.display())]
    NotAFile(PathBuf),
    #[error("Enter an address starting with wss:// or ws://")]
    Server,
}

fn name_problem(e: &MemberError) -> String {
    match e {
        MemberError::EmptyName => "Enter your name".to_owned(),
        MemberError::NameControlChar => "Your name can't contain control characters".to_owned(),
        MemberError::NameTooLong { len, max } => format!("Use at most {max} characters; this has {len}"),
    }
}

fn code_problem(e: &RoomCodeError) -> String {
    match e {
        RoomCodeError::InvalidChar(c) => format!("{c:?} can't be in a room code"),
        RoomCodeError::WrongLength { found: 0 } => "Enter the room code".to_owned(),
        RoomCodeError::WrongLength { found } => {
            format!("A room code has {} characters; this has {found}", RoomCode::LEN)
        }
    }
}
```

`impl SetupProblem { #[must_use] pub fn field(&self) -> SetupField }`
returns:
- `Name` → `Name`
- `Code` → `Code`
- `NoFile` and `NotAFile` → `File`
- `Server` → `Server`

Give `field` a doctest that shows one problem and its message, for
example `SetupProblem::NoFile.field() == SetupField::File`, and
`SetupProblem::Server.to_string()` starting with `"Enter an address"`.

`validate` already pushes at most one problem per field; do not change
it. In its `# Errors` doc, change "so the window can list them all" to
"so the window can show each under its field".

**2b. `server_host`.** This is what the collapsed disclosure shows:

```rust
/// The host (and port) of a server address, for the collapsed Connection
/// row: the text after `://` up to the first `/`. `None` when that is empty.
#[must_use]
pub fn server_host(server: &str) -> Option<&str> {
    let server = server.trim();
    let rest = server.split_once("://").map_or(server, |(_, rest)| rest);
    let host = rest.split_once('/').map_or(rest, |(host, _)| host);
    (!host.is_empty()).then_some(host)
}
```

Its doctest asserts these rows:

| Input | Result |
|---|---|
| `"wss://a.ts.net/ws"` | `Some("a.ts.net")` |
| `" ws://127.0.0.1:7878/ws "` | `Some("127.0.0.1:7878")` |
| `"a.ts.net"` | `Some("a.ts.net")` |
| `"wss://"` | `None` |
| `""` | `None` |

**2c. `StartFailure` and the screens.**

```rust
/// Why the last start failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    /// As the session produced it; shown as is.
    pub message: String,
    /// Connecting (or the passphrase) failed, so the Connection section opens.
    pub connecting: bool,
}

pub enum Screen {
    /// The form; `failure` is why the last start failed.
    Setup { failure: Option<StartFailure> },
    Starting,
    Room(RoomScreen),
    /// The session ended; `failed` when it ended in an error.
    Ended { message: String, failed: bool },
}
```

`Screen::default()` becomes `Screen::Setup { failure: None }`.

**2d. Tests.**
- Replace `problems_read_as_sentences` with a table test. Each row is a
  problem, its `field()`, and its exact `to_string()`. Cover every
  `name_problem` and `code_problem` arm, including `WrongLength { found:
  0 }` → "Enter the room code" and `WrongLength { found: 3 }` → "A room
  code has 6 characters; this has 3", plus `NoFile`, `NotAFile` and
  `Server`.
- Add a `server_host` boundary test only if you need more rows than the
  doctest has.
- `an_empty_join_form_reports_every_problem` and the rest stay as they
  are.

### 3. `lib.rs`

- Add `SetupField`, `StartFailure` and `server_host` to the
  `pub use model::{…}` list.
- Give `run` a fourth parameter, `connection_open: bool`, documented as
  "whether the setup screen's Connection section starts open (there
  are no saved settings)". Pass it to `App::new`.
- In the creation closure, call `theme::apply` before building the app:

```rust
Box::new(move |cc| {
    theme::apply(&cc.egui_ctx);
    Ok(Box::new(App::new(handle, actions, form, connection_open)))
}),
```

`cc.egui_ctx` is the same context as `handle.context()`, because
`run_native_ext` gets that context. Leave the viewport size alone.

### 4. `app.rs`

Delete `ERROR_COLOR`. On the room screen, read `let p =
theme::palette(ui);` (it returns `&'static Palette`) and change only
these three uses:
- `status_ui`'s "Reconnecting…" becomes `ui.colored_label(p.warning, …)`.
  Reconnecting is Warning (§6).
- The mismatch line becomes `ui.colored_label(p.warning, …)`. A mismatch
  is Warning, not Danger (§6).
- `chat_ui`'s `draft_error` becomes
  `ui.label(RichText::new(error).text_style(TextStyle::Small).color(p.danger))`.

**New `App` state:**

```rust
/// The Connection disclosure is open.
connection_open: bool,
/// The last frame showed `Screen::Starting`.
was_starting: bool,
/// The setup card's height last frame, to center it vertically.
card_height: f32,
```

`App::new` takes `connection_open` and starts with `was_starting: false`
and `card_height: 0.0`.

**The banner at the top of the card.** Define it next to `App`:

```rust
struct CardBanner<'a> { tone: Tone, glyph: Glyph, text: &'a str }
```

**`eframe::App::ui`.** The ordering of the `was_starting` check matters:
it opens Connection only on the frame where a start has just failed
while connecting, so the user can still close it afterwards.

```rust
let screen = self.handle.screen();
if self.was_starting
    && let Screen::Setup { failure: Some(failure) } = &screen
    && failure.connecting
{
    self.connection_open = true;
}
self.was_starting = matches!(screen, Screen::Starting);
match &screen {
    Screen::Setup { failure } => {
        let banner = failure.as_ref().map(|f| CardBanner {
            tone: Tone::Danger, glyph: Glyph::Warning, text: &f.message,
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
        self.setup_screen(ui, Some(CardBanner { tone, glyph, text: message }), false);
    }
    Screen::Room(room) => {
        egui::CentralPanel::default_margins().show(ui, |ui| self.room_ui(ui, room));
    }
}
```

**`setup_screen`: the backdrop, the scrolling, and the centered card.**

```rust
fn setup_screen(&mut self, ui: &mut egui::Ui, banner: Option<CardBanner<'_>>, starting: bool) {
    let p = theme::palette(ui);
    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg_rail).inner_margin(theme::margin(theme::SPACE_6)))
        .show(ui, |ui| {
            let viewport = ui.available_height();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(((viewport - self.card_height) / 2.0).max(0.0));
                let avail = ui.available_rect_before_wrap();
                let width = avail.width().min(theme::SETUP_CARD_WIDTH);
                let rect = egui::Rect::from_min_size(
                    egui::pos2(avail.center().x - width / 2.0, avail.top()),
                    egui::vec2(width, avail.height()),
                );
                let card = ui
                    .scope_builder(
                        UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)),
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
```

The `/ 2.0` halves a length; it is not a size token.

**`setup_card`: the card's contents, top to bottom (§5).**

```rust
fn setup_card(&mut self, ui: &mut egui::Ui, banner: Option<CardBanner<'_>>, starting: bool) {
    let p = theme::palette(ui);
    if let Some(banner) = banner {
        widgets::banner(ui, banner.tone, banner.glyph, banner.text);
        ui.add_space(theme::SPACE_4);
    }
    ui.label(RichText::new("Watch together").text_style(TextStyle::Heading).color(p.text_strong));
    ui.label(RichText::new("Start a room or join one with its code.").color(p.text_muted));
    ui.add_space(theme::SPACE_4);
    let mut submit = ui.add_enabled_ui(!starting, |ui| self.setup_fields(ui)).inner;
    ui.add_space(theme::SPACE_5);
    // Outside the disabled block: a disabled parent would fade busy_button's label.
    ui.with_layout(Layout::top_down_justified(Align::Center), |ui| {
        if starting {
            let _ = widgets::busy_button(ui, "Connecting\u{2026}");
        } else {
            let label = if self.form.join { "Join room" } else { "Create room" };
            submit |= widgets::primary_button(ui, None, label).clicked();
        }
    });
    if submit && !starting {
        self.start();
    }
}
```

**`setup_fields`.** It returns `true` when Enter was pressed in a field.
- Read `let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));`
  once, at the top. A single-line `TextEdit` loses focus on Enter, so
  for each field response, `submit |= response.lost_focus() && enter;`.
- Look up each field's error with
  `self.problems.iter().find(|problem| problem.field() == field).map(ToString::to_string)`,
  computed into locals **before** any `&mut self.form` borrow. Pass each
  one as `.as_deref()`.

In order:
1. `let _ = widgets::segmented(ui, &mut self.form.join, &[(false, "Create a room"), (true, "Join a room")]);`
   then `add_space(SPACE_4)`.
2. `widgets::field(ui, "Your name", &mut self.form.name, FieldKind::Text, name_error)`.
3. Only when `self.form.join`: `add_space(SPACE_4)`, then
   `field(ui, "Room code", &mut self.form.code, FieldKind::Mono, code_error)`.
   Create mode draws **no** code field.
4. `add_space(SPACE_4)`, then `self.file_row(ui, file_error)` (below).
5. `add_space(SPACE_4)`, then the disclosure row:
   ```rust
   ui.horizontal(|ui| {
       let glyph = if self.connection_open { Glyph::ChevronDown } else { Glyph::ChevronRight };
       if widgets::ghost_button(ui, Some(glyph), "Connection").clicked() {
           self.connection_open = !self.connection_open;
       }
       if !self.connection_open && let Some(host) = server_host(&self.form.server) {
           ui.label(RichText::new(host).text_style(TextStyle::Monospace).color(p.text_subtle));
       }
   });
   ```
6. Only when `self.connection_open`:
   - `add_space(SPACE_2)`
   - `field(ui, "Server", &mut self.form.server, FieldKind::Mono, server_error)`
   - `add_space(SPACE_4)`
   - `field(ui, "Passphrase", &mut self.form.passphrase, FieldKind::Secret, None)`

Each field's Enter counts toward `submit`.

**`file_row(&mut self, ui, error: Option<&str>)`.** Move the
dropped-file handling here, and apply it only `if ui.is_enabled()` (no
drops while starting). Then:

```rust
ui.vertical(|ui| {
    ui.spacing_mut().item_spacing.y = theme::SPACE_1; // like `field`'s error gap
    ui.horizontal(|ui| {
        if widgets::secondary_button(ui, Some(Glyph::File), "Choose file\u{2026}").clicked()
            && let Some(path) = rfd::FileDialog::new().pick_file()
        {
            self.form.file = Some(path);
        }
        match self.form.file.as_deref().and_then(Path::file_name) {
            Some(name) => ui.add(egui::Label::new(RichText::new(name.to_string_lossy()).color(p.text)).truncate()),
            None => ui.label(RichText::new("or drop a file here").color(p.text_subtle)),
        };
    });
    if let Some(error) = error {
        ui.label(RichText::new(error).text_style(TextStyle::Small).color(p.danger));
    }
});
```

**`start`.** This is the old Start button's body, plus one rule: a
`Server` problem opens Connection, or its error would be hidden.

```rust
fn start(&mut self) {
    match self.form.validate(Path::is_file) {
        Ok(start) => {
            self.problems.clear();
            self.send(UiAction::Start(start));
            self.handle.show(Screen::Starting);
        }
        Err(problems) => {
            if problems.iter().any(|problem| problem.field() == SetupField::Server) {
                self.connection_open = true;
            }
            self.problems = problems;
        }
    }
}
```

Delete the old `setup_ui`, the `Screen::Starting` spinner row, and the
`Ended` arm's label and "Start again" button. Starting a new session
from `Ended` works because `window::control` is back at "wait for a
start" by then.

### 5. `bin-client`

**`window.rs`:**
- `show_setup_error(ui, error, connecting: bool)` shows
  `Screen::Setup { failure: Some(StartFailure { message: format!("{error:#}"), connecting }) }`.
  Its three callers pass:
  - the `mode_for` failure: `false`
  - `connect_and_remember`: `true`
  - `enter`: `false`
- Replace `ending_message` with `fn ended_screen(outcome: Result<Ending,
  SessionError>) -> Screen`. It returns `Screen::Ended { message,
  failed }`, with the same messages and `tracing` lines as today, and
  `failed` is `true` only for `Err`. The call site becomes
  `ui.show(ended_screen(outcome))`, and it must still come **after** the
  `window_closed` check.
- Import `StartFailure`.
- Add a table test for `ended_screen`. Each row is an outcome and the
  expected message and `failed`:
  - `Ok(Ending::PlayerClosed)` → `"The player was closed, so you left the room."`, `false`
  - `Ok(Ending::Interrupted)` → `"You left the room."`, `false`
  - `Err(SessionError::Player(PlayerError::Exited))` → `"The session ended: the player has exited"`, `true`

  `PlayerError` is `app::client::ports::PlayerError`.

**`bin/cowatcher.rs`:**
- Compute `let connection_open = saved.is_none();` **before**
  `settings::initial_form(saved)` moves `saved`.
- Pass it as `run`'s fourth argument.

### 6. Docs

**`docs/ui-styleguide.md`:**
- §2, rule 1: drop the parenthetical about `ERROR_COLOR`.
- §2 Sizes: add a row, `SETUP_CARD_WIDTH` | 420 | The setup card's
  maximum width.
- §5, Screen layout: setup:
  - Say the card is centered both ways, and the backdrop scrolls when
    the window is shorter than the card.
  - Say the disclosure is a `ghost_button` with the chevron.
  - Say a `Server` problem opens the disclosure.
  - Change "Today's `SetupProblem` list can map each problem to its
    field" to name `SetupProblem::field()`.
- §6:
  - The "Session ended normally" row's glyph becomes `Leave`.
  - Delete "Today's window draws it in `ERROR_COLOR`, and that changes."
- §8 Keyboard: "Enter in any setup field starts."
- §9: change the intro to say these were in plan 020's window, that plan
  023 removed `ERROR_COLOR`, the radio buttons, the disabled code field,
  the problem list and the OS-theme row, and that the rest go in step 3.
- §11: "Steps 1 and 2 done (plans 022, 023)."

**`docs/architecture.md`:** the Crate layout row for `adapter-ui-egui`
ends with "theme, glyphs, and widgets per `docs/ui-styleguide.md` (plan
022); the setup screen uses them (plan 023), the room screen not yet".

## Acceptance checks

- `scripts/check.sh` passes.
- The new doctests run: `cargo test -p adapter-ui-egui --doc server_host`
  and `cargo test -p adapter-ui-egui --doc SetupProblem`.
- `cargo test -p bin-client ended_screen` passes.
- `scripts/check-windows.sh` passes.
- `grep -n ERROR_COLOR -r crates/` prints nothing.
- `grep -nE 'Color32::|Margin::same\(|CornerRadius::same\(' crates/adapter-ui-egui/src/app.rs`
  prints nothing.
- `git diff --quiet -- Cargo.lock crates/adapter-ui-egui/src/widgets.rs crates/adapter-ui-egui/src/icon.rs crates/adapter-ui-egui/src/handle.rs crates/adapter-ui-egui/examples crates/bin-client/src/settings.rs`
  succeeds, and `git status` lists only the files above.
- `timeout 5 cargo run -p bin-client --bin cowatcher` opens the window
  without a panic (exit 124 from `timeout` is expected). The look is
  checked by the verifier with screenshots, against a local server, in
  these states:
  - Create and Join
  - field errors
  - Connection open, and closed with its host
  - a refused passphrase (the banner, and Connection reopened)
  - Starting
  - Ended

## Out of scope

- The room screen's layout, the user panel, the member list, message
  groups, system rows, the composer, toasts, the window size and minimum
  (step 3).
- A disclosure widget in `widgets.rs`, AccessKit expanded/collapsed
  state on the disclosure, and remembering the disclosure between runs.
- Mapping a join refusal (for example an unknown room code) to the code
  field. It stays in the banner.
- Any change to `SetupForm`, `validate`'s rules, `initial_form`, or the
  settings file.

## Risks / notes for the implementer

- **The card hugs the left edge.** You placed the `Frame` directly in
  the panel or in `vertical_centered`. It must go inside the
  `scope_builder` with the computed `max_rect` (see Context).
- **The button isn't full width.** It must be inside
  `with_layout(Layout::top_down_justified(Align::Center), …)`. Don't
  add a width parameter to the widgets.
- **The "Connecting…" label looks faded.** The busy button ended up
  inside the `add_enabled_ui(false, …)` block. Move it out.
- **The window keeps repainting, or the card jumps.** The
  `request_discard` must only fire when the height changes (the epsilon
  test). Don't call `request_repaint` instead: it shows one frame
  off-center.
- **Borrow errors in `setup_fields`.** Compute the four error strings
  into locals before the first `&mut self.form…` borrow. In
  `setup_screen`, `p` is `&'static` and `banner` moves through
  `FnOnce` closures (`CentralPanel::show`, `ScrollArea::show`,
  `scope_builder` and `Frame::show` all take `FnOnce`), so no clones
  are needed.
- **Unused responses.** `segmented`, `busy_button` and the buttons are
  `#[must_use]` functions (egui's `Response` itself is not), so use
  `let _ =` where their response is unused, as the example does.
  `field` and `banner` are not `#[must_use]`.
- **Connection opens again every frame after a failure.** The
  `was_starting` update must come *after* the check, as in the sketch.
- **Don't "fix" the room screen's other anti-patterns** (●, "Copy",
  `(host)`, `40.0`, the window size). Step 3 replaces them all at once.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip: about 84k
  tokens, 15 tool uses and 3 minutes. No follow-up was needed.
- **Verification (Opus):** read the whole diff against steps 1–6.
  - Only the listed files changed. `Cargo.toml`s, `Cargo.lock`,
    `widgets.rs`, `icon.rs`, `handle.rs`, the example and `settings.rs`
    are untouched.
  - No new `#[allow]`/`#[expect]`.
  - The room screen changed only in the three `ERROR_COLOR` lines.
  - `ended_screen` still runs before the `window_closed` check, as
    `ending_message` did, and the screen is shown only after it.
- **Deviations (accepted):** a private `App::problem_text(field)` helper
  replaces the four inline lookups (same behavior), and `cargo fmt`
  reflowed the plan's sketches. No scope creep.
- **Checks (re-run by the verifier):** all passed.
  - `scripts/check.sh`: 438 passed, 1 ignored.
  - The `server_host` and `SetupProblem` doctests and `ended_screen`.
  - `scripts/check-windows.sh`.
  - Both greps print nothing, and the protected-paths `git diff --quiet`
    succeeds.
  - `timeout` on the `cowatcher` run exits 124 with no panic.
- **Visual check:** not done in this session. There was no screenshot
  tool, and a `request_screenshot` harness like plan 022's needs
  temporary code inside the crate (`App` is crate-private) and a local
  server. The look of the eight states in the acceptance list is
  unverified.
- **After verification (user request, hand-made by the verifier):**
  - The room screen's Copy, Play/Pause and Leave are now glyph-only
    `icon_button`/`danger_icon_button`s, ahead of step 3.
  - `Copy` is redrawn as a clipboard and `Leave` as an open door with
    an arrow out.
  - `scripts/check.sh` passes.
- **Visual check, follow-up:** the user wants permanent screenshot tests,
  not throwaway harnesses. Plan 024's Phase 0 adds `egui_kittest`
  snapshots of the six setup states, and these stand in for this plan's
  screenshot check.
