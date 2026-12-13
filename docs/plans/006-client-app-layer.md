# Plan 006: Client `app` layer (ports, session, fakes)

## Context / why

Roadmap item 1 (architecture.md, Roadmap). The server is done, and the
client's pure sync logic is in `domain` (plan 005: `correction`,
`EchoFilter`, `RoomView`, `ClockOffset`). Nothing yet calls that logic.
This plan adds the client side of `app`: four ports, one session type that
orchestrates the domain logic, and in-memory fakes. It also settles the
client's event-loop shape. No adapter or binary is written here; roadmap
items 2–4 implement these ports.

Design decisions (made with the user; the verifier records them in
architecture.md):

1. **One `ClientSession` per joined room, driven by one input enum.**
   Applying room updates, handling player events, drift correction, and
   clock-offset estimation all share the same mutable state (`RoomView`,
   `EchoFilter`, clock samples, pending requests). So they are methods of
   one struct with `async fn handle(&mut self, ClientInput)`, not one
   struct per use case (the server style). `bin-client` (later) merges
   server events, player events, UI requests, and a timer tick into one
   mpsc channel and calls `handle` in a loop. Tests call `handle` directly.
2. **In-room requests are sent now and answered later.** `create_room` and
   `join_room` are awaited, because they return the snapshot the session
   is built from. `send_intent`, `select_media`, and `ping` return once
   queued. `accepted`, `error`, and `time_pong` come back as
   `ServerEvent` inputs, in wire order. The loop never waits a round trip
   (150–300 ms to NZ). The pong's receive time is read when the loop
   handles it: a delay in the queue only inflates that sample's round
   trip, and `ClockOffset::estimate` keeps the lowest-round-trip sample
   anyway.
3. **No correction while this client's own requests are unresolved.**
   Otherwise a user pauses in mpv, a tick sees "room playing, player
   paused" before the broadcast returns, and resumes the player. The
   server answers each connection's requests in order with exactly one
   reply (architecture.md, Wire protocol), so a counter plus "the view has
   reached the highest accepted revision" is enough. No request ids appear
   in the port. This is pure logic, so it goes into `domain` as
   `PendingRequests`. Room updates still apply to the view while held.
4. **A `RoomView` error (a `Gap` or an inconsistency) ends the session**
   (`SessionError::View`). One ordered WebSocket can't skip revisions, and
   a member 64 events behind is already disconnected by the server.
   Resync waits for open question 6.

Facts the implementer must not rediscover:

- **No correction while the echo filter waits on a command.** After
  `correction` sends Seek + Resume, a later input can arrive before mpv
  reports either change. A second correction would then send duplicate
  commands and leave extra expectations that could swallow a genuine user
  pause within `ECHO_WINDOW`. Expired expectations must be dropped
  first, or one lost echo would block correction forever. Hence the new
  `EchoFilter::expire` (step 1).
- **The player follows the room only when the active item is the loaded
  file** (architecture.md, Decisions, media fingerprint: a mismatch
  blocks). Otherwise (no active item, or another fingerprint) the session
  keeps the player paused and ignores user player events.
- **The host's file becomes the room's only item and is selected
  automatically:** `create` sends `select_media(Some(fp))` right after
  the room exists. The joiner joins first and opens the player second, so
  a wrong code fails before mpv starts.
- Every message the client needs already exists in protocol v1. Leaving
  is closing the connection (there is no `leave` message). The snapshot's
  chat is ignored for now (`RoomView` has no chat).
- RPITIT port methods with a `&Path` argument, their `&P`/`Arc<P>`
  forwarding impls, and an async method that holds a field borrow across
  an `.await` were checked to compile, `Send`, on this toolchain.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `domain-modeling`, `rust-idioms`.

## Files to touch (and nothing else)

