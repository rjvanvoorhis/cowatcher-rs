# Plan 019: A shared client library and a front-end-neutral event loop

## Context / why

The window comes next, as a second binary, `cowatcher`, in `bin-client`
(architecture.md, Decisions, "The window's shape": two binaries, because
hiding the Windows console needs `unsafe`). Plan 020 adds the window. This
plan prepares `bin-client` so both binaries share one start-up path and
one event loop. The terminal behavior does not change.

Today everything lives in `crates/bin-client/src/main.rs` (`cowatcher-client`):
- **Start-up:** `watch` connects the gateway, starts mpv, then creates or
  joins.
- **`event_loop::run`:** reads stdin chat lines as `String`s and parses
  them itself, then logs notices through `report`.

The window needs two different things:
- **Inputs from the UI:** play, pause and chat, as `ClientInput`s, not
  stdin text.
- **A hook after every handled input,** to refresh what the window shows:
  members, presence, chat, online status, position.

**What changes:**
- **The library:** `bin-client` gains a library target, `bin_client`.
  Shared code moves there: the clock, the event loop, the build-time
  defaults, `mpv_program`, `title_for`, `Mode`, and a `start` function.
- **The event loop** takes `inputs: Receiver<ClientInput>` and an
  `after(&session, Option<Notice>)` callback. Parsing stdin into
  `ClientInput::Chat` moves into the terminal binary's stdin thread, and
  notice printing moves into `main.rs`.
- **The session** gains `room_position()`: the room's current position
  for the window's readout, computed from the active item's playback
  state, the clock offset, and the local clock. That is the same
  arithmetic drift correction uses.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `rust-idioms`

## Files to touch (and nothing else)

- `crates/app/src/client/session.rs`: app, client. Add `room_position()`
  and its doctest.
- `crates/bin-client/Cargo.toml`: add a `[lib]` section (`path = "src/lib.rs"`).
  Nothing else; no dependency changes.
- `crates/bin-client/src/lib.rs` (new) and `src/start.rs` (new). The
  composition-root library.
- `crates/bin-client/src/clock.rs` and `src/event_loop.rs`: move under the
  library. The event loop's signature changes.
- `crates/bin-client/src/main.rs`: the terminal binary, now thin.
- `docs/architecture.md`: the sections in step 5.

No new port, protocol message, dependency edge, or external crate.

**Must NOT be modified:** `domain`, `protocol`, every adapter, `bin-e2e`,
`bin-server`, the workspace `Cargo.toml`, and `Cargo.lock`.

## Steps

### 1. `app::client::session` (client)

```rust
/// The room's position now, by the local clock and the offset estimate:
/// what the window shows. `None` without an active item or before the
/// first pong.
#[must_use]
pub fn room_position(&self) -> Option<Millis> {
    let offset = self.offset?;
    let active = self.view.active()?;
    Some(active.playback().position_at(offset.to_server(self.clock.now())))
}
```

The doctest is built like the existing `handle` doctests:
1. Join a room whose active item is playing from `Millis(0)` since
   `ServerInstant(50_000)`.
2. Feed one `Pong` so an offset exists. With the `ManualLocalClock` at
   `LocalInstant(1_000)`, as in the other doctests, a pong with
   `sent: 1_000` and `server: 50_000` gives offset 49 000.
3. Advance the local clock by 10 000 and assert `Some(Millis(10_000))`.
4. Also show `None` before any pong.

Use the real values from the setup you build. The rule being shown is
"local now plus offset, then `position_at`".

### 2. `bin-client` library (client composition root)

1. **`Cargo.toml`:** add

   ```toml
   [lib]
   path = "src/lib.rs"
   ```

   Keep the `[[bin]] cowatcher-client` entry.
2. **`src/lib.rs`:**
   - The crate doc says the code is shared by the `cowatcher-client`
     (terminal) and, from plan 020, `cowatcher` (window) binaries.
   - `pub mod clock; pub mod event_loop; pub mod start;`
