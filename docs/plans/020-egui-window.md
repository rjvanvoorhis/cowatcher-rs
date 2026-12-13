# Plan 020: The window (`adapter-ui-egui` and the `cowatcher` binary)

## Context / why

This is Roadmap item 6's window. The user decided its shape (architecture.md,
Decisions, "The window's shape"):
- **Two binaries.** `cowatcher` is the window, with no console on
  Windows. `cowatcher-client` stays the terminal mode.
- **Picking the file:** "Choose file…" opens the native dialog (`rfd`),
  and dropping a file on the window also works.
- **The window shows:**
  - Join or create.
  - Members: host, you, connected or not.
  - Chat.
  - A status line: connected or reconnecting, the room code with a Copy
    button, the latest notice, and a file-mismatch warning.
  - Play/Pause and the room's position.
- **On Windows the window mode logs to a file** next to the `.exe`.

Plan 019 prepared `bin-client`. It provides:
- **`bin_client::start::start(..)`:** connect, start mpv, then create or
  join, returning `Running`.
- **`wait_for_player_exit`.**
- **`event_loop::run(.., inputs, .., shutdown, after)`,** which takes
  `ClientInput`s from any front end and calls
  `after(&session, Option<Notice>)` after each handled input, ticks
  included (about once a second).
- **`ClientSession::room_position()`.**

This plan adds the UI adapter crate and the second binary that wires it.

**Verified while planning (do not re-investigate):**
- **Versions.** `eframe` 0.38.0 was published 2026-12-01, which is under
  the two-week age rule, so pin **`eframe = "=0.37.0"`** (2026-10-15).
  Pin **`rfd = "=0.18.0"`** (2026-11-07).
  - `rfd` 0.18's default features are `xdg-portal` and `wayland`, with no
    GTK, so a Linux build needs no `-dev` packages.
  - `eframe` 0.37's default renderer is `wgpu` (Direct3D/Vulkan).
  - Keep both crates' default features.
- **A probe built on this Windows host** (MSVC, pinned 1.100.1,
  `+crt-static`) with eframe 0.37.0 and rfd 0.18.0, as a
  `windows_subsystem = "windows"` release binary:
  - It linked a 14.4 MB `.exe`.
  - `llvm-objdump -p` lists only Windows system DLLs (user32, gdi32,
    dxgi, dwrite, opengl32, uiautomationcore, ole32, shell32, and so on).
    There is no `vcruntime` or `api-ms-win-crt-*`, so
    `scripts/check-windows.sh`'s DLL check passes.
  - The first build took about 2.5 minutes.
- **eframe 0.37 API** (read from the crate source):
  - `trait App { fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame); /* optional: fn logic(&mut self, ctx: &egui::Context, frame: &mut Frame) */ }`.
    `ui` is the required method. There is no `update`.
  - `eframe::run_native_ext(app_name: &str, options: NativeOptions, egui_ctx: Option<egui::Context>, app_creator: AppCreator) -> eframe::Result`.
    It uses the given `Context`.
  - `AppCreator` is `Box<dyn FnOnce(&CreationContext) -> Result<Box<dyn App>, DynError>>`.
- **egui 0.37 API:**
  - `egui::Context` is `Clone + Send + Sync` (asserted in egui), and has
    `request_repaint()` and `copy_text(String)`.
  - Dropped files are `ctx.input(|i| i.raw.dropped_files.clone())`, a
    `Vec<Arc<dyn egui::DroppedFile + Send + Sync>>`. Get the path with the
    trait method `.path() -> &Path`, which needs the `DroppedFile` trait in
    scope.
- **Threads:** eframe runs on the **main thread**. The session runs on a
  tokio multi-thread runtime that `main` builds by hand. The UI talks to
  it over an unbounded channel of `UiAction`s. The session side publishes
  a `Screen` snapshot into a shared `Arc<Mutex<Screen>>` and calls
  `ctx.request_repaint()`.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `rust-idioms`, `domain-modeling`