| Path | Crate / side | Change |
|---|---|---|
| `crates/domain/src/echo.rs` | domain, shared | add `EchoFilter::expire` only |
| `crates/domain/src/pending.rs` (new) | domain, shared | `PendingRequests` |
| `crates/domain/src/lib.rs` | domain | `pub mod pending;` |
| `crates/app/src/lib.rs` | app | `pub mod client;`, update the crate doc |
| `crates/app/src/client/mod.rs` (new) | app, client | `pub mod ports; pub mod session;` plus a module doc |
| `crates/app/src/client/ports.rs` (new) | app, client | the four ports, their error and event types |
| `crates/app/src/client/session.rs` (new) | app, client | `ClientSession`, inputs, notices, errors, constants |
| `crates/app/src/client/session/tests.rs` (new) | app, client | `#[cfg(test)]` scenarios (declared `#[cfg(test)] mod tests;` in `session.rs`) |
| `crates/app/src/testing.rs` | app | `mod client; pub use client::{...};`, and the module doc now says "server and client ports" |
| `crates/app/src/testing/client.rs` (new) | app, client | `ManualLocalClock`, `FakeGateway`, `FakePlayer`, `FixedFingerprinter` |

**New ports (authorized):** `LocalClock`, `SessionGateway`, `MediaPlayer`,
`MediaFingerprinter`, all in `app::client::ports`. No new dependency edge,
external crate, `Cargo.toml` change, or protocol message. `tokio` stays a
dev-dependency of `app`, already with `rt` and `macros`.

Do NOT modify: anything in `domain` other than the three rows above
(`drift.rs`, `view.rs`, and `clock.rs` are final), `app::server`, the
existing server fakes in `testing.rs`, `protocol`, any adapter or `bin-*`,
any `Cargo.toml`, `CLAUDE.md`, `docs/architecture.md`, `.claude/`.

## Steps

After each step: `cargo test -p <crate>` and `cargo clippy -p <crate>
--all-targets`. Doctests first on every public item (success, then each
`# Errors` arm). Plan-003/005 lesson: clippy `too_many_lines` (100) fires
on big functions and big test functions. Keep `handle` as a dispatcher
over small helpers, and group scenarios into several test functions. Never
`#[allow]` it.

### Step 1: domain (shared, pure)

**`echo.rs`**, a new method that delegates to the existing private
`drop_expired`:

```rust
/// Drops expectations older than [`ECHO_WINDOW`] at `now`, so a command
/// whose echo never came stops counting as pending.
pub fn expire(&mut self, now: LocalInstant) { self.drop_expired(now); }
```

Doctest: `expect(Pause, LocalInstant(0))`; `expire(LocalInstant(3_000))`
leaves `pending() == 1` (exactly at the window is kept); `expire(LocalInstant(3_001))`
gives `0`.

**`pending.rs`** (new):

```rust
//! This client's requests the server hasn't fully answered yet. The server
//! replies to each connection's requests in order, exactly once, and an
//! accepted change reaches the client as a broadcast after the reply.

/// Counts unanswered requests and remembers the highest revision an
/// accepted request produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingRequests { outstanding: usize, settle_at: Revision }

impl PendingRequests {
    #[must_use] pub const fn new() -> Self;             // 0 outstanding, Revision(0)
    pub fn sent(&mut self);                              // outstanding.saturating_add(1)
    pub fn accepted(&mut self, revision: Revision);      // outstanding.saturating_sub(1); settle_at = settle_at.max(revision)
    pub fn rejected(&mut self);                          // outstanding.saturating_sub(1)
    /// No request unanswered, and the view has reached every accepted revision.
    #[must_use] pub fn is_settled(&self, view: Revision) -> bool { self.outstanding == 0 && view >= self.settle_at }
    #[must_use] pub fn outstanding(&self) -> usize;
}
impl Default for PendingRequests { fn default() -> Self { Self::new() } }
```

Doctest: `sent`, `accepted(Revision(6))`. Not settled at view `Revision(5)`,
settled at `Revision(6)`.

`#[cfg(test)]` table (ops, then `is_settled(view)`):