3. **`src/start.rs`.** Move these here from `main.rs`, unchanged:
   - `DEFAULT_SERVER` and `DEFAULT_PASSPHRASE`, now `pub const`.
   - `mpv_program`, now `pub`, with its four tests.
   - `title_for`, now `pub`, with its tests.
   - `PLAYER_EXIT_WAIT`.

   Then add:

   ```rust
   /// What to do once connected.
   pub enum Mode { Create(CreateRequest), Join(JoinRequest) }

   /// A started session and its two event streams.
   pub struct Running {
       pub session: ClientSession<WsGateway, MpvPlayer, MonotonicLocalClock>,
       pub server_events: mpsc::Receiver<ServerEvent>,
       pub player_events: mpsc::Receiver<PlayerEvent>,
   }

   /// Connects, starts mpv, and creates or joins. On failure the player is
   /// already dropped and mpv has been given `PLAYER_EXIT_WAIT` to quit.
   pub async fn start(server: &str, passphrase: Option<&str>, mpv: &MpvConfig, mode: Mode)
       -> anyhow::Result<Running>

   /// Waits (at most `PLAYER_EXIT_WAIT`) for mpv to quit after the player was dropped.
   pub async fn wait_for_player_exit(player_events: &mut mpsc::Receiver<PlayerEvent>)
   ```

   - The body of `start` is today's code from `main` and `watch`:
     1. `WsGateway::connect(..)`, with context `connecting to {server}`.
     2. `MpvPlayer::start(mpv)`, with context `starting mpv`.
     3. `ClientSession::create` or `join`, with contexts `creating the
        room` / `joining the room`, using `SampledFingerprinter` and
        `MonotonicLocalClock::new()`.
   - If create or join fails, the gateway and player are dropped (they
     were moved into the failed call). Call
     `wait_for_player_exit(&mut player_events)` before returning the
     error, as `main` does today after `watch`.
   - Printing "Room code: …" and "Joined room …", and the mismatch warning,
     stay in `main.rs` (step 4). `start` prints nothing.
4. **`src/event_loop.rs`** (moved). Change `run` to:

   ```rust
   pub async fn run<G, P, C>(
       session: &mut ClientSession<G, P, C>,
       server_events: &mut mpsc::Receiver<ServerEvent>,
       player_events: &mut mpsc::Receiver<PlayerEvent>,
       inputs: &mut mpsc::Receiver<ClientInput>,
       tick: Duration,
       shutdown: impl Future<Output = ()>,
       mut after: impl FnMut(&ClientSession<G, P, C>, Option<Notice>),
   ) -> Result<Ending, SessionError>
   ```

   - **`inputs`** replaces `chat_lines`. It carries what a front end asks
     for (`Request`, `SelectMedia`, `Chat`). When it closes, stop polling
     it (today's `chat_open` flag, renamed `inputs_open`) and keep going.
   - **Keep the `select!` order:** shutdown, server, player, inputs, tick.
   - **After every successful `handle`:** call `after(session, notice)`,
     including when `notice` is `None`, so a window can refresh on ticks
     too. Errors behave as today: `PlayerError::Exited` gives
     `Ending::PlayerClosed`, and anything else is `Err`.
   - **Remove from this file:** `report` and `print_chat`, which move to
     `main.rs`, and the `ChatText` parsing, which moves to the stdin
     thread.
   - **Tests:** adapt the existing tests to the new signature, using an
     `inputs` channel and an `after` that records notices into a `Vec`.
     Add:
     - `after_sees_every_handled_input`: a `Tick` and a server `Chat`
       event give `after` calls with `None` and with `Some(Notice::Chat(..))`.
     - `closed_inputs_keep_the_loop_running`, if no existing test covers
       a closed chat channel. Adapt it if one does.
5. **`src/clock.rs`:** move it unchanged; `pub` where `start` and the
   binaries need it.

### 3. `crates/bin-client/src/main.rs` (terminal binary)

It keeps `Args`, `mode(&Args) -> anyhow::Result<Mode>` (now building
`bin_client::start::Mode`), its arg tests, tracing setup, and these
moved-in helpers:
- `print_chat`.
- `report(&Notice)`, unchanged.
- **`stdin_inputs()`,** which replaces `stdin_lines`. The thread reads
  lines, parses each with `ChatText::parse`, and sends
  `ClientInput::Chat(text)`. It skips `EmptyText` silently and logs any
  other parse error with `tracing::warn!("not sent: {e}")`. The parsing
  logic is the same as before, just earlier.

`main`:
1. Parse the args and the mode, check the file, and build the `MpvConfig`.
   This is unchanged, except that `mpv_program` and the defaults come from
   `bin_client::start`.
2. Call `start(...)`.
3. Print the code or "Joined", the mismatch warning, the member list, and
   the chat history as today.
4. Run `event_loop::run(&mut running.session, .., &mut stdin_inputs(), TICK, ctrl_c, |_, notice| if let Some(n) = notice { report(&n) })`.
5. Call `session.leave()`, then `wait_for_player_exit`, and log the ending
   as today.

The terminal user's experience must be identical.

### 4. Run the checks

`bash scripts/check.sh`. It also runs `check-deps.py`, which must still
accept `bin-client` with a library target. If it rejects it, stop and
report; don't edit the script.

### 5. `docs/architecture.md`

- **Crate layout, `bin-client` row:** "a library (`bin_client`: start-up,
  event loop, clock, build-time defaults) shared by its binaries;
  `cowatcher-client` (terminal) [done], `cowatcher` (window) [next]".
