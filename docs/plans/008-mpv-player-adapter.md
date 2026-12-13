# Plan 008: `adapter-player-mpv` (mpv JSON IPC `MediaPlayer`, Unix socket)

## Context / why

Roadmap item 3 (architecture.md, Roadmap). Plan 006 defined
`app::client::ports::MediaPlayer` and drove `ClientSession` against
`FakePlayer`. This plan implements the port over mpv's JSON IPC on a Unix
socket, with the adapter starting mpv itself. The Windows named pipe is a
follow-up. Read the `MediaPlayer` doc comments in
`crates/app/src/client/ports.rs` (the contract), `domain::echo`
(`PlayerCommand`, `PlayerEvent`, `SEEK_ECHO_TOLERANCE` = 250 ms),
`domain::drift::PlayerStatus`, and architecture.md's Decisions entry on
mpv plus the "one `ClientSession` ... one input enum" entry.

How the session uses the player (`crates/app/src/client/session.rs`):
`load` once, before the session exists. Then `status()` before every drift
correction, followed by `command(Seek)` and/or `command(Pause|Resume)`.
Every command's echo (a `PlayerEvent`) must come back within
`ECHO_WINDOW` (3 s), and a seek echo must land within 250 ms of the target,
or the session treats it as a user action and sends it to the server.
`seeking: true` in a status makes drift correction do nothing.

### mpv IPC facts, verified against the installed mpv v0.41.0

These come from live probes and are cited as "verified". Don't re-derive
them.

- One JSON object per line, both directions. A request is
  `{"command":[...],"request_id":N}`. The reply is
  `{"request_id":N,"error":"success"}`, plus `"data":...` when there is a
  value (`get_property`, `seek` → `null`, `loadfile` →
  `{"playlist_entry_id":1}`; `set_property`/`observe_property` replies have
  no `data`). Failures carry another `error` string: `"property
  unavailable"`, `"property not found"`, `"invalid parameter"`. A request
  without `request_id` is answered with `"request_id":0`, so the adapter's
  ids start at 1. Unparseable input gets no reply. Events have an
  `"event"` key and never a `request_id`. Events are interleaved with
  replies.
- `["observe_property", 1, "pause"]` replies, then **immediately** sends
  the current value: `{"event":"property-change","id":1,"name":"pause","data":true}`.
  After that it sends only changes, whether they come from IPC or from the
  user. `set_property pause` to the value it already has sends nothing.
- `["loadfile", path]` replies success at once, then sends
  `{"event":"start-file",...}`, `{"event":"file-loaded"}`,
  (`video-reconfig` ×2), `{"event":"playback-restart"}`. There is **no
  `seek` event** for a load. Right at `file-loaded`, `duration` (9.96) and
  `time-pos` (0.0) are readable, and `seeking` is `true` until that first
  `playback-restart`.
- A missing file gives `start-file`, then
  `{"event":"end-file","reason":"error","playlist_entry_id":1,"file_error":"loading failed"}`,
  then `{"event":"idle"}`. A non-media file gives the same with
  `"file_error":"unrecognized file format"`. Loading over a loaded file
  first sends `end-file` with `"reason":"stop"` for the old one: not an
  error.
- `["seek", "6.400", "absolute+exact"]` (a **string** target is accepted)
  sends `{"event":"seek"}` and then `{"event":"playback-restart"}`, after
  which `time-pos` is exactly `6.400000`. It keeps the pause state, both
  paused and playing.
- A user's arrow-key seek is relative and keyframe-based, so it lands on a
  keyframe and can come as a burst: `seek`, `playback-restart`, `seek`,
  `property-change pause true` (hit EOF), `playback-restart`.
- With `--keep-open=yes`, playing to the end makes mpv set `pause` to
  `true` by itself (a property-change), with `time-pos` = duration and
  `eof-reached` = true. With `--idle=once --keep-open=no`, it sends
  `end-file` with `"reason":"eof"` and exits, and the socket reads EOF.
- `["quit"]` sends `end-file` with `"reason":"quit"`, then mpv exits (status
  0) **and leaves the socket file behind**, so the adapter removes it. A
  stale socket file at startup is harmless (mpv replaces it). An unknown
  option (`--bogus-option`) makes mpv exit with status 1 without creating
  the socket.
- `--no-config`, `--vo=null`, `--ao=null`, and `--force-window=yes` work
  together headless. For options given twice, the last one wins (verified
  with `--idle=once` after `--idle=yes`).