| Row | Ops | View | Settled |
|---|---|---|---|
| nothing sent | — | 0 | true |
| sent, unanswered | sent | 5 | false |
| accepted, view one behind | sent, accepted(6) | 5 | false |
| accepted, view at it | sent, accepted(6) | 6 | true |
| accepted, view past it | sent, accepted(6) | 7 | true |
| accepted no-op (revision = view) | sent, accepted(5) | 5 | true |
| rejected | sent, rejected | 5 | true |
| two sent, one answered | sent, sent, accepted(6) | 6 | false |
| stray reply doesn't underflow | accepted(3), then sent | 5 | false, outstanding 1 |
| keeps the highest revision | sent, sent, accepted(7), accepted(6) | 6 / 7 | false / true |

### Step 2: `app::client::ports` (client)

Follow `app::server::ports` exactly in style: every method is
`fn ...(&self, ...) -> impl Future<Output = ...> + Send`, and each trait
gets `impl<P: Trait + Sync> Trait for &P` and `impl<P: Trait + Send + Sync>
Trait for Arc<P>` forwarding impls. Doc comments carry the contract the
adapters (plans 007+) must meet, so write them as given.

```rust
/// The client's monotonic clock, in integer milliseconds. Never compared
/// with server time except through a `ClockOffset`.
pub trait LocalClock { fn now(&self) -> LocalInstant; }  // sync, like ServerClock

/// Why the server refused a request. Adapters map the protocol's error
/// codes: room_not_found -> RoomNotFound, room_full -> RoomFull, not_host ->
/// NotHost, no_active_media -> NoActiveMedia, invalid_request -> Invalid,
/// every other code -> Internal (they mean a client bug or a server fault).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason { RoomNotFound, RoomFull, NotHost, NoActiveMedia, Invalid, Internal }

/// A refusal from the server, with its human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Rejection { pub reason: RejectReason, pub message: String }

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GatewayError {
    #[error("the server refused: {0}")]
    Rejected(Rejection),
    #[error("the connection to the server is closed")]
    Disconnected,
}

/// Something the server sent, delivered to the client's event loop in the
/// order it arrived on the wire (replies and broadcasts through one channel:
/// `accepted` must reach the loop before the broadcast that follows it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    Update(RoomUpdate),
    Accepted { revision: Revision },
    Rejected(Rejection),
    /// `sent` is the ping's own local stamp, echoed back.
    Pong { sent: LocalInstant, server: ServerInstant },
    Disconnected,
}

/// The connection to the server. `create_room`/`join_room` wait for the
/// reply. Every other request returns once queued; its reply arrives later
/// as a `ServerEvent`. `Disconnected` once the connection is gone.
pub trait SessionGateway {
    fn create_room(&self, name: DisplayName, media: Vec<MediaItem>)
        -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send;
    fn join_room(&self, code: RoomCode, name: DisplayName)
        -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send;
    fn send_intent(&self, intent: PlaybackIntent) -> impl Future<Output = Result<(), GatewayError>> + Send;
    fn select_media(&self, fingerprint: Option<MediaFingerprint>) -> impl Future<Output = Result<(), GatewayError>> + Send;
    fn ping(&self, sent: LocalInstant) -> impl Future<Output = Result<(), GatewayError>> + Send;
    /// Closes the connection, which leaves the room. Never fails.
    fn leave(&self) -> impl Future<Output = ()> + Send;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlayerError {
    #[error("the player has exited")]
    Exited,
    #[error("player failure: {0}")]
    Failed(String),
}

/// The local media player. Its events (`PlayerEvent`) reach the client's
/// event loop as inputs, never through a callback.
pub trait MediaPlayer {
    /// Opens `path` paused at the start and returns its duration once known.
    fn load(&self, path: &Path) -> impl Future<Output = Result<Millis, PlayerError>> + Send;
    fn status(&self) -> impl Future<Output = Result<PlayerStatus, PlayerError>> + Send;
    fn command(&self, command: PlayerCommand) -> impl Future<Output = Result<(), PlayerError>> + Send;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot fingerprint the file: {0}")]
pub struct FingerprintError(pub String);

/// Computes a media file's fingerprint (the file is read by the adapter;
/// only the fingerprint goes further).
pub trait MediaFingerprinter {
    fn fingerprint(&self, path: &Path) -> impl Future<Output = Result<MediaFingerprint, FingerprintError>> + Send;
}
```

