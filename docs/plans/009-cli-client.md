# Plan 009: minimal command-line `bin-client` on Linux

## Context / why

Roadmap item 4 (architecture.md, Roadmap): a `cowatcher-client` binary
that wires the real `WsGateway` (plan 007), `MpvPlayer` (plan 008), and a
production `LocalClock` into `app::client::session::ClientSession`. It
lets the two users try real sync over the NZ link before any GUI. The
user controls playback in the mpv window (space, arrow keys). Those
actions reach the session as `PlayerEvent`s, so the CLI needs no
playback commands of its own.

Read first:
- `crates/app/src/client/session.rs`: `ClientSession::{create, join,
  handle, leave, view}`, `ClientInput`, `Notice`, `SessionError`,
  `CreateRequest`, `JoinRequest`, `INITIAL_PINGS`, and `PING_INTERVAL`
  (10 s).
- architecture.md, Decisions: "one `ClientSession` per joined room,
  driven by one input enum", "Connecting is not part of `SessionGateway`",
  "`leave` closes the socket quietly", and "mpv exiting ends the player's
  event channel".

Decisions made with the user for this plan. The verifier records them in
architecture.md; the implementer does not.
1. **No `--join` means create.** `cowatcher-client --name Ana --file
   film.mkv` creates a room and prints its code. Adding `--join CODE`
   joins that room instead. Only a client can create a room, so a
   join-only CLI could never be used.
2. **The fingerprint is a stopgap, `size:<bytes>`**, computed by a
   `SizeFingerprinter` in `bin-client`. It is replaced by
   `adapter-fingerprint` in roadmap 5. It lives in the bin like
   `bin-server`'s `ServerIds` and `MonotonicClock`: it implements a port
   and belongs to no adapter yet.