- A test clip can be made by mpv itself, so the tests need no ffmpeg:
  `mpv --no-config av://lavfi:testsrc=duration=10:size=160x120:rate=25 --o=<out.mkv> --of=matroska --ovc=mpeg4 --ovcopts=g=250`
  takes about 0.15 s. Its `duration` is **9.96 s**, with one keyframe, so a
  non-exact seek would visibly snap to 0. (It prints "Client removed
  during hook handling", which is harmless.)

### Decisions made here (the verifier records them in architecture.md)

1. **mpv exiting = the event channel ending.** `MpvPlayer::start` returns
   `(MpvPlayer, mpsc::Receiver<PlayerEvent>)`, like `WsGateway::connect`.
   When mpv exits (the window closed, or a crash) or the player is dropped,
   the receiver yields `None`, and `bin-client` turns that into
   `ClientInput::PlayerExited`. No new port and no new type.
2. **The user's mpv config is kept.** The adapter doesn't pass
   `--no-config`. The options the adapter relies on are passed on the
   command line, which overrides the config files. Tests pass
   `--no-config` through `MpvConfig::extra_args`.
3. **Events never block the adapter.** They are `try_send`'d into a
   64-slot channel, and dropped with a `warn!` when it is full. Otherwise
   a session busy awaiting `status()` while the buffer is full would
   deadlock against the task that answers it.
4. **A seek is reported at its landing position.** On each
   `playback-restart` that follows a `seek` event, the adapter reads
   `time-pos`. A burst collapses into one `Seeked`: a landing query made
   stale by a newer `seek` (or a new file) is discarded. A user's keyframe
   seek is therefore sent to the room as the position mpv actually reached.
5. **Lines mpv sends that the adapter can't parse, and replies to unknown
   ids, are logged and ignored.** This is the opposite of the ws-client
   rule: mpv is an external program whose versions vary, while the server
   is built from this workspace.

## Skills to load

`ports-and-adapters, rust-idioms, testing-patterns`

## Files to touch (and nothing else)

| Path | Crate / side | Change |
|---|---|---|
| `crates/adapter-player-mpv/Cargo.toml` (new) | adapter, client | manifest (step 1) |
| `crates/adapter-player-mpv/src/ipc.rs` (new) | adapter, client | pure wire layer: parse/encode lines, unit conversion, unit tests |
| `crates/adapter-player-mpv/src/tracker.rs` (new) | adapter, client | pure mpv-event → `PlayerEvent` state machine, unit tests |
| `crates/adapter-player-mpv/src/connection.rs` (new) | adapter, client | `Command`, `Waiter`, the socket task `run` |
| `crates/adapter-player-mpv/src/lib.rs` (new) | adapter, client | crate doc, constants, `MpvConfig`, `StartError`, `MpvPlayer::start`, the `MediaPlayer` impl |
| `crates/adapter-player-mpv/tests/player.rs` (new) | adapter, client | integration tests against a real mpv |
| `Cargo.lock` | workspace | regenerated by cargo |

**New dependency edges (authorized):** `adapter-player-mpv` -> `app`,
`domain`. **External crates (adapter only, all already workspace
dependencies):** `tokio`, `serde`, `serde_json`, `thiserror`, `tracing`.
**No new port, no protocol message, no `protocol` edge, no change to
`domain`/`app`/`protocol`.** The root `Cargo.toml` stays unchanged: no
crate depends on the new adapter yet, and cargo warns about unused
workspace entries (architecture.md, Decisions).

Do NOT modify: `Cargo.toml`, `domain`, `app` (ports and fakes are final),
`protocol`, any other adapter or `bin-*`, `scripts/`, `CLAUDE.md`,
`docs/architecture.md`, `.claude/`.

## Steps

### Step 1: manifest

```toml
[package]
name = "adapter-player-mpv"
description = "Client-side mpv adapter: implements MediaPlayer over mpv's JSON IPC"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
app.workspace = true
domain.workspace = true
serde.workspace = true
serde_json.workspace = true
thiserror.workspace = true
tracing.workspace = true
tokio = { workspace = true, features = ["rt", "sync", "macros", "time", "net", "process", "io-util", "fs"] }

[lints]
workspace = true
```

### Step 2: `ipc.rs` (pure, `pub(crate)`)

```rust
/// The observer id of the `pause` property (observer ids are separate from request ids).
pub(crate) const PAUSE_OBSERVER: u64 = 1;

/// mpv's answer to a request: its `data` (`Null` if absent) on success, its `error` string otherwise.
pub(crate) type Reply = Result<serde_json::Value, String>;

pub(crate) enum Incoming { Reply { request_id: u64, result: Reply }, Event(MpvEvent) }

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MpvEvent {
    PauseChanged(bool),   // property-change, id == PAUSE_OBSERVER, name "pause", bool data
    Seek,                 // "seek"
    PlaybackRestart,      // "playback-restart"
    StartFile,            // "start-file"
    FileLoaded,           // "file-loaded"
    EndFile { reason: String, file_error: Option<String> },  // "end-file"; reason "" if absent
    Other,                // anything else (video-reconfig, idle, other properties, non-bool pause data)
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ParseError {
    #[error("not JSON: {0}")] Json(#[from] serde_json::Error),
    #[error("neither an event nor a reply")] Unrecognized,
}

pub(crate) fn parse(line: &str) -> Result<Incoming, ParseError>;
/// One request line, newline included: `{"command":[...],"request_id":N}\n`.
pub(crate) fn encode(request_id: u64, command: &[serde_json::Value]) -> String;
/// `Millis(6400)` -> `"6.400"`: exact decimal, no float cast.
pub(crate) fn seek_target(position: Millis) -> String;  // format!("{}.{:03}", ms / 1000, ms % 1000)
/// mpv seconds (any JSON number) -> rounded ms, negatives -> 0; `None` if not a number.
pub(crate) fn seconds_to_millis(value: &serde_json::Value) -> Option<Millis>;
```

- `parse` deserializes into a private `#[derive(Deserialize)] struct Raw {
  event: Option<String>, request_id: Option<u64>, error: Option<String>,
  #[serde(default)] data: Value, id: Option<u64>, name: Option<String>,
  reason: Option<String>, file_error: Option<String> }`. Unknown fields such
  as `playlist_entry_id` are ignored. Check `event` first. Otherwise a
  `request_id` makes it a reply: `error == "success"` → `Ok(data)`, any
  other string → `Err(it)`, and a missing `error` →
  `Err("reply without an error field")`. Neither key → `Unrecognized`.
- `encode` serializes a private `#[derive(Serialize)] struct Request<'a> {
  command: &'a [Value], request_id: u64 }`, which fixes the key order, and
  appends `'\n'`.
- `seconds_to_millis`: `Some(Millis((value.as_f64()? * 1000.0).round().max(0.0) as u64))`,
  with `#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss,
  reason = "rounded and clamped to >= 0; `as` saturates above u64::MAX")]`
  on the fn.

`#[cfg(test)] mod tests`, table-driven, using the **verified lines verbatim**:

| Input line | Expected |
|---|---|
| `{"request_id":1,"error":"success"}` | `Reply { 1, Ok(Null) }` |
| `{"data":9.960000,"request_id":5,"error":"success"}` | `Reply { 5, Ok(9.96) }` |
| `{"request_id":2,"error":"property unavailable"}` | `Reply { 2, Err("property unavailable") }` |
| `{"event":"property-change","id":1,"name":"pause","data":true}` | `PauseChanged(true)` |
| `{"event":"property-change","id":2,"name":"pause","data":true}` | `Other` |
| `{"event":"seek"}` / `{"event":"playback-restart"}` / `{"event":"file-loaded"}` | `Seek` / `PlaybackRestart` / `FileLoaded` |
| `{"event":"start-file","playlist_entry_id":1}` | `StartFile` |
| `{"event":"end-file","reason":"error","playlist_entry_id":1,"file_error":"loading failed"}` | `EndFile { "error", Some("loading failed") }` |
| `{"event":"end-file","reason":"stop","playlist_entry_id":3}` | `EndFile { "stop", None }` |
| `{"event":"video-reconfig"}` | `Other` |
| `not json` | `Err(Json)` |
| `{"foo":1}` | `Err(Unrecognized)` |

`Incoming` needs `PartialEq` and `Debug` for the asserts. Derive them;
`Value` supports both. Further cases:
`encode(7, &[json!("seek"), json!("6.400"), json!("absolute+exact")])` ==
`"{\"command\":[\"seek\",\"6.400\",\"absolute+exact\"],\"request_id\":7}\n"`.
`seek_target`: 0 → `"0.000"`, 5 → `"0.005"`, 6_400 → `"6.400"`, 1_234_567 →
`"1234.567"`, 5_400_000 → `"5400.000"`. `seconds_to_millis`: 9.96 → 9_960,
6.4 → 6_400, 0.0005 → 1, 0 (an integer) → 0, -0.02 → 0, 1e30 →
`u64::MAX`, `"x"` → `None`, `null` → `None`.

### Step 3: `tracker.rs` (pure, `pub(crate)`)

```rust
#[derive(Debug, Default)]
pub(crate) struct Tracker { paused: Option<bool>, seek_seen: bool, generation: u64 }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action { None, Emit(PlayerEvent), QueryLanding { generation: u64 } }

impl Tracker {
    pub(crate) fn on_event(&mut self, event: &MpvEvent) -> Action {
        match event {
            MpvEvent::PauseChanged(now) => match self.paused.replace(*now) {
                // The first value is observe_property's initial report, not a change.
                Some(before) if before != *now => Action::Emit(if *now { PlayerEvent::Paused } else { PlayerEvent::Resumed }),
                _ => Action::None,
            },
            MpvEvent::Seek => { self.generation += 1; self.seek_seen = true; Action::None }
            MpvEvent::PlaybackRestart if self.seek_seen => { self.seek_seen = false; Action::QueryLanding { generation: self.generation } }
            // A new file: forget any seek and invalidate landing queries in flight.
            MpvEvent::StartFile => { self.generation += 1; self.seek_seen = false; Action::None }
            _ => Action::None,
        }
    }
    /// The answer to a landing query: `Seeked` unless a newer seek or file made it stale.
    pub(crate) fn landed(&self, generation: u64, to: Millis) -> Option<PlayerEvent> {
        (generation == self.generation).then_some(PlayerEvent::Seeked { to })
    }
}
```

`#[cfg(test)]`, each test feeding `MpvEvent`s:

1. The initial `PauseChanged(true)` → `None`. Then `false` → `Emit(Resumed)`,
   `false` again → `None`, and `true` → `Emit(Paused)`.
2. `Seek`, `PlaybackRestart` → `QueryLanding { generation: 1 }`. Then
   `landed(1, Millis(6_400))` == `Some(Seeked { to: Millis(6_400) })`.
3. A load (`StartFile`, `FileLoaded`, `PlaybackRestart`, with no `Seek`) →
   all `None`.
4. The verified keyboard burst, starting from `paused == Some(false)`:
   `Seek`, `PlaybackRestart` (→ Query g1), `Seek`, `PauseChanged(true)` (→
   `Emit(Paused)`), `PlaybackRestart` (→ Query g2). Then `landed(g1, ..)` →
   `None` and `landed(g2, Millis(9_960))` → `Seeked`.
5. `Seek`, `PlaybackRestart` (Query g1), then `StartFile`: `landed(g1, ..)`
   → `None`, and a following `PlaybackRestart` → `None`.

### Step 4: `connection.rs` (the socket task)

```rust
pub(crate) enum Command {
    /// Send `command`; answer with mpv's reply.
    Request { command: Vec<Value>, reply: oneshot::Sender<Reply> },
    /// `loadfile`; answered on `file-loaded`, or on the load's failure.
    Load { file: String, reply: oneshot::Sender<Result<(), PlayerError>> },
}

enum Waiter {
    Caller(oneshot::Sender<Reply>),
    Observe,                        // the pause observer: Err -> tracing::error!, else nothing
    LoadFile,                       // loadfile's own reply: Err(e) -> fail `loading` with Failed
    Landing { generation: u64 },    // time-pos after a seek
}

struct Connection<W> {
    writer: W,
    next_id: u64,                                   // starts at 1 (0 is mpv's "no id")
    waiters: HashMap<u64, Waiter>,
    loading: Option<(String, oneshot::Sender<Result<(), PlayerError>>)>,
    tracker: Tracker,
    events: mpsc::Sender<PlayerEvent>,
}

enum Ended { PlayerDropped, MpvGone }

pub(crate) async fn run<S>(
    stream: S,
    mut child: tokio::process::Child,
    socket_path: PathBuf,
    mut commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<PlayerEvent>,
) where S: AsyncRead + AsyncWrite + Send + 'static
```

The stream is generic so the Windows follow-up can pass a named-pipe
client. Split it with `tokio::io::split`, and read with
`BufReader::new(read).lines()`.

- `Connection::send(&mut self, command: &[Value], waiter: Waiter) -> io::Result<()>`:
  takes the next id, inserts the waiter **before** writing, then
  `write_all(ipc::encode(id, command).as_bytes())`.
- `run`: first `send([observe_property, PAUSE_OBSERVER, "pause"], Observe)`
  (a write error → `Ended::MpvGone`). Then loop:
  ```rust
  tokio::select! {
      line = lines.next_line() => match line {
          Ok(Some(line)) => if conn.on_line(&line).await.is_err() { break Ended::MpvGone },
          Ok(None) | Err(_) => break Ended::MpvGone,   // EOF: mpv exited or closed the socket
      },
      command = commands.recv() => match command {
          Some(command) => if conn.on_command(command).await.is_err() { break Ended::MpvGone },
          None => break Ended::PlayerDropped,
      },
  }
  ```
  Both branches are cancel-safe (`Lines::next_line`, `Receiver::recv`).
  **Do not add `child.wait()` to the select**: socket EOF always follows
  the process exit, and racing it could lose lines still buffered (such as
  a last `Paused`).
- `on_line`: `ipc::parse`. On `Err`: `tracing::warn!` and `Ok(())`.
  - `Reply { request_id, result }`: `waiters.remove`. `Caller(tx)` →
    `let _ = tx.send(result)`. `Observe`/`LoadFile` as commented above
    (`LoadFile` error message: `format!("cannot open {file}: {e}")`, with
    `file` from `loading`). `Landing { generation }` → if `result` is `Ok`,
    `seconds_to_millis` is `Some`, and `tracker.landed(..)` is `Some(e)`,
    then `emit(e)`; otherwise drop it silently. Unknown id →
    `tracing::warn!`.
  - `Event(event)`: first the load waiter. `FileLoaded` → take `loading`,
    send `Ok(())`. `EndFile { reason, file_error }` with `reason ==
    "error"` → take `loading`, send
    `Err(Failed(format!("cannot open {file}: {}", file_error.unwrap_or("loading failed"))))`.
    With no load pending, `warn!`. Other end-file reasons are ignored.
    Then `match tracker.on_event(&event)`: `Emit(e)` → `emit(e)`;
    `QueryLanding { generation }` → `send([get_property, "time-pos"],
    Landing { generation })`.
- `emit`: `events.try_send(e)`. On `Full`, `tracing::warn!(?e, "player
  event dropped: event buffer full")`. Ignore `Closed`.
- `on_command`: `Request` → `send(&command, Caller(reply))`. `Load` → if
  `loading.is_some()`, reply `Err(Failed("a load is already in
  progress".into()))`; else set `loading = Some((file.clone(), reply))` and
  `send([loadfile, file], LoadFile)`.
- Shutdown, after the loop, **in this order**:
  1. `drop(commands)`, `conn.waiters.clear()`, `conn.loading = None`. The
     dropped senders make every pending and future call fail with
     `Exited`.
  2. On `Ended::PlayerDropped`: write `encode(next_id, &[json!("quit")])`,
     ignoring errors.
  3. `if timeout(QUIT_TIMEOUT, child.wait()).await.is_err() { let _ = child.kill().await; }`
  4. `let _ = tokio::fs::remove_file(&socket_path).await;` (mpv leaves it
     behind: verified).
  5. `drop(conn)`. This drops the events sender **last**, so once the
     receiver ends, mpv is reaped and the socket file is gone. The tests
     rely on that.

### Step 5: `lib.rs` (public API)

Crate doc: what it does, that mpv is started by the adapter, and the
event-channel contract (decision 1). Constants:

```rust
/// How long mpv may take to open its IPC socket.
pub const START_TIMEOUT: Duration = Duration::from_secs(10);
/// Player events buffered for the client's loop; beyond it events are dropped (logged).
pub const EVENT_BUFFER: usize = 64;
const COMMAND_BUFFER: usize = 32;
const CONNECT_POLL: Duration = Duration::from_millis(20);
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);   // used by connection.rs: make it pub(crate)
/// Options the adapter relies on; they override the user's config files.
const MPV_ARGS: [&str; 6] = [
    "--idle=yes",            // stay up with no file: `load` comes later
    "--pause",               // start paused
    "--keep-open=yes",       // at the end, stay paused on the last frame instead of going idle
    "--force-window=yes",    // show the window right away
    "--no-terminal",         // no status line or key reading on our terminal
    "--no-resume-playback",  // open at the start even if mpv saved a position
];
```

```rust
/// How to start mpv.
#[derive(Debug, Clone)]
pub struct MpvConfig {
    /// The mpv executable (default `mpv`, looked up on `PATH`).
    pub program: PathBuf,
    /// Passed after the adapter's own options, so they win (e.g. `--no-config --vo=null` in tests).
    pub extra_args: Vec<OsString>,
    /// The IPC socket path; `None` picks a fresh one in the temp directory.
    pub socket_path: Option<PathBuf>,
}
// impl Default: program "mpv", no extra args, socket_path None.
// Doctest: `assert_eq!(MpvConfig::default().program, PathBuf::from("mpv"));`

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot start mpv: {0}")] Spawn(std::io::Error),
    #[error("mpv exited during startup ({0})")] Exited(std::process::ExitStatus),
    #[error("mpv opened no IPC socket in time")] TimedOut,
}

pub struct MpvPlayer { commands: mpsc::Sender<Command> }
```

`MpvPlayer::start(config: &MpvConfig) -> Result<(MpvPlayer, mpsc::Receiver<PlayerEvent>), StartError>`:

1. `socket_path = config.socket_path.clone().unwrap_or_else(default_socket_path)`,
   where `default_socket_path()` is
   `std::env::temp_dir().join(format!("cowatcher-mpv-{}-{}.sock", std::process::id(), NEXT.fetch_add(1, Relaxed)))`
   with a `static NEXT: AtomicU64`.
2. `ipc_arg = OsString::from("--input-ipc-server="); ipc_arg.push(&socket_path);`.
   Then `tokio::process::Command::new(&config.program).args(MPV_ARGS).arg(ipc_arg).args(&config.extra_args)`,
   with stdin, stdout, and stderr set to `Stdio::null()` and
   `.kill_on_drop(true)`, then `.spawn()`. An error → `Spawn`.
3. `timeout(START_TIMEOUT, connect(&socket_path, &mut child))`, where
   `connect` loops: `UnixStream::connect` → `Ok` returns; else
   `child.try_wait()` (an io error → `Spawn`) returning `Some(status)` →
   `Exited(status)`; else `sleep(CONNECT_POLL)`. On `Exited`, remove the
   socket file (best effort). On timeout, `child.kill().await`, remove the
   socket file, and return `TimedOut`.
4. Create the channels (`COMMAND_BUFFER`, `EVENT_BUFFER`) and
   `tokio::spawn(connection::run(stream, child, socket_path, commands_rx, events_tx))`.

Doctest: `no_run`, like `WsGateway::connect`'s: start, `load`, print the
duration, `events.recv()`. List each `StartError` under `# Errors`.

Private helpers on `MpvPlayer`:

```rust
async fn call(&self, command: Vec<Value>) -> Result<Reply, PlayerError> {
    let (reply, answer) = oneshot::channel();
    self.commands.send(Command::Request { command, reply }).await.map_err(|_| PlayerError::Exited)?;
    answer.await.map_err(|_| PlayerError::Exited)
}
async fn request(&self, command: Vec<Value>) -> Result<Value, PlayerError> {
    self.call(command).await?.map_err(|e| PlayerError::Failed(format!("mpv: {e}")))
}
fn get(property: &str) -> Vec<Value>          // [get_property, property]
fn unexpected(property: &str, value: &Value) -> PlayerError  // Failed("unexpected {property} from mpv: {value}")
```

`impl MediaPlayer for MpvPlayer`, written with `async fn` as in ws-client:

- `load(path)`: `path.to_str()`, else `Failed(format!("not a UTF-8 path: {}", path.display()))`.
  Then `request([set_property, "pause", true])`, so the file opens paused
  even if someone unpaused the idle window. Then send `Command::Load` and
  await it (a dropped sender → `Exited`; the inner `Result` passes
  through). Then `request(get("duration"))` → `seconds_to_millis` or
  `unexpected("duration", ..)`.
- `status()`:
  ```rust
  let paused = self.request(get("pause")).await?;
  let paused = paused.as_bool().ok_or_else(|| unexpected("pause", &paused))?;
  let seeking = self.call(get("seeking")).await?;
  let position = self.call(get("time-pos")).await?;
  // Before the first frame, or with nothing loaded, mpv answers "property unavailable":
  // report a seek in progress, which drift correction leaves alone. Not an error.
  let (Ok(seeking), Ok(position)) = (seeking, position) else {
      return Ok(PlayerStatus { position: Millis(0), paused, seeking: true });
  };
  Ok(PlayerStatus {
      position: ipc::seconds_to_millis(&position).ok_or_else(|| unexpected("time-pos", &position))?,
      paused,
      seeking: seeking.as_bool().ok_or_else(|| unexpected("seeking", &seeking))?,
  })
  ```
- `command(c)`: `Seek(to)` → `request([seek, seek_target(to), "absolute+exact"])`.
  `Pause` / `Resume` → `request([set_property, "pause", true / false])`.
  Map to `Ok(())`. **Always `absolute+exact`**: a keyframe seek can land
  seconds away, beyond `SEEK_ECHO_TOLERANCE`, which would loop drift
  correction.

### Step 6: `tests/player.rs` (real mpv)

Header: copy the ws-client test file's `#![allow(clippy::unwrap_used,
clippy::expect_used, reason = ...)]`. Helpers:

- `fn mpv_installed() -> bool`: `std::process::Command::new("mpv").arg("--version")`
  with stdout and stderr null, `.status().is_ok_and(|s| s.success())`. Each
  test except test 1 starts with
  `if !mpv_installed() { eprintln!("skipping: mpv is not installed"); return; }`
  (testing-patterns: "skip with a printed reason").
- `fn clip() -> &'static Path`: a `static CLIP: OnceLock<PathBuf>`. The
  target is `temp_dir()/cowatcher-mpv-test-clip-v1.mkv`. If it doesn't
  exist, encode to `temp_dir()/cowatcher-mpv-test-clip-<pid>.mkv` with the
  verified command (stdout and stderr null, assert success), then
  `fs::rename` it to the target (atomic, so concurrent test processes are
  safe). The file stays for later runs.