- **Decisions, plan 009's event-loop bullet** (the one about one
  `tokio::select!` per iteration): add a sentence. Since plan 019 the loop
  takes `ClientInput`s from any front end (stdin lines parsed in the
  terminal binary, or the window) and calls `after(&session, notice)`
  after each handled input, so each front end renders in its own way.
- **Ports or session paragraph:** the UI reads `room_position()` too.

## Acceptance checks

- `bash scripts/check.sh` passes all four steps.
- `cargo test -p bin-client` runs the moved tests (`mpv_program`,
  `title_for`, args, event loop) plus the new event-loop test(s).
- `cargo test -p app --doc room_position` passes.
- `cargo build -p bin-client` still produces `cowatcher-client` and no
  other binary.
- `git diff --stat` touches only the files listed. `main.rs` ends up
  noticeably shorter.

## Out of scope

- The window, `adapter-ui-egui`, and the `cowatcher` binary (plan 020).
- Changing any terminal output or behavior.
- `tracing` to a file.

## Risks / notes for the implementer

- **The `after` closure borrows `session` immutably while `run` holds
  `&mut session`.** Call it only after `handle` returns, as
  `after(&*session, notice)`. The mutable borrow from `handle` has ended
  by then.
- **Generic `after` in the existing tests:** if type inference struggles
  with `|_, _| {}`, annotate the closure's parameters or write a small
  `fn noop<G, P, C>(_: &ClientSession<G, P, C>, _: Option<Notice>) {}`.
- **`Running`'s concrete types:** `MpvPlayer` and `WsGateway` are the real
  adapters. That is fine in a composition-root library. Don't make
  `start` generic.
- **Module paths in moved tests:** `use super::*` keeps working inside the
  moved modules. Tests that move from `main.rs` to `start.rs` go with
  their functions.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 2 round-trips, about 91k
  tokens in total, 23 tool uses, about 12.5 minutes.
- **Verification (Opus):** read `start`, the event loop's `after` call,
  and the terminal `main` against the plan.
  - `start` waits for mpv to exit when create or join fails.
  - `after(&*session, notice)` runs after each handled input.
  - The terminal flow is preserved.
  - There is no new `#[allow]` or `#[expect]`, and nothing outside "Files
    to touch" changed.
- **Round-trip 2:** moving the parsing into the stdin thread had dropped
  the tests for empty and over-long chat lines. The implementer extracted
  `chat_input(line)` in `main.rs` and added 3 tests.
- **Deviations, accepted:**
  - `#[must_use]`, `Default` and `# Errors` docs were added because the
    modules are now `pub` in a library (pedantic clippy).
  - The `MpvConfig` is built before connecting; this has no visible
    effect.
- **Checks (re-run here):** `scripts/check.sh` passes 4/4, with 408 tests.
- **Not checked:** running the terminal binary against a real server and
  mpv (there is no mpv here). Its behavior rests on reading the code and on
  the tests.
