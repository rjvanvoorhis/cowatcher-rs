# Plan 021: The window asks for the server URL and passphrase, and remembers them

## Context / why

This is the first step of Roadmap item 8. The user decided it on
2026-12-13 (architecture.md, Decisions, "The window asks for the server URL
and passphrase, and remembers them"):
- The setup screen has a **Server** field and a **Passphrase** field.
- They are prefilled from the last successful connection. If there is
  none, they come from the build-time defaults (`DEFAULT_SERVER` and
  `DEFAULT_PASSPHRASE` in `bin_client::start`).
- They are saved to a small settings file in the user's config folder,
  and **only after a connection succeeds**.
- The passphrase is stored in plain text. This is accepted.
- The file is read and written by the composition root (`bin-client`).
  It is **not a port**.
- The terminal mode (`cowatcher-client`) keeps its flags and is
  unchanged.

How it works today:
- `bin_client::window::control` always connects with `DEFAULT_SERVER`
  and `DEFAULT_PASSPHRASE`.
- `start::start` connects, starts mpv, and then creates or joins, all in
  one call. So `control` cannot tell when the connection succeeded. A
  wrong room code also fails `start`, even though the server and
  passphrase were right.
- This plan splits `start` into `connect` and `enter`. `control` saves
  the settings between the two calls.

**Verified while planning (do not re-investigate):**
- **`dirs = "7.0.0"`**, published 2026-09-05, so it passes the two-week
  age rule. It depends only on `dirs-sys 0.5`.
  - `dirs::config_dir() -> Option<PathBuf>` returns `$XDG_CONFIG_HOME`
    or `~/.config` on Linux, and `{FOLDERID_RoamingAppData}`
    (`C:\Users\X\AppData\Roaming`) on Windows.
  - On Windows it calls the Known Folder API in `shell32`/`ole32`. These
    are system DLLs, so `check-windows.sh`'s DLL check still passes.
- **`egui::TextEdit::singleline(&mut s).password(true)`** exists in egui
  0.37 (`widgets/text_edit/builder.rs`). It shows dots instead of the
  text.
- **`ConnectError::WrongPassphrase`** displays as "the server refused the
  passphrase".
  - `start` already wraps connect errors as `connecting to {server}`.
  - The setup screen prints `{error:#}`.
  - So a wrong passphrase already reads "connecting to wss://…: the server
    refused the passphrase". No new error text is needed.
- **`serde` and `serde_json`** are already workspace dependencies.
  `bin-client` may use them (CLAUDE.md: `bin-*` may depend on anything).
- **The workspace `clippy.toml`** bans nothing. Only `domain` and `app`
  ban I/O, so `std::fs` and `std::os::unix` are fine in `bin-client`.

## Skills to load

`rust-idioms, testing-patterns, ports-and-adapters`

## Files to touch (and nothing else)

Client side only:
- `Cargo.toml` (workspace): add `dirs = "=7.0.0"` to
  `[workspace.dependencies]`, next to `rfd`.
- `crates/adapter-ui-egui/src/model.rs` (UI adapter):
  - `SetupForm` gets `server` and `passphrase`.
  - `Start` gets `server` and `passphrase`.
  - `SetupProblem` gets a `Server` variant.
  - Update the `validate` doctests and the unit tests.
- `crates/adapter-ui-egui/src/app.rs` (UI adapter): `App::new` takes the
  initial `SetupForm`, and the setup screen draws the two new fields.
- `crates/adapter-ui-egui/src/lib.rs` (UI adapter): `run` takes the
  initial `SetupForm`.
- `crates/bin-client/Cargo.toml`: add `dirs.workspace = true`,
  `serde.workspace = true`, and `serde_json.workspace = true`.
- `crates/bin-client/src/start.rs`: split out `connect` and `enter`;
  `start` calls both.
- `crates/bin-client/src/settings.rs` (new): `Settings`, `default_path`,
  `load`, `save`, and `initial_form`, with unit tests.
- `crates/bin-client/src/lib.rs`: `pub mod settings;` and the module doc.
- `crates/bin-client/src/window.rs`: use the form's server and
  passphrase, and save after connecting.
- `crates/bin-client/src/bin/cowatcher.rs`: load the settings, pass the
  initial form to `run`, and pass the path to `control`.
- `docs/architecture.md`: the status updates in the last step.
- `Cargo.lock`: only through cargo.

New external crate: **`dirs`**, in `bin-client` only.

There is no new port, protocol message, or workspace dependency edge.
`bin-client` already depends on `adapter-ui-egui`.

**Must NOT be modified:**
- `crates/bin-client/src/main.rs`: the terminal mode. It still calls
  `start(..)` unchanged.
- `domain`, `app`, `protocol`, and every other adapter, including
  `adapter-ws-client`.
- `event_loop.rs` and `clock.rs`.

## Steps

### 1. `adapter-ui-egui` model (`model.rs`)

`SetupForm` gets two fields. Put them after `file`:

```rust
/// The server's address (`ws://` or `wss://`).
pub server: String,
/// Empty means the server has none.
pub passphrase: String,
```

`Start` gets two fields:

```rust
/// Trimmed; starts with `ws://` or `wss://`.
pub server: String,
/// `None` when the field was empty.
pub passphrase: Option<String>,
```

Add a variant last in `SetupProblem`:

```rust
#[error("Server: enter an address starting with wss:// or ws://")]
Server,
```

In `validate`, check the server after the file, so problems are listed in
the form's order:
- Trim the server.
- It is valid when its ASCII-lowercased form starts with `"ws://"` or
  `"wss://"` **and** it is longer than that prefix.
- On failure, push `SetupProblem::Server`.
- Do **not** trim the passphrase. The terminal mode sends it as typed.
  Use `(!self.passphrase.is_empty()).then(|| self.passphrase.clone())`.
- The final `match` must also require a valid server. For example, make
  the server an `Option<String>` and match `(name, file, server)`.

Update the doctests:
- The `validate` success doctest: add
  `server: "wss://example.ts.net/ws".into()` and
  `passphrase: String::new()` to the form literal. Add an assert that
  `start.passphrase` is `None`.
- The `# Errors` doctest: the default form now also reports
  `SetupProblem::Server`. Its pattern becomes
  `[Name(_), Code(_), NoFile, Server]`.
- The second `# Errors` doctest (the `NotAFile` one): set
  `server: "ws://h/ws".into()` so it still reports only `NotAFile`.
- Add a doctest line showing that `"https://x"` gives
  `vec![SetupProblem::Server]`.

Update the unit tests (`#[cfg(test)]`):
- In the existing tests, set `server` (for example `"ws://h/ws"`) so
  each one keeps reporting what it reports today.
- `an_empty_join_form_reports_every_problem` now ends with
  `SetupProblem::Server`.
- `problems_read_as_sentences`: add an assert that the `Server` text
  starts with `"Server: "`.
- Add a table test `server_urls`. Each row gives the input and whether it
  is valid. When it is valid, also check the trimmed value in
  `Start.server`:

  | input | valid | `Start.server` |
  |---|---|---|
  | `"wss://a.ts.net/ws"` | yes | same |
  | `"  ws://127.0.0.1:7878/ws  "` | yes | `"ws://127.0.0.1:7878/ws"` |
  | `"WSS://A/ws"` | yes | `"WSS://A/ws"` (case is kept) |
  | `""` | no | |
  | `"   "` | no | |
  | `"wss://"` | no | |
  | `"https://a.ts.net/ws"` | no | |
  | `"a.ts.net"` | no | |

- Add a test `passphrase_is_kept_as_typed`:
  - `" pw "` gives `Some(" pw ")`.
  - `""` gives `None`.

### 2. `adapter-ui-egui` window (`app.rs`, `lib.rs`)

- `pub fn run(handle: UiHandle, actions: UnboundedSender<UiAction>, form:
  SetupForm) -> eframe::Result`. Move `form` into the closure and call
  `App::new(handle, actions, form)`.
- `App::new(handle, actions, form: SetupForm)` stores `form` instead of
  `SetupForm::default()`.
- Update `run`'s doc comment: `form` is what the setup screen starts with.
- `setup_ui`: after the file row and before the Start button, add:

  ```rust
  ui.separator();
  ui.horizontal(|ui| {
      ui.label("Server");
      ui.text_edit_singleline(&mut self.form.server);
  });
  ui.horizontal(|ui| {
      ui.label("Passphrase");
      ui.add(egui::TextEdit::singleline(&mut self.form.passphrase).password(true));
  });
  ```

Nothing else in `app.rs` changes. The form already lives in `App`, so
what was typed survives a failed start and "Start again".

### 3. `bin-client` start (`start.rs`)

Split `start` and keep its signature and behavior for `main.rs`:

```rust
/// A connected gateway, before mpv starts and the room is created or joined.
pub struct Connected {
    pub gateway: WsGateway,
    pub server_events: mpsc::Receiver<ServerEvent>,
}

/// Connects and says hello.
///
/// # Errors
///
/// The server can't be reached, refused the passphrase, or broke the handshake.
pub async fn connect(server: &str, passphrase: Option<&str>) -> anyhow::Result<Connected> {
    let (gateway, server_events) = WsGateway::connect(server, passphrase)
        .await
        .with_context(|| format!("connecting to {server}"))?;
    Ok(Connected { gateway, server_events })
}

/// Starts mpv, then creates or joins. On failure ... (keep the existing
/// sentence about the player being dropped and `PLAYER_EXIT_WAIT`).
pub async fn enter(connected: Connected, mpv: &MpvConfig, mode: Mode) -> anyhow::Result<Running>

pub async fn start(server, passphrase, mpv, mode) -> anyhow::Result<Running> {
    enter(connect(server, passphrase).await?, mpv, mode).await
}
```

- Move the body of today's `start` into `enter`, after its
  `WsGateway::connect` line. Destructure
  `let Connected { gateway, server_events } = connected;`.
- Give `enter` and `start` their own `# Errors` sections.
- Update the module doc to say that start-up is now connect, then enter.

### 4. `bin-client` settings (`settings.rs`, new)

```rust
//! The window's remembered connection: the server and passphrase of the
//! last successful connection, in `settings.json` in the user's config
//! folder. The passphrase is stored in plain text, which is accepted
//! (architecture.md, Decisions). Only the window uses this; the terminal
//! mode has flags.

use crate::start::{DEFAULT_PASSPHRASE, DEFAULT_SERVER};
use adapter_ui_egui::SetupForm;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub server: String,
    /// Empty means none.
    #[serde(default)]
    pub passphrase: String,
}
```

- `impl Settings { #[must_use] pub fn defaults() -> Settings }`: the
  server is `DEFAULT_SERVER`, and the passphrase is
  `DEFAULT_PASSPHRASE.unwrap_or_default()`, owned.
- `#[must_use] pub fn default_path() -> Option<PathBuf>`: returns
  `dirs::config_dir().map(|dir| dir.join("cowatcher").join("settings.json"))`.
- `pub fn load(path: &Path) -> anyhow::Result<Option<Settings>>`:
  - A missing file (`io::ErrorKind::NotFound`) gives `Ok(None)`.
  - Any other read error, or JSON that doesn't parse, gives `Err`, with
    context naming the path.
  - Use `serde_json::from_str`. Unknown fields are ignored, which is
    serde's default.
- `pub fn save(path: &Path, settings: &Settings) -> anyhow::Result<()>`:
  1. `create_dir_all` the parent.
  2. Write `serde_json::to_string_pretty` to `path.with_extension("json.tmp")`.
     - Remove any old temp file first and ignore the error. Unix's `mode`
       applies only when a file is created.
     - Open the temp file with `OpenOptions` set to `write`, `create`,
       and `truncate`.
     - Under `#[cfg(unix)]`, also set
       `std::os::unix::fs::OpenOptionsExt::mode(0o600)`.
     - Then `write_all` and `sync_all`.
  3. `std::fs::rename` the temp file onto `path`. On Windows this
     replaces the existing file.
- `#[must_use] pub fn initial_form(saved: Option<Settings>) -> SetupForm`:
  - Take `saved`, or `Settings::defaults()` if it is `None`.
  - Return `SetupForm { server, passphrase, ..SetupForm::default() }`.
- Document each `pub` function, with `# Errors` where it returns `Result`.
  These are filesystem functions, so test them in `#[cfg(test)]` with a
  temp dir, not in doctests. Use the same `temp_dir(test)` helper as
  `start.rs`'s tests (copy it).

Tests:
- `save_then_load_round_trips`: save into `dir/nested/settings.json`,
  where `nested` doesn't exist yet. `load` gives `Some` of the same value.
- `saving_again_replaces`: save A, save B, and `load` gives B. No
  `.json.tmp` file is left behind.
- `a_missing_file_is_none`.
- `garbage_is_an_error`: write `b"not json"`, and `load` is `Err`.
- `a_missing_passphrase_reads_as_empty`: write `{"server":"ws://h/ws"}`.
- `#[cfg(unix)] saved_file_is_private`: check that
  `metadata.permissions().mode() & 0o777 == 0o600`, using
  `std::os::unix::fs::PermissionsExt`.
- `initial_form_prefers_saved`: give `Some(Settings { .. })`, and the
  form has those values with an empty name and no file.
- `initial_form_falls_back_to_build_defaults`: give `None`, and
  `form.server == DEFAULT_SERVER`.

### 5. `bin-client` window controller (`window.rs`)

- `control` gets a fourth parameter, `settings_path: Option<PathBuf>`.
- `mode_for(start: Start)` returns `Mode` only. The caller must take
  `server` and `passphrase` out of `Start` first. Suggested shape: in step
  2 of the loop, destructure
  `let Start { name, join, file, server, passphrase } = start_request;`
  and change `mode_for` to take `(name, join, file)`. Alternatively, keep
  `mode_for(Start)`, have it ignore the two fields, and clone them out
  before calling it. Either way, the two existing unit tests must build a
  `Start` with the new fields and keep their assertions.
- Replace step 3 ("Start") with:

  ```rust
  // 3. Connect, remember the connection, then start mpv and enter the room.
  let connected = match connect(&server, passphrase.as_deref()).await { Ok(c) => c, Err(e) => { show_setup_error(&ui, &e); continue; } };
  if let Some(path) = &settings_path {
      let settings = Settings { server, passphrase: passphrase.unwrap_or_default() };
      if let Err(e) = settings::save(path, &settings) {
          tracing::warn!("could not save the settings: {e:#}");
      }
  }
  let mut running = match enter(connected, &mpv, mode).await { /* same Err arm as today */ };
  ```

- Remove the `DEFAULT_PASSPHRASE`, `DEFAULT_SERVER`, and `start` imports
  from `window.rs` if they become unused. Import `connect` and `enter`.
- A failed save only logs a warning. It never stops the session.
- **Never log or display the passphrase or the `Settings` value.** Log
  only the error.

### 6. `bin-client` binary (`bin/cowatcher.rs`) and `lib.rs`

- In `lib.rs`, add `pub mod settings;` and mention the settings in the
  crate doc.
- In `main`, after `init_logging`:

  ```rust
  let settings_path = settings::default_path();
  let saved = settings_path.as_deref().and_then(|path| {
      settings::load(path)
          .inspect_err(|e| tracing::warn!("ignoring the saved settings: {e:#}"))
          .ok()
          .flatten()
  });
  ```

  - If `default_path()` is `None`, log `tracing::warn!("no config folder;
    the server and passphrase won't be remembered")`.
  - Pass `settings_path` to `window::control(rx, ui.clone(), mpv,
    settings_path)`.
  - Pass `settings::initial_form(saved)` to `adapter_ui_egui::run`.

### 7. `docs/architecture.md`

- **Roadmap item 8, first bullet:** mark it **[done] (plan 021)**. Say
  that the file is `settings.json` in `dirs::config_dir()/cowatcher`.
- **Status paragraph at the top:** add "the window asks for the server
  and passphrase and remembers them (plan 021)".
- **Crate layout, `bin-client` row:** mention the window's settings file.
- **Decisions:** at the end of the existing 2026-12-13 "The window asks
  for the server URL and passphrase" bullet, add one sentence:

  > Plan 021: saved after `hello` succeeds and before the room is
  > created or joined, so a wrong room code still remembers a good
  > server; `0600` on Unix; an unreadable file is ignored with a warning.

## Acceptance checks

- `scripts/check.sh` passes. This includes the new `adapter-ui-egui`
  doctests and the new `bin-client` unit tests.
- Run `cargo test -p adapter-ui-egui` and `cargo test -p bin-client`. The
  tests named in steps 1 and 4 exist and pass.
- `scripts/check-windows.sh` passes, including the DLL check. `dirs-sys`
  must add only system DLLs.
- `git diff --stat` touches only the files listed above.
- In `Cargo.lock`, only additions: `dirs` and `dirs-sys`, plus at most
  `option-ext` and whatever `windows-sys` version `dirs-sys` 0.5 needs.
  No existing package version may change.
- `grep -n "passphrase" crates/bin-client/src/window.rs` shows no
  `tracing::` line that formats it.

## Out of scope

- Remembering the name, the last room code, or the last file.
- A "forget saved settings" button, a settings screen, and any keyring or
  encryption.
- Room creation without media, `add_media`, and the playerless session.
  These are the next steps of item 8.
- Any change to the terminal mode (`main.rs`) or its flags.
- Using eframe's own persistence feature. The decision puts the file in
  the composition root, not the UI adapter.
- The Windows zip and the deployment.

## Risks / notes for the implementer

- **`a_missing_file_is_not_a_file` and the `NotAFile` doctest** build the
  form with `..SetupForm::default()`. Once the server is checked, an empty
  server adds a `Server` problem. If either test fails with an extra
  `Server` problem, set `server` in the test. Do not relax the
  validation.
- **The final `match` in `validate`** must not build a `Start` when only
  the server is bad. Test this with a form that is valid except for the
  server, and check that you get `Err(vec![Server])`.
- **`path.with_extension("json.tmp")`** on `settings.json` gives
  `settings.json.tmp`, because `with_extension` replaces only the last
  extension. That is fine.
- **On Windows, `rename` onto an existing file** works.
  `std::fs::rename` uses `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`.
- **Tests must never touch the real config folder.** Only `default_path()`
  reads it, and no test calls it.
- **`Settings` derives `Debug`** for test asserts. Keep it out of every
  log line.
- **`std::os::unix` imports** must sit behind `#[cfg(unix)]`, or
  `check-windows.sh` fails. That applies to the import inside `save` and
  to the permissions test.
- **Window layout** is checked by hand, not by the implementer. A
  compiling `setup_ui` is enough.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 77k
  tokens, 19 tool uses, about 7 minutes. It loaded only `rust-idioms`,
  not `testing-patterns` or `ports-and-adapters`. The tests still follow
  the plan's list.
- **Verification (Opus):** read the whole diff against steps 1–7.
  - Only the listed files changed. There is no new `#[allow]` or
    `#[expect]`.
  - The passphrase is never logged. `connect_and_remember` logs only the
    save error.
  - The settings are saved after `connect` and before `enter`, and a
    failed save only warns.
  - `start` still does connect and enter for the terminal mode.
    `main.rs` is untouched.
- **Deviations, accepted:**
  - **Two private helpers in `window.rs`:** `connect_and_remember` and
    `ending_message`. Without them, `control` hit clippy's
    `too_many_lines`. Behavior is unchanged.
  - **The scheme check:** it guards the char boundary and compares with
    `eq_ignore_ascii_case`. That is equivalent to the plan's lowercase
    check and can't panic on non-ASCII input.
  - **`Cargo.lock`:** `redox_users` was also added. `dirs-sys` needs it
    only on Redox, and the plan's list missed it. `os_pipe`'s dependency
    now resolves to `windows-sys 0.101.0`, which was already in the lock.
    Both are cargo's own resolution, and no package version changed.
- **Checks (re-run here):**
  - `scripts/check.sh` passes 4/4, with 434 tests.
  - `scripts/check-windows.sh` passes clippy, build and dlls.
- **Not checked:** the window by hand (the field layout, and that the
  settings are remembered across restarts) against a real server.