- `fn config(name: &str) -> (MpvConfig, PathBuf)`: `extra_args =
  ["--no-config", "--vo=null", "--ao=null"]` and `socket_path =
  temp_dir()/cowatcher-mpv-test-<pid>-<name>.sock`. Returns the path too.
- `async fn next_event(events) -> Option<PlayerEvent>`: `recv()` under a 5 s
  `timeout`, panicking on timeout.
- `async fn settled(player) -> PlayerStatus`: poll `status()` every 20 ms
  until `!seeking`, panicking after 5 s.
- `async fn shutdown(player, events, socket)`: `drop(player)`, drain
  `next_event` until `None`, then `assert!(!socket.exists())`. Tests 3–7
  end with it, which covers the drop/quit path.
- Every other await is wrapped in a 5 s `timeout` as well.

Tests (`MILLIS_END = Millis(9_960)`):

1. `start_reports_a_missing_program`: `program =
   "/nonexistent/cowatcher-no-mpv"` → `Err(StartError::Spawn(e))` with
   `e.kind() == NotFound`. No mpv needed.
2. `start_reports_mpv_exiting`: `extra_args` plus `--bogus-option` →
   `Err(StartError::Exited(s))` with `s.code() == Some(1)`, and the socket
   path doesn't exist.
3. `load_opens_paused_at_the_start`: `load(clip())` == `Ok(MILLIS_END)`.
   `settled` == `{ position: 0, paused: true, seeking: false }`.
   `events.try_recv()` == `Err(TryRecvError::Empty)` (the observer's
   initial report is not an event). Then `shutdown`.