(for the form validation's "return all problems" rule)

## Files to touch (and nothing else)

- `Cargo.toml` (workspace): add `eframe = "=0.37.0"`, `rfd = "=0.18.0"`
  and `adapter-ui-egui = { path = "crates/adapter-ui-egui" }` to
  `[workspace.dependencies]`.
- **`crates/adapter-ui-egui/`** (new): adapter, client, driving.
  - `Cargo.toml`.
  - `src/lib.rs`, `src/model.rs`, `src/handle.rs`, `src/app.rs`.
- `crates/bin-client/Cargo.toml`: add `adapter-ui-egui.workspace = true`,
  plus `[[bin]] name = "cowatcher" path = "src/bin/cowatcher.rs"`.
- `crates/bin-client/src/lib.rs`: add `pub mod window;`.
- `crates/bin-client/src/window.rs` (new): the session controller for the
  window.
- `crates/bin-client/src/bin/cowatcher.rs` (new): the window binary's
  `main`.
- `scripts/check-windows.sh`: the DLL step checks both `.exe`s.
- `Cargo.lock`: updated by cargo for the new crates. This is expected.
- `docs/architecture.md`: the sections in step 6.

**New external crates:** `eframe` and `rfd`, in `adapter-ui-egui` only.
**New dependency edge:** `bin-client` to `adapter-ui-egui`.
`adapter-ui-egui` depends on `app`, `domain`, `eframe`, `rfd`, and `tokio`
(the `sync` feature only). No new port and no protocol change.

**Must NOT be modified:** `domain`, `app`, `protocol`, every other
adapter, `bin-server`, `bin-e2e`, `crates/bin-client/src/main.rs` (the
terminal binary), `event_loop.rs`, and `start.rs`. If you need something
from them, stop and report.

## Steps

### 1. Workspace and crate skeleton

- **The workspace `Cargo.toml` entries** as listed above. `members =
  ["crates/*"]` already picks up the new crate.
- **`crates/adapter-ui-egui/Cargo.toml`:**
  - `description = "Client window (egui/eframe): join or create, members, chat, playback"`.
  - The workspace package fields and `[lints] workspace = true`.
  - Dependencies: `app`, `domain`, `eframe`, `rfd`, `thiserror` (all
    `.workspace = true`), and `tokio = { workspace = true, features = ["sync"] }`.

### 2. `adapter_ui_egui::model` (pure, fully tested)

No egui types in this module.

```rust
/// What the window asks the session side to do.
pub enum UiAction {
    /// Create (no `join`) or join a room with this file.
    Start(Start),
    /// Play, pause, or chat (`ClientInput::Request(..)`/`Chat(..)`).
    Input(ClientInput),
    /// Leave the room (the window stays open).
    Leave,
}

pub struct Start { pub name: DisplayName, pub join: Option<RoomCode>, pub file: PathBuf }

/// The setup form as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupForm { pub name: String, pub join: bool, pub code: String, pub file: Option<PathBuf> }

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]  // thiserror.workspace = true (already a workspace dependency)
pub enum SetupProblem {
    Name(MemberError),                 // "Name: {0}"
    Code(RoomCodeError),               // "Room code: {0}", only when `join`
    NoFile,                            // "Choose the file to watch"
    NotAFile(PathBuf),                 // "{path} is not a file"
}

impl SetupForm {
    /// Every problem at once (none when valid). `is_file` is passed in so this stays pure.
    pub fn validate(&self, is_file: impl Fn(&Path) -> bool) -> Result<Start, Vec<SetupProblem>>
}
```

**`Screen`,** what the window shows:

```rust
pub enum Screen { Setup { error: Option<String> }, Starting, Room(RoomScreen), Ended { message: String } }
```

`Default` is `Setup { error: None }`.

**`RoomScreen`,** a snapshot built from the session's accessors:

```rust
pub struct RoomScreen {
    pub code: String,
    pub members: Vec<MemberRow>,      // join order
    pub chat: Vec<ChatLine>,          // the view's chat, oldest first
    pub online: bool,
    pub playing: bool,                // the active item's phase is Playing
    pub position: Option<Millis>,
    pub duration: Option<Millis>,     // the active item's duration
    pub title: Option<String>,        // the active item's title
    pub mismatch: bool,               // an active item exists and isn't the local file
    pub status: Option<String>,       // the latest notice text
}
pub struct MemberRow { pub name: String, pub host: bool, pub me: bool, pub connected: bool }
pub struct ChatLine { pub name: String, pub text: String }

impl RoomScreen {
    pub fn new(view: &RoomView, online: bool, position: Option<Millis>,
               active_is_local: bool, status: Option<String>) -> RoomScreen
}
```

- `title` and `duration` come from the `MediaItem` in `view.media()`
  whose fingerprint is the active one.
- `connected` is `view.is_connected(id)`.

**Helpers:**
- `pub fn notice_text(notice: &Notice) -> Option<String>`. `Chat` gives
  `None`, because the chat list shows it. The others give:
  - `Rejected`: "The server refused: {message}"
  - `MediaMismatch`: "The room switched to a different file; your player is held paused"
  - `ConnectionLost`: "Connection lost; reconnecting… (paused)"
  - `Rejoined`: "Reconnected"
  - `NotConnected`: "Not connected; that wasn't sent"
  - `MemberDropped`: "{name} lost their connection"
  - `MemberBack`: "{name} is back"
- `pub fn clock_text(at: Millis) -> String` gives `m:ss` under an hour and
  `h:mm:ss` from one hour on. Seconds are floored.

**Tests** (doctests on the public items, `#[cfg(test)]` for tables):
- **`validate`:**
  - A valid create gives `join: None`.
  - A valid join with `"k7q-2xm"` gives `RoomCode` `K7Q2XM`.
  - An empty form with `join: true` gives *all four* kinds at once where
    they apply: `Name`, `Code` and `NoFile` for an empty form.
  - A missing file gives `NotAFile`.
  - With `join: false` the code is ignored.
- **`clock_text` boundaries:**
  - `0` gives `0:00`.
  - `59_999` gives `0:59`.
  - `60_000` gives `1:00`.
  - `3_599_999` gives `59:59`.
  - `3_600_000` gives `1:00:00`.
  - `5_400_000` gives `1:30:00`.
- **`RoomScreen::new`** on a view from `RoomViewParts`:
  - The host, me and connected flags (including a disconnected member).
  - `playing` true and false.
  - The title and duration.
  - `mismatch` when an active item exists but `active_is_local` is false,
    and not when there is no active item.
- **`notice_text`:** one row per variant.

### 3. `adapter_ui_egui::handle` and `::app`

**`handle.rs`:**

```rust
/// Shared between the window and the session side. Cheap to clone.
#[derive(Clone)]
pub struct UiHandle { ctx: egui::Context, screen: Arc<Mutex<Screen>> }
impl UiHandle {
    pub fn new() -> Self                       // egui::Context::default(), Screen::default()
    pub fn show(&self, screen: Screen)         // store, then ctx.request_repaint()
    pub(crate) fn screen(&self) -> Screen      // a clone of the current screen
    pub(crate) fn context(&self) -> egui::Context
}
```

- Lock with the same poison-tolerant pattern as
  `adapter-ws-server/src/events.rs`'s `lock`.
- Derive `Clone` on `Screen`, `RoomScreen` and so on as needed.

**`app.rs`:** `struct App { handle: UiHandle, actions: UnboundedSender<UiAction>, form: SetupForm, problems: Vec<SetupProblem>, draft: String, draft_error: Option<String> }`,
implementing `eframe::App::ui`. Lay the window out with `egui::Panel` and
`CentralPanel` as the API allows, inside the `ui` method. Screens:

- **Setup:**
  - A "Your name" text field.
  - "Create a room" and "Join a room" radio buttons.
  - A "Room code" field, enabled only when joining.
  - The file row:
    - "Choose file…" calls `rfd::FileDialog::new().pick_file()`
      (blocking; that is fine on the UI thread).
    - Show the chosen path's file name.
    - A dropped file, the first in `raw.dropped_files`, also sets
      `form.file`.
  - A "Start" button. It runs `form.validate(Path::is_file)`:
    - On `Ok`, send `UiAction::Start` and call `handle.show(Screen::Starting)`.
    - On `Err`, show each problem in red.
  - Show `error` from the `Setup` screen in red at the top: the reason the
    last start failed.
  - The form keeps its contents across failures and back from `Ended`.
- **Starting:** a spinner and "Connecting…".
- **Room:**
  - **Top status line:**
    - "● Connected" or "Reconnecting…".
    - "Room {code}" with a "Copy" button (`ctx.copy_text`).
    - `status`, if any.
    - When `mismatch`: "Your file doesn't match the room's; your player
      is held paused".
  - **Playback row:**
    - The title.
    - One button that is "Pause" when `playing` and "Play" otherwise. It
      sends `Input(ClientInput::Request(PlaybackIntent::Pause/Play))`.
    - `clock_text(position) / clock_text(duration)` when both are known.
  - **Members list:** the name, "(host)", "(you)", and a dim "(disconnected)"
    when `!connected`.
  - **Chat:**
    - A scroll area that sticks to the bottom, showing `name: text`.
    - A single-line input. Enter or "Send" parses with `ChatText::parse`:
      - `Ok` sends `Input(ClientInput::Chat(text))` and clears the
        draft.
      - `EmptyText` does nothing.
      - Any other error shows inline and keeps the draft.
  - **A "Leave" button,** which sends `UiAction::Leave`.
- **Ended:** the message, plus "Start again", which calls
  `handle.show(Screen::Setup { error: None })`.

A failed `actions.send` (the session side has stopped) is ignored. The
window stays open.

**`lib.rs`:**

```rust
pub use handle::UiHandle;
pub use model::{...public model types...};

/// Opens the window and runs it on this (the main) thread until it is closed.
pub fn run(handle: UiHandle, actions: UnboundedSender<UiAction>) -> eframe::Result {
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default()
        .with_title("Cowatcher").with_inner_size([480.0, 640.0]).with_drag_and_drop(true), ..Default::default() };
    eframe::run_native_ext("Cowatcher", options, Some(handle.context()),
        Box::new(move |_cc| Ok(Box::new(App::new(handle, actions)))))
}
```

If a builder method is named differently in 0.37, use the 0.37 name
(check the crate source under `~/.cargo/registry/src/*/egui-0.37.0` or
`eframe-0.37.0`). Drag and drop must be enabled.

### 4. `bin-client` (client composition root)

1. **`Cargo.toml`:** add the dependency, plus

   ```toml
   [[bin]]
   name = "cowatcher"
   path = "src/bin/cowatcher.rs"
   ```

   Keep `[lib]` and the `cowatcher-client` bin.
2. **`src/window.rs`:** the controller.

   ```rust
   /// Drives sessions for the window until it closes (the action channel ends).
   pub async fn control(mut actions: mpsc::UnboundedReceiver<UiAction>, ui: UiHandle, mpv: MpvConfig)
   ```

   Loop:
   1. **Wait for a start.** Wait for `UiAction::Start(start)`, ignoring
      other actions. Return when the channel ends.
   2. **Build the mode.**
      - With `join: Some(code)`: `Mode::Join(JoinRequest { code, name, file })`.
      - Otherwise: `Mode::Create(CreateRequest { name, title: title_for(&file)?, file })`.
      - Put this in a private `fn mode_for(start: Start) -> anyhow::Result<Mode>`
        and unit-test it.
      - On `Err`, `ui.show(Setup { error: Some(format!("{e:#}")) })` and
        continue.
   3. **Start.** Call
      `start::start(DEFAULT_SERVER, DEFAULT_PASSPHRASE.filter(|p| !p.is_empty()), &mpv, mode)`.
      On `Err`, show it on `Setup` the same way and continue.
   4. **Run the session.**
      - Show the first `RoomScreen` (built as in `after` below).
      - Create an `inputs` channel (`mpsc::channel(16)`) and
        `let mut window_closed = false;`.
      - Call `event_loop::run(&mut session, &mut server_events, &mut player_events, &mut inputs_rx, TICK, shutdown, after)`.
      - **`shutdown`** is an `async` block that loops on
        `actions.recv().await`:
        - `Input(i)` gives `inputs_tx.send(i).await` (ignore errors).
        - `Leave` returns.
        - `Start(_)` is ignored.
        - `None` sets `window_closed = true` and returns.
      - **`after`** is
        `|session, notice| { if let Some(text) = notice.as_ref().and_then(notice_text) { status = Some(text); } ui.show(Screen::Room(RoomScreen::new(session.view(), session.is_online(), session.room_position(), session.active_is_local(), status.clone()))); }`.
      - `TICK` is 1 s, as in the terminal binary.
   5. **End the session.**
      - The message:
        - `Ok(Ending::PlayerClosed)`: "The player was closed, so you left
          the room."
        - `Ok(Ending::Interrupted)`: "You left the room."
        - `Err(e)`: `format!("The session ended: {e}")`.
      - Log it at info, or at warn for the error case.
      - `session.leave().await`, then `wait_for_player_exit(&mut player_events).await`.
      - If `window_closed`, return. Otherwise
        `ui.show(Screen::Ended { message })` and loop.
3. **`src/bin/cowatcher.rs`:**

   ```rust
   //! `cowatcher`: the window. On Windows it has no console; it logs to a
   //! file next to the executable (`cowatcher.log`, replaced each run).
   #![cfg_attr(windows, windows_subsystem = "windows")]
   ```

   `main() -> anyhow::Result<()>`:
   1. **Logging.**
      - The log file is `std::env::current_exe()?.parent()`, joined with
        `cowatcher.log`. Fall back to `std::env::temp_dir()`.
      - `File::create` it, then
        `tracing_subscriber::fmt().with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))).with_ansi(false).with_writer(Mutex::new(file)).init()`.
      - If the file can't be created, use `std::io::sink`.
   2. **mpv:** `MpvConfig { program: mpv_program(exe_dir), ..MpvConfig::default() }`.
   3. **The runtime:**
      `tokio::runtime::Builder::new_multi_thread().enable_all().build()?`,
      an unbounded action channel, `UiHandle::new()`, and
      `let controller = runtime.spawn(window::control(rx, ui.clone(), mpv));`.
   4. **The window:** `adapter_ui_egui::run(ui, tx)` blocks until the
      window closes. On `Err`, log it and convert it with
      `anyhow::anyhow!("{e}")`.
   5. **Shutdown.** The sender was moved into `run` and is dropped when it
      returns, so `control` sees the channel end, leaves the room, and lets
      mpv quit. Wait for it:
      `runtime.block_on(async { let _ = tokio::time::timeout(Duration::from_secs(5), controller).await; });`.
4. **Tests:** `window.rs`'s `mode_for` gets unit tests:
   - A create gives the file stem as the title.
   - A join keeps the code.

   Everything else in `window.rs` needs real adapters. Leave it to the
   manual check.

### 5. `scripts/check-windows.sh`

- The `dlls` step checks **both**
  `target/$target/release/cowatcher-client.exe` and
  `target/$target/release/cowatcher.exe`.
- Loop over the two names inside `no_runtime_dlls`, and print the
  offending `.exe` with its DLLs.
- The `build` step already builds every binary of `-p bin-client`.
- Change nothing else.

### 6. `docs/architecture.md`

- **Crate layout:**
  - The `adapter-ui-egui` row: "(the window: setup, room, members,
    chat, playback; a driving adapter; `UiHandle` + `UiAction` + `Screen`)"
    [done], first version.
  - The `bin-client` row: `cowatcher` (window) [done].