Facts the plan relies on (verified; don't re-derive them):
- `WsGateway::connect(url) -> Result<(WsGateway, mpsc::Receiver<ServerEvent>), ConnectError>`.
  `connect` installs the rustls provider itself. After `leave`, or once
  the gateway is dropped, the receiver ends with **no** `Disconnected`
  event. A lost connection first sends `ServerEvent::Disconnected`, then
  the channel ends.
- `MpvPlayer::start(&MpvConfig) -> Result<(MpvPlayer, mpsc::Receiver<PlayerEvent>), StartError>`.
  `MpvConfig { program, extra_args: Vec<OsString>, socket_path: Option<PathBuf> }`
  implements `Default`. When the `MpvPlayer` is dropped, its task sends
  `quit`, waits up to 2 s (`QUIT_TIMEOUT`, crate-private) for mpv, kills
  it if needed, and removes the socket file. Only then does the event
  receiver yield `None`. If `main` returns before that, the runtime drops
  the task and leaves `/tmp/cowatcher-mpv-<pid>-0.sock` behind, so `main`
  drains the receiver first (step 5).
- `ClientSession::handle(ClientInput::PlayerExited)` returns
  `Err(SessionError::Player(PlayerError::Exited))`.
  `handle(ClientInput::Server(ServerEvent::Disconnected))` returns
  `Err(SessionError::Gateway(GatewayError::Disconnected))`. A
  `player.status()` call that hits a dead mpv during any input also
  returns `PlayerError::Exited`.
- `RoomCode::parse` already strips `-` and whitespace and uppercases its
  input: `"k7q-2xm"` parses.
- clap 4.6 (verified in a scratch crate): `#[arg(long = "mpv-arg",
  allow_hyphen_values = true)] mpv_args: Vec<OsString>` parses both
  `--mpv-arg=--vo=null` and `--mpv-arg --ao=null` as `["--vo=null",
  "--ao=null"]`.
- tokio: `select!` over `Receiver::recv`, `Interval::tick`, and
  `signal::ctrl_c()` builds with features `rt-multi-thread, macros,
  signal, time, sync`. All three are cancel-safe.
- `tokio::signal::ctrl_c()` replaces the default SIGINT behavior for the
  rest of the process once it is first polled. Before that, Ctrl-C kills
  the process outright, which is fine during startup.
- Doctests don't run for a binary crate. Tests in `bin-client` are
  `#[cfg(test)]` modules, as in `crates/bin-server/src/clock.rs`.
- Binaries build to `target/debug/cowatcher-server` and
  `target/debug/cowatcher-client`.

**A deviation from the Decisions text, on purpose:** the "one input enum"
decision says `bin-client` merges the sources "into one mpsc channel".
This plan merges them with one `tokio::select!` per loop iteration
instead. The result is the same single ordered stream of `ClientInput`s
for `handle`, without forwarding tasks or a third channel. That is the
idiomatic choice (CLAUDE.md: idiomatic Rust wins). The verifier updates
the wording.

## Skills to load

`ports-and-adapters, rust-idioms, testing-patterns`

## Files to touch (and nothing else)

| Path | Crate / side | Change |
|---|---|---|
| `Cargo.toml` (root) | workspace | add the workspace entry `adapter-player-mpv = { path = "crates/adapter-player-mpv" }` (first crate to depend on it) |
| `crates/bin-client/Cargo.toml` (new) | bin, client | manifest (step 1) |
| `crates/bin-client/src/clock.rs` (new) | bin, client | `MonotonicLocalClock` (step 2) |
| `crates/bin-client/src/fingerprint.rs` (new) | bin, client | `SizeFingerprinter` (step 3) |
| `crates/bin-client/src/event_loop.rs` (new) | bin, client | `Ending`, `run` (step 4) |
| `crates/bin-client/src/main.rs` (new) | bin, client | `Args`, `Mode`, `main`, `watch`, helpers (step 5) |
| `Cargo.lock` | workspace | regenerated by cargo |

**New dependency edges (authorized):** `bin-client` -> `app`, `domain`,
`adapter-ws-client`, `adapter-player-mpv`. External crates for
`bin-client`, all of them already workspace dependencies: `tokio`,
`clap`, `anyhow`, `tracing`, `tracing-subscriber`. **No new port, no
protocol message, and no change to `domain`, `app`, `protocol`, or any
adapter.** `SizeFingerprinter` and `MonotonicLocalClock` implement
existing ports.

Do NOT modify: `domain`, `app` (ports, session, and fakes are final),
`protocol`, any `adapter-*`, `bin-server`, `bin-e2e`, `scripts/`,
`CLAUDE.md`, `docs/architecture.md`, or `.claude/`.

## Steps

### 1. Manifests

Root `Cargo.toml`, `[workspace.dependencies]`: add
`adapter-player-mpv = { path = "crates/adapter-player-mpv" }` after the
`adapter-ws-client` line.

`crates/bin-client/Cargo.toml`:

```toml
[package]
name = "bin-client"
description = "Composition root for the Cowatcher client (command line)"
version.workspace = true
edition.workspace = true
license.workspace = true

[[bin]]
name = "cowatcher-client"
path = "src/main.rs"

[dependencies]
app.workspace = true
domain.workspace = true
adapter-ws-client.workspace = true
adapter-player-mpv.workspace = true
tokio = { workspace = true, features = ["rt-multi-thread", "macros", "signal", "time", "sync", "fs"] }
clap.workspace = true
anyhow.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true

[lints]
workspace = true
```

### 2. `clock.rs`: production `LocalClock`

Mirror `crates/bin-server/src/clock.rs` exactly, with `LocalClock` and
`LocalInstant` in place of `ServerClock` and `ServerInstant`. Use the
module doc `//! Production client clock.` and name the struct
`MonotonicLocalClock`. Give it the same `start: Instant` field, the same
`new()`, and
`LocalInstant(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))`.
Add the same `reads_never_go_backwards` test. It must be monotonic:
`ClientSession::on_pong` drops any sample whose receive time is before
its send time.

### 3. `fingerprint.rs`: stopgap `MediaFingerprinter`

```rust
//! Stopgap media fingerprint until `adapter-fingerprint` (roadmap 5): the
//! file's size. Byte-identical copies always match; a different file of
//! the same size would too, which the real fingerprint fixes.

use app::client::ports::{FingerprintError, MediaFingerprinter};
use domain::media::MediaFingerprint;
use std::path::Path;

/// Fingerprints a file as `size:<bytes>`.
#[derive(Debug)]
pub struct SizeFingerprinter;

impl MediaFingerprinter for SizeFingerprinter {
    async fn fingerprint(&self, path: &Path) -> Result<MediaFingerprint, FingerprintError> {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|e| FingerprintError(format!("{}: {e}", path.display())))?;
        MediaFingerprint::parse(&format!("size:{}", metadata.len()))
            .map_err(|e| FingerprintError(e.to_string()))
    }
}
```

The port declares `fn fingerprint(..) -> impl Future<..> + Send`.
Implementing it with `async fn` works as long as the future is `Send`.
It is, and `WsGateway` does the same.

Tests (`#[cfg(test)] mod tests`, `#[tokio::test]`):
- Write 1 234 bytes to
  `std::env::temp_dir().join(format!("cowatcher-size-fp-{}", std::process::id()))`,
  fingerprint it, and assert `as_str() == "size:1234"`. Remove the file.
- A path that doesn't exist returns `Err(FingerprintError(_))`, and the
  message contains the path.

### 4. `event_loop.rs`: the session loop

```rust
//! Feeds the session its inputs (server events, player events, a timer
//! tick) until the player closes, the user interrupts, or the session fails.

use app::client::ports::{LocalClock, MediaPlayer, PlayerError, ServerEvent, SessionGateway};
use app::client::session::{ClientInput, ClientSession, Notice, SessionError};
use domain::echo::PlayerEvent;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};

/// How a session ended without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// The mpv window was closed (or mpv exited).
    PlayerClosed,
    /// `shutdown` completed (Ctrl-C).
    Interrupted,
}

/// Runs `session` until it ends. Each loop iteration picks exactly one
/// input and hands it to `handle`; `handle` itself is never inside the
/// `select!`, so no half-handled input is ever cancelled.
pub async fn run<G, P, C>(
    session: &mut ClientSession<G, P, C>,
    server_events: &mut mpsc::Receiver<ServerEvent>,
    player_events: &mut mpsc::Receiver<PlayerEvent>,
    tick: Duration,
    shutdown: impl Future<Output = ()>,
) -> Result<Ending, SessionError>
where
    G: SessionGateway + Sync,
    P: MediaPlayer + Sync,
    C: LocalClock + Sync,
{
    let mut shutdown = pin!(shutdown);
    let mut ticks = interval(tick);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let input = tokio::select! {
            biased; // deterministic: shutdown first, then server, player, tick
            () = &mut shutdown => return Ok(Ending::Interrupted),
            // A channel that ends without `Disconnected` still means the connection is gone.
            event = server_events.recv() => ClientInput::Server(event.unwrap_or(ServerEvent::Disconnected)),
            event = player_events.recv() => event.map_or(ClientInput::PlayerExited, ClientInput::Player),
            _ = ticks.tick() => ClientInput::Tick,
        };
        match session.handle(input).await {
            Ok(Some(notice)) => report(&notice),
            Ok(None) => {}
            Err(SessionError::Player(PlayerError::Exited)) => return Ok(Ending::PlayerClosed),
            Err(e) => return Err(e),
        }
    }
}

fn report(notice: &Notice) {
    match notice {
        Notice::Rejected(rejection) => tracing::warn!("the server refused a request: {rejection}"),
        Notice::MediaMismatch { active } => tracing::warn!(
            "the room switched to another file ({active}); your player is held paused"
        ),
    }
}
```

Notes:
- `PlayerExited` goes through `handle`, as requested, and `handle` turns
  it into `PlayerError::Exited`. The `match` maps *every*
  `PlayerError::Exited` to `PlayerClosed`, including one that a
  `status()` call hits mid-input while mpv is dying. Closing the window
  is a normal exit, not an error.
- `match` on `Notice` with no `_` arm (`rust-idioms`).
- Never poll a receiver again after it returns `None`. The loop never
  does: both `None` cases end the loop on the next `handle`.

Tests (`#[cfg(test)] mod tests`, `#[tokio::test]`), using `app::testing`
fakes (`FakeGateway`, `FakePlayer`, `FixedFingerprinter`,
`ManualLocalClock`, `GatewayCall`). Build the session the way the
`ClientSession::join` doctest in `session.rs` does: a joiner view (member
2, host 1, revision 4, one item `film` of 5 400 000 ms, active and paused
at 0). Use `Arc<FakeGateway>` and `Arc<ManualLocalClock>` so the test
keeps handles to both, and start the clock at `LocalInstant(1_000)`. Each
test creates its own `mpsc::channel(8)` pairs and **keeps the senders it
doesn't close alive** (bind them to `_server_tx` and so on, not `_`).
Otherwise two channels end at once and the outcome depends on branch
order.
1. `player_channel_closing_ends_with_player_closed`: drop the player
   sender, keep the server sender, and set `tick` to 1 h. Expect
   `Ok(Ending::PlayerClosed)`. The first `interval` tick fires at once;
   that is harmless.
2. `server_channel_closing_is_disconnected`: drop the server sender, keep
   the player sender. Expect
   `Err(SessionError::Gateway(GatewayError::Disconnected))`.
3. `shutdown_ends_with_interrupted`: `shutdown = std::future::ready(())`.
   Expect `Ok(Ending::Interrupted)`.
4. `ticks_drive_pings`: after `join`, `clock.set(LocalInstant(11_000))`
   (exactly `PING_INTERVAL` after the join's ping burst at 1 000). Run
   with `tick = 10 ms` and `shutdown = tokio::time::sleep(200 ms)`. Expect
   `Ok(Interrupted)`. `gateway.calls()` must hold exactly
   `INITIAL_PINGS + 1` `GatewayCall::Ping`s, and the last call must be
   `Ping(LocalInstant(11_000))`. Only one extra ping is sent, because
   `last_ping` moves to 11 000.

### 5. `main.rs`: arguments, wiring, exit

```rust
//! `cowatcher-client`: watch a file with others. Creates a room (and
//! prints its code), or joins one with `--join CODE`. Playback is
//! controlled in the mpv window.

mod clock;
mod event_loop;
mod fingerprint;
```

**Arguments** (`clap` derive):

```rust
/// Watch a video together: without --join, creates a room and prints its code.
#[derive(Parser, Debug)]
#[command(name = "cowatcher-client")]
struct Args {
    /// The server's WebSocket URL.
    #[arg(long, env = "COWATCHER_SERVER", default_value = "ws://127.0.0.1:7878/ws")]
    server: String,
    /// Your name in the room.
    #[arg(long, env = "COWATCHER_NAME")]
    name: String,
    /// The media file to watch.
    #[arg(long)]
    file: PathBuf,
    /// Join this room instead of creating one.
    #[arg(long, value_name = "CODE")]
    join: Option<String>,
    /// An extra mpv option (repeatable), e.g. --mpv-arg=--fs.
    #[arg(long = "mpv-arg", value_name = "ARG", allow_hyphen_values = true)]
    mpv_args: Vec<OsString>,
}

enum Mode {
    Create(CreateRequest),
    Join(JoinRequest),
}
```

`fn mode(args: &Args) -> anyhow::Result<Mode>` is pure: it reads no
files and is unit-tested.
- `name`: `DisplayName::parse(&args.name).context("invalid --name")?`.
- `join: Some(code)`: `RoomCode::parse(code).context("invalid room code")?`,
  giving `Mode::Join(JoinRequest { code, name, file: args.file.clone() })`.
- `join: None`: `Mode::Create(CreateRequest { name, title, file })`, where
  `title = title_for(&args.file)?`.
- `fn title_for(file: &Path) -> anyhow::Result<MediaTitle>`: the file
  stem (`file_stem()`, `to_string_lossy()`), cut to
  `MediaTitle::MAX_CHARS` **characters**
  (`.chars().take(MediaTitle::MAX_CHARS).collect::<String>()`; not a byte
  slice, which panics on a char boundary), then
  `MediaTitle::parse(..).context("cannot make a title from the file name")`.
  With no stem, use the error `anyhow!("--file has no file name")`.

**`main`**:

```rust
/// How often the loop ticks (pings and drift correction); the session wants about 1 s.
const TICK: Duration = Duration::from_secs(1);
/// Longer than the mpv adapter's 2 s quit timeout, so mpv is reaped and its socket removed.
const PLAYER_EXIT_WAIT: Duration = Duration::from_secs(3);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // tracing init: copy bin-server's (EnvFilter from RUST_LOG, default "info"),
    // adding `.with_writer(std::io::stderr)` so stdout carries only the room code line.
    let args = Args::parse();
    let mode = mode(&args)?;
    anyhow::ensure!(args.file.is_file(), "{} is not a file", args.file.display());

    let (gateway, mut server_events) = WsGateway::connect(&args.server)
        .await
        .with_context(|| format!("connecting to {}", args.server))?;
    let config = MpvConfig { extra_args: args.mpv_args, ..MpvConfig::default() };
    let (player, mut player_events) = MpvPlayer::start(&config).await.context("starting mpv")?;

    let result = watch(mode, gateway, player, &mut server_events, &mut player_events).await;
    // `watch` has dropped the player by now (on every path): let mpv quit and the socket go.
    let _ = tokio::time::timeout(PLAYER_EXIT_WAIT, async {
        while player_events.recv().await.is_some() {}
    })
    .await;
    result
}
```

**`watch`** takes ownership of the gateway and the player, so both are
dropped by the time it returns, on success and on error. It also
borrows both receivers.
1. Build the session:
   - `Mode::Create(request)`: `ClientSession::create(gateway, player,
     MonotonicLocalClock::new(), SizeFingerprinter, request).await
     .context("creating the room")?`. Then
     `println!("Room code: {}", session.view().code())`. Keep this exact
     prefix: the acceptance check parses it.
   - `Mode::Join(request)`: `ClientSession::join(..).await
     .context("joining the room")?`. Then
     `println!("Joined room {}", session.view().code())`. If
     `!session.active_is_local()`, also log
     `tracing::warn!("your file doesn't match the room's active item; your player is held paused")`.
     A joiner gets no `Notice` for a mismatch that exists at join time.
   - Then `tracing::info!` the member names (`session.view().members()`,
     each `member.name`) and tell the user they control playback in the
     mpv window (space: play/pause, arrows: seek), and that Ctrl-C or
     closing the window leaves.
2. `let outcome = event_loop::run(&mut session, server_events,
   player_events, TICK, async { let _ = tokio::signal::ctrl_c().await; }).await;`.
   Don't call `ctrl_c()` before this point (see Context).
3. `session.leave().await` on **every** outcome. It consumes the session,
   which drops the gateway and the player. After a lost connection it
   returns at once.
4. Map the outcome: `Ok(Ending::PlayerClosed)` logs "the player was
   closed; left the room". `Ok(Ending::Interrupted)` logs "left the
   room". Both return `Ok(())`. `Err(e)` returns
   `Err(anyhow::Error::from(e).context("the session ended"))`, so the
   process exits 1 and anyhow prints `Error: the session ended` and the
   cause, e.g. "the connection to the server is closed".

`main` doesn't spawn, so `watch`'s future needn't be `Send`. Don't add
`Send` bounds or `tokio::spawn` to work around anything.

Tests in `main.rs` (`#[cfg(test)] mod tests`), all via
`Args::try_parse_from([...])` then `mode(&args)`. Always pass `--name`
explicitly, so a `COWATCHER_NAME` in the environment can't change the
result:
- `["cowatcher-client", "--name", "Ana", "--file", "/m/My Film.mkv"]`
  gives `Mode::Create` with title `"My Film"`, name `"Ana"`, and file
  `/m/My Film.mkv`.
- `[..., "--join", "k7q-2xm"]` gives `Mode::Join` with code `"K7Q2XM"`.
- `--join K7Q2X0` gives `Err`, and `format!("{e:#}")` contains `"room code"`.
- `--name "   "` gives `Err`, and `format!("{e:#}")` contains `"--name"`.
- A stem of 250 `é`s gives a title of exactly 200 chars (no panic).
- `--mpv-arg=--vo=null --mpv-arg --ao=null` gives
  `args.mpv_args == ["--vo=null", "--ao=null"]`.
- `args.server` defaults to `"ws://127.0.0.1:7878/ws"`. Skip this
  assertion when `std::env::var_os("COWATCHER_SERVER").is_some()`.

`Mode` doesn't derive `PartialEq`. Assert with `let Mode::Create(request)
= mode(&args)? else { panic!(..) }` and compare the fields, which are
`PartialEq`.

## Acceptance checks

1. `scripts/check.sh` passes. The 4 + 7 + 2 + 1 new unit tests pass.
2. `cargo tree -p bin-client --depth 1 -e normal` lists exactly `app`,
   `domain`, `adapter-ws-client`, `adapter-player-mpv`, `tokio`, `clap`,
   `anyhow`, `tracing`, and `tracing-subscriber`.
3. Headless smoke run. The clip is made by the `adapter-player-mpv`
   tests, so run `cargo test -p adapter-player-mpv` first. Run from the
   repo root, with files in a scratch dir:

   ```bash
   cargo build -p bin-server -p bin-client
   D=$(mktemp -d); CLIP=${TMPDIR:-/tmp}/cowatcher-mpv-test-clip-v1.mkv
   URL=ws://127.0.0.1:7979/ws
   MPV=(--mpv-arg=--no-config --mpv-arg=--vo=null --mpv-arg=--ao=null)
   target/debug/cowatcher-server --bind 127.0.0.1:7979 2>"$D/server.err" & S=$!
   sleep 1
   target/debug/cowatcher-client --server $URL --name Ana --file "$CLIP" "${MPV[@]}" >"$D/host.out" 2>"$D/host.err" & H=$!
   sleep 2; CODE=$(sed -n 's/^Room code: //p' "$D/host.out"); echo "code=$CODE"
   target/debug/cowatcher-client --server $URL --name Bo --join "$CODE" --file "$CLIP" "${MPV[@]}" >"$D/join.out" 2>"$D/join.err" & J=$!
   sleep 2; cat "$D/join.out"
   pkill -f "cowatcher-mpv-$J-"; wait $J; echo "joiner exit $?"     # window closed -> 0
   kill -KILL $S; wait $H; echo "host exit $?"                      # server gone -> 1
   tail -n 3 "$D/host.err" "$D/join.err"
   pgrep -af 'cowatcher-mpv-' ; ls /tmp/cowatcher-mpv-*.sock 2>&1
   ```

   Expected: `code=` followed by 6 characters. `join.out` reads
   `Joined room <CODE>`. The joiner exits 0, and its log says the player
   was closed. The host exits 1, and its stderr ends with
   `Error: the session ended` plus "the connection to the server is
   closed". `pgrep` prints nothing, and `ls` reports no such file.
4. Ctrl-C path: repeat the server and host lines, then
   `kill -INT $H; wait $H; echo $?`. Expect `0` and "left the room", with
   no mpv process or socket left behind. Kill the server afterwards.
5. A bad code: `target/debug/cowatcher-client --name Bo --join K7Q2X0 --file "$CLIP"`
   exits 1 with "invalid room code" before connecting (no server needed).
   `--join K7Q2XM` against a running server with no such room exits 1
   with "joining the room" and the server's "room not found" message, and
   leaves no mpv process behind.
6. Manual, for the verifier or user (needs a display): run the server and
   two clients with no `--mpv-arg`. Press space in one window; the other
   starts within about a second, at the same position. Seek with an arrow
   key; the other follows. This is the check roadmap 4 exists for. It is
   not required of the implementer.

## Out of scope

- `adapter-fingerprint`, the server passphrase, chat (roadmap 5).
- Windows (named pipe, `mpv.exe` next to the client), packaging, the egui
  UI (roadmap 3 follow-up, roadmap 6).
- Reconnecting after a dropped connection (open question 6). A lost
  connection ends the client.
- Keyboard or stdin commands in the terminal. `ClientInput::Request` and
  `SelectMedia` go unused for now.
- Any change to the mpv adapter's process handling. For example, putting
  mpv in its own process group so terminal Ctrl-C doesn't reach it (see
  Risks).
- Updating `docs/architecture.md`. The verifier does that.

## Risks / notes for the implementer

- **Ctrl-C in a terminal reaches mpv too** (same process group). mpv
  quits on SIGINT, so the loop may see the player channel end before, or
  instead of, the shutdown branch. Either way the exit is 0. That's why
  both `Ending`s end the same way. Acceptance check 4 uses `kill -INT
  <client pid>`, which reaches only the client, to test the shutdown
  branch.
- **mpv starts before the join** (`ClientSession::join` takes the
  player), so a bad room code briefly opens and closes the mpv window. A
  code that doesn't *parse* fails before anything starts. Don't
  restructure `app` to avoid this.
- A leftover `/tmp/cowatcher-mpv-*.sock` or a leftover mpv process
  almost always means `main` returned before draining `player_events`, or
  a path kept the `MpvPlayer` alive past `watch`. Check that `watch` owns
  the player and that every path, `?` early returns included, ends by
  dropping it.
- If test 4 (`ticks_drive_pings`) sees zero extra pings, check that the
  clock is set *after* `join` returns: the join's ping burst stamps
  `last_ping`. If it sees several, the clock was advanced more than once.
- A smoke run that hangs at `wait $J` means the joiner didn't notice mpv
  dying. Look at `join.err` before changing the loop. The adapter's
  channel ends only after it reaps mpv (up to 2 s).
- `pkill -f "cowatcher-mpv-$J-"` matches mpv's
  `--input-ipc-server=/tmp/cowatcher-mpv-<client pid>-0.sock` argument,
  so it kills only that client's mpv. If `TMPDIR` is set, the path
  differs but the pattern still matches.
- clippy pedantic in a bin: items in private modules are not exported,
  so `must_use_candidate` and `new_without_default` don't fire. That
  matches `bin-server`. Don't add `Default` impls or `#[must_use]` unless
  clippy asks.
- Don't `tokio::spawn` the loop and don't add `Send` bounds. Everything
  runs on `main`'s task.

## Routing log


- **Implementer:** `plan-implementer` (cheaper model), 1 run, 0 follow-up
  round-trips. About 79k subagent tokens, 15 tool uses, ~1.7 min.
- **Verification (strong model):** read the full diff and new files against
  steps 1–5. Nothing outside "Files to touch" changed. No domain types in
  `protocol`, no mixed clocks, no `f64` seconds, no spawns or `Send` bounds.
- **Deviations found:**
  - The implementer silenced clippy pedantic's `struct_field_names` on
    `Args` with `#[allow]`, because the plan-mandated field `mpv_args` ends
    in the struct's name. The verifier fixed it by hand (trivia): renamed
    the field to `mpv_options` (the flag stays `--mpv-arg`) and removed the
    `#[allow]`. The plan's own naming caused this.
  - One extra assertion (`as_str() == "K7Q2XM"`) in `join_parses_the_code`.
    Harmless.
- **Checks (re-run by verifier):** `scripts/check.sh` pass (fmt, clippy,
  279 tests, deps). Acceptance 2 (`cargo tree`) exact. 3 (smoke):
  6-character code, joiner exits 0 "player was closed", host exits 1
  "connection to the server is closed". 4 (`kill -INT`) exits 0 "left the
  room". 5: K7Q2X0 "invalid room code" exits 1, K7Q2XM "no room with code"
  exits 1. No mpv process or socket left after any of them. 6 (two windows
  with a display) is not run; left to the user.
- **Decisions recorded in architecture.md:** no `--join` creates, the size
  fingerprint stopgap, `select!` in place of one mpsc channel, and mpv
  starting before the join. Roadmap 4 and `bin-client` are marked done.