4. `load_reports_a_missing_file`: `load(temp_dir()/cowatcher-mpv-test-missing.mkv)`
   → `Err(PlayerError::Failed(m))` with `m.contains("loading failed")`.
   Then `load(clip())` == `Ok(MILLIS_END)` (the player still works).
5. `seek_is_exact_and_reported`: after load and `settled`,
   `command(Seek(Millis(6_400)))`. `next_event` == `Seeked { to:
   Millis(6_400) }`, and `settled` == `{ 6_400, true, false }`.
6. `pause_and_resume_are_reported`: `Resume` → `next_event == Resumed`.
   After a 300 ms sleep, `status()` has `paused == false` and `position >
   Millis(0)`. `Pause` → `Paused`. `Pause` again, then a 300 ms sleep, then
   `try_recv()` is `Empty`.
7. `playing_to_the_end_pauses_there`: `Seek(Millis(9_480))` → `Seeked {
   9_480 }`. `Resume` → `Resumed`. Then `next_event == Paused` (keep-open's
   own pause), and `settled` == `{ MILLIS_END, true, false }`.
8. `mpv_exiting_ends_the_events`: `extra_args` plus `--idle=once` and
   `--keep-open=no`. Load, `Seek(9_480)` → `Seeked`, `Resume` → `Resumed`,
   then `next_event` == `None` (mpv exited at EOF). After that, `status()`
   == `Err(PlayerError::Exited)`, and the socket path doesn't exist.