- **Decisions,** a new bullet "**The window runs on the main thread and the
  session on tokio**" (plan 020). It covers:
  - eframe on the main thread, and a hand-built multi-thread runtime.
  - The `UiAction` channel in, and the `Screen` snapshot out (rebuilt in
    `after` after every input, ticks included).
  - The shared `egui::Context` passed to `run_native_ext` for repaints.
  - Closing the window leaves the room.
  - The log file.
  - Pinned `eframe =0.37.0` (0.38 was too new) and `rfd =0.18.0`
    (xdg-portal, no GTK).
  - The model module is pure and tested; rendering is checked by hand.
- **Roadmap item 6:** the window is done (first version). The zip and
  deployment are still to do.
- **Users and deployment:** mention that the partner double-clicks
  `cowatcher.exe`.

## Acceptance checks

- `bash scripts/check.sh` passes all four steps.
- `cargo test -p adapter-ui-egui` runs the model tests and doctests from
  step 2.
- `cargo test -p bin-client` includes the `mode_for` tests. The old tests
  are unchanged.
- `cargo build -p bin-client --release` produces both `cowatcher.exe` and
  `cowatcher-client.exe`.
- `bash scripts/check-windows.sh` on this Windows host gives `pass`
  clippy, `pass` build, and `pass` dlls, with both `.exe`s checked. The
  first run takes several minutes; use a 600 000 ms timeout.