`PlayerStatus` is `domain::drift::PlayerStatus`. `PlayerCommand` and
`PlayerEvent` are from `domain::echo`. `RoomUpdate` and `RoomViewParts`
are from `domain::view`. Don't define parallel types.

### Step 3: fakes in `app::testing` (`testing/client.rs`)

`testing.rs` gets `mod client;` and `pub use client::{FakeGateway,
FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};`. Reuse
the style of the existing fakes: `std::sync::Mutex` through the existing
`lock` helper (make it `pub(crate)` or `pub(super)` if needed), and
methods that compute eagerly and return `std::future::ready(..)`. Never
hold a guard across an await. Each public item gets a short doctest.

- **`ManualLocalClock`**: a copy of `ManualClock` (`new`, `set`,
  `advance`, saturating, `AtomicU64::try_update`) over `LocalInstant`,
  implementing `LocalClock`. Separate type, so tests can skew the two
  clocks.
- **`GatewayCall`** (`Debug, Clone, PartialEq, Eq`): `CreateRoom { name:
  DisplayName, media: Vec<MediaItem> } | JoinRoom { code: RoomCode, name:
  DisplayName } | Intent(PlaybackIntent) | SelectMedia(Option<MediaFingerprint>)
  | Ping(LocalInstant) | Leave`.
- **`FakeGateway`**: `new(reply: Result<RoomViewParts, GatewayError>)`.
  `create_room` and `join_room` both record the call and return a clone of
  `reply`. `calls()` returns a copy; `take_calls()` returns and clears.
  `disconnect()`: after it, every method except `leave` returns
  `Err(Disconnected)` without recording. `leave` always records `Leave`.
- **`FakePlayer`**: `new(duration: Millis)`, status paused at 0 and not
  seeking. `load` records the path (`loaded() -> Vec<PathBuf>`), resets the
  status to paused at 0, and returns `duration`. `status` returns the
  current status. `command` records it (`commands()`, `take_commands()`)
  and applies it to the status: `Seek(p)` sets `position = p`, `Pause`
  sets `paused = true`, `Resume` sets `paused = false`. It never sets
  `seeking`. `set_status(PlayerStatus)` overrides the status. `exit()`:
  after it, every method returns `Err(PlayerError::Exited)`. It emits no
  events: tests pass `ClientInput::Player(..)` to the session themselves,
  which is how events arrive by design.
- **`FixedFingerprinter`**: `new(fp)` returns `Ok(fp.clone())` for any
  path. `failing(reason: &str)` returns `Err(FingerprintError(reason.into()))`.

### Step 4: `app::client::session` (client)

```rust
/// Pings sent when a session starts, so an offset is known within one round trip.
pub const INITIAL_PINGS: usize = 5;
/// Local time between later pings (clocks drift; samples go stale).
pub const PING_INTERVAL: Millis = Millis(10_000);
/// Clock samples kept; the oldest is dropped beyond this.
pub const MAX_SAMPLES: usize = 16;

/// Everything that drives a session, merged into one stream by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientInput {
    Server(ServerEvent),
    Player(PlayerEvent),
    PlayerExited,
    /// The user asked for this from the UI (not through the player).
    Request(PlaybackIntent),
    /// The user (the host) picked the active item from the UI.
    SelectMedia(Option<MediaFingerprint>),
    /// The caller's periodic timer (about once a second; the session doesn't care exactly).
    Tick,
}

/// Something the user should be told about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Rejected(Rejection),
    /// The room switched to an item that isn't the local file; the player is held paused.
    MediaMismatch { active: MediaFingerprint },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)] Gateway(#[from] GatewayError),
    #[error(transparent)] Player(#[from] PlayerError),
    #[error(transparent)] Fingerprint(#[from] FingerprintError),
    #[error(transparent)] Media(#[from] MediaError),
    #[error(transparent)] View(#[from] ViewError),
}

pub struct CreateRequest { pub name: DisplayName, pub title: MediaTitle, pub file: PathBuf }
pub struct JoinRequest { pub code: RoomCode, pub name: DisplayName, pub file: PathBuf }

pub struct ClientSession<G, P, C> {
    gateway: G, player: P, clock: C,
    view: RoomView,
    local: MediaFingerprint,      // the loaded file's fingerprint
    echo: EchoFilter,
    pending: PendingRequests,
    samples: Vec<TimeSample>,
    offset: Option<ClockOffset>,
    last_ping: LocalInstant,
}

impl<G: SessionGateway + Sync, P: MediaPlayer + Sync, C: LocalClock + Sync> ClientSession<G, P, C> {
    pub async fn create<F: MediaFingerprinter + Sync>(gateway: G, player: P, clock: C, fingerprinter: F, request: CreateRequest) -> Result<Self, SessionError>;
    pub async fn join<F: MediaFingerprinter + Sync>(gateway: G, player: P, clock: C, fingerprinter: F, request: JoinRequest) -> Result<Self, SessionError>;
    pub async fn handle(&mut self, input: ClientInput) -> Result<Option<Notice>, SessionError>;
    pub async fn leave(self);                          // gateway.leave().await
    #[must_use] pub fn view(&self) -> &RoomView;
    #[must_use] pub fn offset(&self) -> Option<ClockOffset>;
    #[must_use] pub fn local_media(&self) -> &MediaFingerprint;
    /// Whether the room's active item is the loaded file (the player follows the room only then).
    #[must_use] pub fn active_is_local(&self) -> bool;
}
```