## Acceptance checks

1. `scripts/check.sh`: all pass. Clippy is clean, with no `#[allow]`/
   `#[expect]` beyond the `seconds_to_millis` cast expectation and the
   test-file header. `check-deps` lists 8 crates.
2. `cargo test -p adapter-player-mpv -- --nocapture`: the `ipc` table and
   conversion tests, the 5 `tracker` tests, integration tests 1–8, and the
   doctests (`MpvConfig` runs, `start` compiles as `no_run`) all pass. No
   "skipping" line is printed on this machine.
3. `for i in 1 2 3; do cargo test -q -p adapter-player-mpv || break; done`:
   3 passes, no flakes.
4. After the tests: `pgrep -af 'cowatcher-mpv-test'` prints nothing, and
   `ls /tmp/cowatcher-mpv-test-*.sock` matches nothing (only
   `cowatcher-mpv-test-clip-v1.mkv` remains).
5. The skip path: `cargo test -p adapter-player-mpv --test player --no-run 2>&1 | sed -n 's/.*Executable tests\/player.rs (\(.*\))/\1/p'`
   gives the binary (this cargo puts it under `target/debug/build/.../out/`,
   not `target/debug/deps/`). `env PATH=/nonexistent <binary> --nocapture`: all 8
   pass, with "skipping: mpv is not installed" printed 7 times.