- **Smoke run:**
  - Start `target/release/cowatcher.exe` in the background and wait about
    5 s. `cowatcher.log` must exist next to it and the process must still
    be running (no panic at startup). Then stop it.
  - The log may only have a startup line; that is fine. mpv is not
    installed here, so a start would fail. Don't try to click through the
    UI.
- `git diff --stat` touches only the files listed. `Cargo.lock` changes
  only for the new crates.

## Out of scope

- The Windows zip (packaging, fetching `mpv.exe`), deployment, an icon,
  and an installer.
- Seeking from the window, host media selection, adding media, and
  settings or preferences.
- Persisting the name or last room code.
- Changing the terminal binary.
- Embedding video in the window.
- Open questions 4, 7 and 10.

## Risks / notes for the implementer

- **egui API names drift between versions.** When something doesn't
  compile, read the 0.37 source in the cargo registry rather than guessing
  from memory. `App::ui` (not `update`) and `run_native_ext` are
  confirmed.
- **The `shutdown` future captures `&mut actions` and `&mut window_closed`,**
  and `after` captures `&mut status` and `&ui`. All of these are borrowed
  only for the duration of the `run` call, so read `window_closed` after it
  returns.
- **`control`'s future must be `Send`** for `runtime.spawn`. Don't hold a
  `MutexGuard`, `Rc` or `Cell` across an `.await`. If `Send` errors appear
  around `after`, check what the closure captures.