**`create`, in this order:** `duration = player.load(&file)?`; `local =
fingerprinter.fingerprint(&file)?`; `item = MediaItem::new(local.clone(),
title, duration)?`; `parts = gateway.create_room(name, vec![item])?`;
`view = RoomView::new(parts)?`; build the session (`last_ping = now`);
`gateway.select_media(Some(local.clone()))?` then `pending.sent()`; the
ping burst.

**`join`, in this order:** `parts = gateway.join_room(code, name)?`; `view
= RoomView::new(parts)?`; `player.load(&file)?` (the duration is ignored:
the room's item carries it); `local = fingerprinter.fingerprint(&file)?`;
build the session; the ping burst.

**Ping burst:** `now = clock.now()` read once; `INITIAL_PINGS` times
`gateway.ping(now)`; `last_ping = now`.

**`handle`:** a dispatcher; each arm calls a small private helper:

```rust
let notice = match input {
    ClientInput::Player(event) => { self.on_player_event(event).await?; return Ok(None); } // no correction after
    ClientInput::PlayerExited => return Err(PlayerError::Exited.into()),
    ClientInput::Server(ServerEvent::Disconnected) => return Err(GatewayError::Disconnected.into()),
    ClientInput::Server(ServerEvent::Update(update)) => self.on_update(update)?,
    ClientInput::Server(ServerEvent::Accepted { revision }) => { self.pending.accepted(revision); None }
    ClientInput::Server(ServerEvent::Rejected(r)) => { self.pending.rejected(); Some(Notice::Rejected(r)) }
    ClientInput::Server(ServerEvent::Pong { sent, server }) => { self.on_pong(sent, server); None }
    ClientInput::Request(intent) => { self.gateway.send_intent(intent).await?; self.pending.sent(); None }
    ClientInput::SelectMedia(fp) => { self.gateway.select_media(fp).await?; self.pending.sent(); None }
    ClientInput::Tick => { self.maybe_ping().await?; None }
};
self.correct().await?;
Ok(notice)
```

`SelectMedia` from a non-host is still sent; the server answers
`not_host` and the user gets `Notice::Rejected`. The server decides.

**`on_update`:** the active fingerprint before; `self.view.apply(update)?`
(`Stale` changes nothing; any error ends the session); then, if the active
fingerprint changed to `Some(fp)` and `fp != self.local`, return
`Some(Notice::MediaMismatch { active: fp.clone() })`, else `None`. No
notice when the mismatched item merely changes playback state.

**`on_pong`:**

```rust
let received = self.clock.now();
// A monotonic clock never runs backwards; drop a sample that claims it did.
let Ok(sample) = TimeSample::new(sent, server, received) else { return };
self.samples.push(sample);
if self.samples.len() > MAX_SAMPLES { self.samples.remove(0); }
self.offset = ClockOffset::estimate(&self.samples);
```

**`maybe_ping`:** `now = clock.now()`. If `now.saturating_since(last_ping)
>= PING_INTERVAL` (exactly at the interval pings), then `gateway.ping(now)`
and `last_ping = now`.

**`on_player_event`:**

```rust
let now = self.clock.now();
if self.echo.classify(event, now) == Origin::Echo { return Ok(()); }
if !self.active_is_local() { return Ok(()); } // the player isn't following the room
self.gateway.send_intent(event.intent()).await?;
self.pending.sent();
```

**`correct`** (the drift-correction use case; runs after every input
except player events):

```rust
let now = self.clock.now();
self.echo.expire(now);
if self.echo.pending() > 0 || !self.pending.is_settled(self.view.revision()) {
    return Ok(());
}
let fix = match self.view.active() {
    Some(active) if *active.fingerprint() == self.local => {
        let Some(offset) = self.offset else { return Ok(()) }; // no clock estimate yet
        let target = *active.playback(); // Copy: no borrow of the view across the await
        let status = self.player.status().await?;
        correction(&target, &offset, now, status)
    }
    // Nothing to follow (no active item, or another file): hold the player paused.
    _ => {
        let status = self.player.status().await?;
        Correction { seek: None, pause: (!status.paused).then_some(true) }
    }
};
for command in fix.commands() {
    self.echo.expect(command, now);
    self.player.command(command).await?;
}
Ok(())
```

All clock conversion stays inside `domain::drift::correction` (through
`ClockOffset::to_server`). The session never builds a `ServerInstant`.

**Doctests on `session.rs`** (hidden `# #[tokio::main(flavor =
"current_thread")]`, as in `submit_intent.rs`; `Arc` fakes so they stay
observable after being moved in):
- `join`: the fixture below gives calls `[JoinRoom { K7Q2XM, Bo },
  Ping(1_000) ×5]`, `player.loaded() == ["film.mkv"]`, `offset() ==
  None`, `active_is_local()`. `# Errors`: a gateway replying
  `Err(Rejected(RoomNotFound))` gives `SessionError::Gateway(..)` and
  `player.loaded()` is empty.
- `create`: Ana with title "Film", a `FakePlayer::new(Millis(5_400_000))`,
  and gateway parts (`me = host = 1`, revision 0, media `[film item]`,
  active `None`) give calls `[CreateRoom { Ana, [film item] },
  SelectMedia(Some(film)), Ping(1_000) ×5]`. `# Errors`:
  `FakePlayer::new(Millis(0))` gives `SessionError::Media(MediaError::ZeroDuration)`
  and no gateway calls.
- `handle`: scenario D below (a remote play becomes `[Seek(10_000),
  Resume]`).

**Test fixture** (`session/tests.rs`, helper returning a struct of `Arc`
fakes plus the session):
- film = `MediaFingerprint::parse("film")`, item "Film", 5_400_000 ms;
  other = `"other"`, item "Other", 3_000_000 ms.
- parts: code `K7Q2XM`, `me: MemberId(2)` (Bo), `host: MemberId(1)` (Ana),
  `revision: Revision(4)`, members `[Ana, Bo]`, media `[film, other]`,
  active `Some(ActiveMedia::new(film, PlaybackState::paused(Millis(0),
  Millis(5_400_000))?))`.
- `ManualLocalClock::new(LocalInstant(1_000))`, `FakePlayer::new(Millis(5_400_000))`,
  `FixedFingerprinter::new(film)`, file `"film.mkv"`, joined.
- **synced** = fixture + clock set to 1_200 + `Pong { sent: LocalInstant(1_000),
  server: ServerInstant(50_120) }`, giving offset 49_020 and uncertainty 100.
  Then clear the recorded calls and commands.
- **play(rev)** = `Update(PlaybackChanged { active: Some(film playing
  from 0 since ServerInstant(50_000)), revision })`. At local 10_980 the
  server time is 60_000 and the expected position is 10_000.

**Scenarios** (group into about five test functions):

| | Setup | Inputs | Expect |
|---|---|---|---|
| C | fixture | the synced pong | `offset()` = 49_020 ± 100 |
| D | synced, clock 10_980 | play(5) | `Ok(None)`; commands `[Seek(10_000), Resume]`; revision 5 |
| E | after D, clock 11_000 | `Player(Seeked { to: 10_000 })`, `Player(Resumed)` | both echoes: no `Intent` call |
| F | after D (no echoes delivered), `set_status` paused at 0 | Tick at 13_980; Tick at 13_981 | first: no commands (waiting on echoes, at the window); second: expired, commands `[Seek(13_001), Resume]` |
| G | after D+E, `set_status` paused at 10_500, clock 11_480 | `Player(Paused)`; Tick (11_500); `Accepted { Revision(6) }`; `Update(PlaybackChanged { film paused at 10_550, Revision(6) })` | `Intent(Pause)` sent; no commands after any of the four (held, then within `PAUSED_TOLERANCE`) |
| H | synced, `set_status` playing at 0 | `Request(Pause)`; `Accepted { Revision(4) }` (no-op) | `Intent(Pause)`; after Accepted, settled: commands `[Pause]` |
| I | synced | `Request(Play)`; `Rejected(NoActiveMedia, "x")` | `Ok(Some(Notice::Rejected(..)))` |
| J | synced | `Update(MemberJoined { Cy (3), Revision(6) })` | `Err(SessionError::View(ViewError::Gap { expected: Revision(5), got: Revision(6) }))` |
| K | synced | `Update(MemberJoined { Cy, Revision(4) })` | `Ok(None)`, view unchanged (stale) |
| L | synced, `set_status` playing at 0 | `Update(PlaybackChanged { other paused at 0, Revision(5) })`; `Player(Resumed)`; `Update(PlaybackChanged { other playing.., Revision(6) })` | first: `Some(MediaMismatch { other })`, `!active_is_local()`, commands `[Pause]`; second: no `Intent`; third: `Ok(None)` |
| M | fixture (no pong), clock 10_980 | play(5) | no commands (no offset) |
| N | synced (last ping at 1_000) | Ticks at 10_999, 11_000, 20_999, 21_000 | pings only `Ping(11_000)`, `Ping(21_000)` |
| O | fixture | pong 0: clock 1_000, `sent 1_000, server 50_000` (rtt 0); then for i in 1..=16: `sent = 2_000·i`, clock `sent + 200`, `server = sent + 49_100` | after i = 15 (16 samples): uncertainty 0; after i = 16: uncertainty 100 (the zero-rtt sample dropped); offset 49_000 throughout |
| P | synced | `Server(Disconnected)`; `PlayerExited`; `gateway.disconnect()` then `Request(Play)` | `Err(Gateway(Disconnected))`, `Err(Player(Exited))`, `Err(Gateway(Disconnected))` |
| Q | synced, `set_status` playing at 0 | `Update(PlaybackChanged { None, Revision(5) })` | commands `[Pause]` |
| R | fixture, `FixedFingerprinter::failing("x")` | join | `Err(SessionError::Fingerprint(..))` |
| S | synced | `leave()` | last call `Leave` |

Row F arithmetic: the expectations were recorded at 10_980, so 13_980 is
exactly `ECHO_WINDOW` (kept: still waiting), and 13_981 is one past
(expired). Local 13_981 is server 63_001, so the expected position is
13_001. Ticks also ping here; assert on player commands only.

## Acceptance checks

1. `scripts/check.sh`: all four steps pass.
2. `cargo test -p domain pending` and `cargo test -p domain echo`: the
   `PendingRequests` table (every row above) and the `expire` doctest pass.
3. `cargo test -p app client`: scenarios C–S pass. Every row is present.
4. `cargo tree -p app -e normal --depth 1`: only `domain` and `thiserror`.
5. `grep -nE 'ServerInstant\(' crates/app/src/client/session.rs`: matches
   only in `///` doctest lines.
6. `git status --short`: only the files in the table (4 modified, 6 new).

## Out of scope

- Any adapter, `bin-client`, or the production `LocalClock` (roadmap 2–4).
- Mapping `protocol` DTOs to `RoomViewParts`, `RoomUpdate`, or
  `RejectReason` (the port docs state the mapping; `adapter-ws-client`
  implements it).
- Chat (`SendChat`, incoming chat), `add_media`, verifying non-active
  items, a UI snapshot or sink type beyond the accessors above, rate
  nudging, reconnect or resync, the two-clients-one-server test (roadmap 2).
- Changes to thresholds in `domain::drift`/`domain::echo`.

## Risks / notes for the implementer

- **Already handled, do not "fix":** the session never waits for replies
  in `handle`; no request ids in the port; the joiner's `load` duration is
  ignored; a non-host's `SelectMedia` is still sent; stale updates are
  silently ignored; a `TimeSample` error is silently dropped.
- **`pending.sent()` goes after the send succeeds.** A failed send ends
  the session anyway.
- **No correction after a player event.** The event just sent an intent
  (not settled) or was an echo. Every other input runs `correct`.
- **Borrow across `.await` in `correct`:** copy `PlaybackState` out
  (`*active.playback()`, it's `Copy`) before awaiting `status()`.
- **`FakePlayer` applies commands to its status.** That is what makes
  rows G and H come out without commands after settling; scenario D's
  follow-ups depend on it.
- **Row G check:** room paused at 10_550, player paused at 10_500, so the
  diff is 50 ≤ 100: no seek. If a command appears, check that the hold
  (`is_settled`) is evaluated against the view revision *after*
  `on_update` applied the broadcast.
- If `testing.rs`'s private `lock` helper is needed in `testing/client.rs`,
  make it `pub(super)` rather than copying it.
- Doctests that move `Arc` fakes into the session must `clone()` them
  first to keep a handle for assertions.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip (no
  follow-ups). About 110k tokens, 16 tool uses, 3 min 7 s.
- **Verification:**
  - **Diff:** compared against `ed53c8e`. Only files in "Files to touch"
    changed (4 modified, 6 new). No new `#[allow]`/`#[expect]`. `lock`
    became `pub(super)`, as the plan allowed.
  - **Domain:** `EchoFilter::expire` delegates to `drop_expired` (the
    window boundary is kept). `PendingRequests` matches the sketch, with all
    10 table rows.
  - **Ports:** all four have `&P` and `Arc<P>` forwarding impls. The doc
    comments carry the adapter contract (the `RejectReason` mapping, wire
    order, load paused at the start). Every type comes from `domain`; there
    are no parallel types.
  - **Session:** `create`/`join` follow the ordered steps. `handle` is a
    dispatcher that skips correction only after player events. `correct`
    expires first, gates on echoes, pending requests, and the offset, and
    copies `PlaybackState` before the await. The clock converts only
    inside `domain::drift::correction`. Acceptance check 5's grep found
    `ServerInstant(` only in doctest lines.
  - **Tests:** scenarios C–S, one function each. Row G really tests the
    hold: without it, the tick would send `Resume` (room playing, player
    paused).
- **Checks, re-run by the verifier:** `scripts/check.sh` all pass, 228 tests
  (up from 198). Acceptance checks 1–6 pass (`cargo test -p app client`:
  17 passed; `cargo tree -p app`: only `domain` and `thiserror`).
- **Deviations:**
  1. Accepted: `#[must_use]` on `take_calls`/`take_commands` (clippy
     `must_use_candidate`), extra derives on `CreateRequest`/`JoinRequest`,
     and `unwrap_or_default` in a fake's doctest.
  2. **Fixed by hand:** in row O, the expected uncertainty for i < 15 was
     read from the value under test, so the assertion was a no-op. It is
     now `0` for every i ≤ 15 and `100` at i = 16.
- **Notes for next time:** the largest diff so far (about 1,900 lines, most
  of it doctests and fakes) for about 110k tokens, similar to plans 002–003.
  Exact scenario rows with precomputed clock arithmetic carried over
  without questions. The one slip was a "throughout" row that was vague
  about the intermediate values: tables should state every expected value,
  not just the boundary ones.