6. `cargo tree -p adapter-player-mpv -e normal --depth 1`: exactly `app`,
   `domain`, `serde`, `serde_json`, `thiserror`, `tokio`, `tracing`.
7. `git status --short`: only `Cargo.lock` and `crates/adapter-player-mpv/`
   (holding exactly the 6 new files in the table).

## Out of scope

- The Windows named pipe, finding `mpv.exe` next to the client executable,
  and any `#[cfg(windows)]` code (the follow-up; `run` is already generic
  over the stream).
- `bin-client`, a production `LocalClock`, merging the receiver into
  `ClientInput` (roadmap 4).
- Chat over the video with `show-text`, fingerprinting (roadmap 5).
- Any change to `app`'s `MediaPlayer` port, `PlayerError`, `FakePlayer`, or
  `domain` (including echo/drift constants).
- Updating `docs/architecture.md`: the verifier does that.

## Risks / notes for the implementer

- **Already handled, do not "fix":**
  - The first `pause` property-change is swallowed (tracker test 1).
  - A seek during load produces no `Seeked`.
  - `property unavailable` in `status` means `seeking: true`, not an
    error.
  - Unparseable lines and unknown reply ids are only logged (decision 5).
  - A full event channel drops events (decision 3).
  - Playing to the end yields a `Paused` event. The session will send it
    as a user pause, which is intended: everyone ends paused at the end.
  - No `child.wait()` in the select.
  - No `--no-config` in `MPV_ARGS` (decision 2).
  - Seek targets are strings, not `f64`s.