- **`windows_subsystem` and `main` errors:** with no console, returning
  `Err` from `main` shows nothing. Log the error before returning it.
- **Don't block the UI thread on the runtime.** The UI only sends on an
  unbounded channel and reads the shared screen. Don't `block_on`
  anything inside `ui`.
- **Pedantic clippy on UI code** often fires `too_many_lines`. Split the
  screens into functions (`setup_ui`, `room_ui`, and so on) rather than
  adding `#[allow]`. No `#[allow]` or `#[expect]` without an explicit
  reason; report any you add.
- **The first release build is slow** (wgpu). Give builds long timeouts.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 130k
  tokens, 34 tool uses, about 21 minutes.
- **Verification (Opus):** read `window::control` and
  `src/bin/cowatcher.rs` against the plan.
  - Closing the window ends cleanly whether it was waiting for a start or
    in a session: the shutdown future sees the closed channel, the session
    leaves, and mpv is given time to quit.
  - A failed start returns to the setup screen with the error.
  - `main` logs errors before returning them.
  - There is no `#[allow]` or `#[expect]` in the new code.
  - `Cargo.lock` only adds packages (373). I compared name/version pairs:
    nothing existing was removed or changed. The deleted lines are only
    reflowed dependency lists.
- **Deviations, accepted:**
  - A single `CentralPanel` with sections instead of several panels.
  - `CentralPanel::show` (`show_inside` is deprecated in 0.37).
  - No `DroppedFile` import was needed.
  - `UiHandle: Default`.
  - Extra derives on the model types.
- **Checks (re-run here):**
  - `scripts/check.sh` passes 4/4, with 424 tests.
  - `scripts/check-windows.sh` passes clippy, build and dlls, with both
    `.exe`s checked.
  - The implementer's smoke run: `cowatcher.exe` stays up, writes
    `cowatcher.log`, and does not panic.
- **Not checked:** using the window by hand (layout, the dialog, drag and
  drop, Enter to send) against a real mpv and server.