- **Seek targets in the tests are frame-aligned** (the clip is 25 fps, 40 ms
  frames). An exact seek to a non-frame position lands on the next frame:
  9_500 reports 9_520. 6_400 and 9_480 are frame boundaries.
- **`Seeked` lands at 0, or tests 5 and 7 are off by seconds:** the seek
  isn't `absolute+exact`, or the target isn't `seek_target`'s 3-decimal
  string.
- **A spurious `Paused`/`Resumed` at startup** means the tracker emitted on
  the initial observe report (`self.paused` was `None`).
- **Test 3 sees `seeking: true`:** that's normal right after `file-loaded`
  (verified). Use `settled`, don't add sleeps.
- **`unfulfilled_lint_expectations` on `seconds_to_millis`:** clippy didn't
  fire one of the two cast lints there. Remove that lint name from the
  `#[expect]` and keep the other. Don't switch to `#[allow]`.
- **The compiler asks for `Unpin` on `run`'s `S`:** add `+ Unpin` to the
  bound. `UnixStream` satisfies it.
- **Tests hang:** `#[tokio::test]` is current-thread, so `run` progresses
  only while the test awaits. Every wait goes through a 5 s timeout.
  `shutdown` hanging means the events sender is still alive somewhere:
  `Connection` must own the only one, dropped in shutdown step 5.
- **The socket file is still there after `shutdown`:** shutdown removes it
  before dropping `conn`. Check the order of steps 3–5.
- **Test 8 gets `Paused` before `None`:** `--keep-open=no` isn't taking
  effect. The extra args must come **after** `MPV_ARGS` (the last option
  wins).
- **Test 2 times out instead of reporting `Exited`:** `connect` isn't
  checking `try_wait` between attempts.
- Commit (or snapshot) before starting, so the verifier can diff.

## Routing log

- **Implementer:** `plan-implementer` agent (Sonnet), 1 run and 1
  follow-up round-trip. About 88k tokens in total (84k for the first run),
  16 tool calls, about 2.7 min.
- **Round-trip cause (a plan error, not the implementer's):** tests 7 and 8
  sought to 9_500 ms and expected `Seeked { 9_500 }`, but the clip is
  25 fps and an exact seek lands on the next frame (9_520). The implementer
  stopped and diagnosed it correctly instead of loosening the assertion.
  The verifier changed the plan to a frame-aligned 9_480 and added a risk
  note.
- **Deviations found in verification:** one, and it is acceptable.
  `ipc::encode` uses `serde_json::to_string(..).unwrap_or_default()` with a
  comment instead of an `expect`. Serializing `&[Value]` can't fail, and
  this avoids a second suppression. The tracker `match` lists its remaining
  variants instead of using `_` (`rust-idioms`). No scope creep. Nothing
  changed outside "Files to touch" (besides the verifier's plan edit). The
  only suppressions are the planned cast `#[expect]` and the test-file
  header.
- **Checks (re-run by the verifier):** `scripts/check.sh` passed (fmt,
  clippy, 265 tests with 1 ignored, deps). The crate's tests passed in 3 of
  3 runs (10 unit, 8 integration, 2 doctests; about 0.8 s for the
  integration tests). No leftover mpv processes and no socket files; only
  the clip remains. The skip path printed "skipping" 7 times with 8 passed.
  `cargo tree` depth 1 is exactly as listed.
- **Plan inaccuracies:** the seek target above, and check 5's binary path
  (this cargo's target layout differs; the command is fixed above).
- **Verdict:** routing paid off. A detailed adapter plan with live-verified
  mpv facts landed in one cheap run plus one small correction. The one miss
  was a test value the planner didn't verify against the clip's frame grid.
