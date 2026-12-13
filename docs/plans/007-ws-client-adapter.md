# Plan 007: `adapter-ws-client` (WebSocket `SessionGateway`)

## Context / why

Roadmap item 2 (architecture.md, Roadmap). Plan 006 defined
`app::client::ports::SessionGateway` and drove `ClientSession` against
`FakeGateway`. This plan implements the port over a real WebSocket, so a
client can talk to the real server. It adds `adapter-ws-client` and a
two-clients-one-server test against the real `adapter-ws-server`. Read
architecture.md's Wire protocol (v1) and Ports (client) sections, and the
doc comments in `crates/app/src/client/ports.rs`. They are the contract
this adapter implements.

Design decisions (made with the user; the verifier records them in
architecture.md):

1. **TLS: rustls with its default provider (aws-lc-rs) and webpki roots.**
   Clients reach the server at `wss://<machine>.<tailnet>.ts.net/ws`
   through Tailscale Funnel (architecture.md, Users and deployment), which
   serves a Let's Encrypt certificate. The roots are compiled in, so the
   OS certificate store doesn't matter. Cross-compiling `aws-lc-sys` to
   `x86_64-pc-windows-gnu` is not verified yet. That check belongs to
   roadmap 6, with native-tls as a Windows-only fallback.
2. **The two-clients-one-server test lives in a new test-only crate,
   `bin-e2e`.** `check-deps.py` forbids adapter -> adapter edges, dev
   dependencies included. A `bin-*` crate may depend on both adapters.
3. **The adapter remembers the room's media list.** `ActiveMediaDto`
   carries only a fingerprint, but `PlaybackState` needs the item's
   duration. The connection keeps the snapshot's `MediaItem`s and looks
   up the active item there. No protocol change. A fingerprint not in the
   list is a protocol violation.

Decided here (no user input needed, but the implementer must not change
them):

- `WsGateway::connect(url)` does the TCP/TLS/WebSocket handshake **and**
  `hello`/`welcome`, all within `CONNECT_TIMEOUT` (10 s). It returns the
  gateway plus an `mpsc::Receiver<ServerEvent>`, which `bin-client` will
  merge into its input channel. Connecting is not part of the port. Only
  the composition root calls it.
- **Any server output the adapter can't map is a protocol violation:**
  bad JSON, a binary frame, a domain parse failure, an unknown request id,
  or a `welcome` after the handshake. The adapter logs it
  (`tracing::warn!`), closes the socket, and reports
  `ServerEvent::Disconnected`. Server and client are built from one
  workspace, so nothing tolerates unknown messages.
- **`leave` closes the socket and sends no `Disconnected` event.** The
  event channel just ends (`recv()` returns `None`). The same happens when
  every `WsGateway` is dropped, or when the event receiver is dropped.
- **No dead-link timeout.** The session's `time_ping` every 10 s keeps the
  Funnel connection busy. Detecting a silently dead link only pays off
  together with reconnecting (open question 6), so it stays out.

Verified library facts (checked against the sources in `~/.cargo/registry`
and a scratch build on this machine; do not re-derive them):

- **tokio-tungstenite 0.30 / tungstenite 0.30** (already the workspace
  entry, `tokio-tungstenite = "0.30"`):
  - `tokio_tungstenite::connect_async(url: &str)` returns
    `Result<(WebSocketStream<MaybeTlsStream<TcpStream>>, Response),
    tungstenite::Error>`. It needs the `connect` feature, which is a
    default feature.
  - `Message::Text(Utf8Bytes)`: build one with
    `Message::Text(json_string.into())` (`impl From<String> for
    Utf8Bytes`) and read it with `text.as_str()`.
  - `WebSocketStream::close(&mut self, Option<CloseFrame>)` sends a
    Close frame. After it, keep reading until `None` or `Err` so the close
    handshake completes.
  - **Reading replies to Ping frames automatically.** tungstenite queues
    the Pong and flushes it on the next read. Keep one task that owns the
    whole stream and polls `next()`. Do not `split()` it. `Ping`/`Pong`
    messages still come out of `next()`: ignore them.
  - `next()` (`StreamExt`) and `mpsc::Receiver::recv` are cancel-safe, so
    both can sit in one `tokio::select!` (the same shape as
    `adapter-ws-server`'s `connection::run`).
  - `size_of::<tungstenite::Error>()` is 32 bytes. Wrapping it in an error
    enum does not trip clippy `result_large_err`, so don't box it.
  - `accept_async(TcpStream)` (needs the `handshake` feature, also a
    default) gives the tests a scripted server.
- **TLS:** the feature `rustls-tls-webpki-roots` pulls in rustls with
  `default-features = false`, which means *no crypto provider*. Without
  one, the first `wss://` connect panics: "Could not automatically
  determine the process-level CryptoProvider". `rustls::crypto::ring::
  default_provider()` is `#[deprecated]` since rustls 0.23.48 and would
  fail `-D warnings`. So the adapter depends on `rustls = "0.23"` with
  default features (aws-lc-rs) and **installs the provider explicitly**:
  `let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();`.
  `Err` only means a provider is already installed, which is fine. An
  explicit call keeps working even if another crate later enables ring,
  and it also counts as a use of `rustls` (cargo 1.100 warns about
  dependencies that are only there for their features). Checked here:
  aws-lc-sys builds with only `gcc` (no cmake or nasm), about 15 s, and
  a scratch client completed a `wss://` handshake with this setup.
- An `async fn` in the `impl` satisfies a trait method declared
  `fn m(&self, ..) -> impl Future<Output = T> + Send`. This was checked
  to compile, `Send`, and clippy-pedantic clean on this toolchain, with
  `mpsc`/`oneshot` awaits inside.

Server behavior the adapter relies on (architecture.md, Wire protocol):
every inbound message gets exactly one reply, in order. `accepted`
precedes the broadcast it causes. Broadcasts have no `request_id`. On a
client Close frame the server breaks its loop without replying and the
member leaves the room. After `unsupported_version` the server closes.

## Skills to load

`ports-and-adapters, wire-protocol, testing-patterns, rust-idioms`

## Files to touch (and nothing else)

| Path | Crate / side | Change |
|---|---|---|
| `Cargo.toml` | workspace | add `rustls = "0.23"` and `adapter-ws-client = { path = "crates/adapter-ws-client" }` to `[workspace.dependencies]` |
| `Cargo.lock` | workspace | regenerated by cargo |
| `crates/adapter-ws-client/Cargo.toml` (new) | adapter, client | manifest (step 1) |
| `crates/adapter-ws-client/src/lib.rs` (new) | adapter, client | crate doc, constants, `WsGateway`, `ConnectError`, `connect`, the `SessionGateway` impl |
| `crates/adapter-ws-client/src/connection.rs` (new) | adapter, client | `Command`, `Wire` (request ids, waiters, media list, inbound dispatch), the socket task `run` |
| `crates/adapter-ws-client/src/mapping.rs` (new) | adapter, client | pure DTO <-> domain mapping, `MappingError`, unit tests |
| `crates/adapter-ws-client/tests/gateway.rs` (new) | adapter, client | integration tests against a scripted server |
| `crates/bin-e2e/Cargo.toml` (new) | bin (test-only) | manifest (step 5) |
| `crates/bin-e2e/src/lib.rs` (new) | bin | only a `//!` crate doc |
| `crates/bin-e2e/tests/two_clients.rs` (new) | bin | the two-clients-one-server scenario |

**New dependency edges (authorized):** `adapter-ws-client` -> `app`,
`domain`, `protocol`; `bin-e2e` (dev) -> `adapter-ws-server`,
`adapter-ws-client`, `app`, `domain`. **New external crates (authorized,
adapter only):** `rustls`, and `tokio-tungstenite` as a normal dependency
of `adapter-ws-client`. **No new port, no protocol message, no change to
`domain`/`app`/`protocol`.**

Do NOT modify: `domain`, `app` (ports and fakes are final), `protocol`,
`adapter-ws-server`, `bin-server`, `scripts/`, `CLAUDE.md`,
`docs/architecture.md`, `.claude/`.

## Steps

Layers: adapter (client side) first, then the test-only composition crate.

### Step 1: manifests

`Cargo.toml` (workspace): add the two `[workspace.dependencies]` entries
from the table.

`crates/adapter-ws-client/Cargo.toml`:

```toml
[package]
name = "adapter-ws-client"
description = "Client-side WebSocket adapter: implements SessionGateway"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
app.workspace = true
domain.workspace = true
protocol.workspace = true
tokio-tungstenite = { workspace = true, features = ["rustls-tls-webpki-roots"] }
rustls.workspace = true
futures-util = { workspace = true, features = ["sink", "std"] }
serde_json.workspace = true
thiserror.workspace = true
tracing.workspace = true
tokio = { workspace = true, features = ["rt", "sync", "macros", "time", "net"] }

[lints]
workspace = true
```

(`net` because `connection.rs` names `tokio::net::TcpStream`; the tests
use the same features, so there are no dev-dependencies.)

### Step 2: `mapping.rs` (pure, `pub(crate)`)

Everything here is synchronous and free of I/O. Types: `protocol::*` on
one side, domain types on the other.

```rust
/// A request on its way out, before it gets a request id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outgoing {
    CreateRoom { name: DisplayName, media: Vec<MediaItem> },
    JoinRoom { code: RoomCode, name: DisplayName },
    Intent(PlaybackIntent),
    SelectMedia(Option<MediaFingerprint>),
    Ping(LocalInstant),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum MappingError {
    #[error(transparent)] Code(#[from] RoomCodeError),
    #[error(transparent)] Member(#[from] MemberError),
    #[error(transparent)] Media(#[from] MediaError),
    #[error(transparent)] Playback(#[from] PlaybackError),
    #[error("active item {0} is not in the room's media")]
    UnknownActive(MediaFingerprint),
}

pub(crate) fn client_message(request_id: u64, outgoing: Outgoing) -> ClientMessage;
pub(crate) fn reject_reason(code: &ErrorCode) -> RejectReason;
pub(crate) fn member(dto: &MemberDto) -> Result<Member, MappingError>;
pub(crate) fn active(dto: &ActiveMediaDto, media: &[MediaItem]) -> Result<ActiveMedia, MappingError>;
pub(crate) fn view_parts(me: u64, room: &RoomSnapshot) -> Result<RoomViewParts, MappingError>;
```

- `client_message`: `CreateRoom` -> `display_name: name.as_str().to_owned()`,
  and each item becomes `MediaItemDto { fingerprint:
  item.fingerprint().to_string(), title: item.title().to_string(),
  duration_ms: item.duration().0 }`. `JoinRoom` -> `code:
  code.as_str().to_owned()`. `Intent(Play | Pause | Seek(Millis(p)))` ->
  `Play`/`Pause`/`Seek { position_ms: p }`. `SelectMedia(fp)` ->
  `fingerprint: fp.map(|f| f.as_str().to_owned())`. `Ping(LocalInstant(t))`
  -> `TimePing { client_sent_ms: t }`. `hello` is not an `Outgoing`: only
  `connect` sends it.
- `reject_reason`: an **exhaustive match, no `_` arm** (a new code must
  be a compile error). `RoomNotFound`, `RoomFull`, `NotHost`, and
  `NoActiveMedia` map to the same-named variants, `InvalidRequest` to
  `Invalid`, and the other six (`UnsupportedVersion`, `HelloRequired`,
  `MalformedMessage`, `AlreadyInRoom`, `NotInRoom`, `Internal`) to
  `Internal`. This is the mapping in the `RejectReason` doc in `ports.rs`.
- `member`: `Member { id: MemberId(dto.id), name:
  DisplayName::parse(&dto.display_name)? }`.
- `active`: parse the fingerprint, find the item in `media`, take its
  duration:

  ```rust
  let fingerprint = MediaFingerprint::parse(&dto.fingerprint)?;
  let item = media.iter().find(|i| *i.fingerprint() == fingerprint)
      .ok_or(MappingError::UnknownActive(fingerprint))?;   // move happens only on error
  let playback = match dto.playback {
      PlaybackDto::Paused { at_ms } => PlaybackState::paused(Millis(at_ms), item.duration())?,
      PlaybackDto::Playing { from_ms, since_server_ms } =>
          PlaybackState::playing(Millis(from_ms), ServerInstant(since_server_ms), item.duration())?,
  };
  Ok(ActiveMedia::new(item.fingerprint().clone(), playback))
  ```

  (If the borrow checker objects to `ok_or` moving `fingerprint` while
  `find` borrows it, use `ok_or_else(|| MappingError::UnknownActive(fingerprint.clone()))`.)
- `view_parts`: map `media` first (`MediaItem::new(MediaFingerprint::parse,
  MediaTitle::parse, Millis(duration_ms))`, collected into a
  `Result<Vec<_>, _>`), then `active` against that list. `code:
  RoomCode::parse(&room.code)?`, `me: MemberId(me)`, `host:
  MemberId(room.host)`, `revision: Revision(room.revision)`, members via
  `member`. **The snapshot's `chat` is ignored** (`RoomView` has no chat
  yet).

Unit tests (`#[cfg(test)] mod tests` in `mapping.rs`: private items,
which doctests can't reach):

1. `reject_reason_table`: all 11 `ErrorCode`s with the expected
   `RejectReason` from the list above.
2. `client_message_table`: one row per `Outgoing` variant, each with
   request id 7. `CreateRoom` with name "Ana" and the item ("film",
   "Film", 5_400_000), `JoinRoom` with "K7Q2XM"/"Bo", `Intent` for
   `Play`, `Pause`, and `Seek(Millis(60_000))`, `SelectMedia` with
   `Some("film")` and `None`, and `Ping(LocalInstant(1_000))` ->
   `TimePing { request_id: 7, client_sent_ms: 1_000 }`.
3. `view_parts_maps_snapshot`: a `RoomSnapshot` with code "K7Q2XM",
   host 1, revision 3, members Ana (1) and Bo (2), media `[film, 5_400_000]`,
   active film `Playing { from_ms: 1_000, since_server_ms: 50_000 }`, one
   chat message. With `me` = 2 it gives exactly the expected
   `RoomViewParts`: chat dropped, `active = ActiveMedia::new(film,
   PlaybackState::playing(Millis(1_000), ServerInstant(50_000), Millis(5_400_000)))`.
4. `active_not_in_media`: fingerprint "other" against `[film]` ->
   `Err(MappingError::UnknownActive(_))` with "other".
5. `active_past_end`: `Paused { at_ms: 5_400_001 }` against film ->
   `Err(MappingError::Playback(PlaybackError::PastEnd { .. }))`.
6. `member_bad_name`: `display_name: ""` -> `Err(MappingError::Member(_))`.

### Step 3: `connection.rs` (the socket task)

```rust
pub(crate) type Waiter = oneshot::Sender<Result<RoomViewParts, GatewayError>>;
pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(crate) enum Command {
    /// `waiter` is `Some` only for create/join (their reply is awaited).
    Request { outgoing: Outgoing, waiter: Option<Waiter> },
    Leave(oneshot::Sender<()>),
}

/// Per-connection state: request ids, callers awaiting a snapshot, and the
/// room's media list (for the active item's duration).
#[derive(Default)]
struct Wire {
    last_id: u64,
    waiters: HashMap<u64, Waiter>,
    media: Vec<MediaItem>,
}

#[derive(Debug, thiserror::Error)]
enum Violation {
    #[error("unparseable message: {0}")] Json(#[from] serde_json::Error),
    #[error(transparent)] Mapping(#[from] MappingError),
    #[error("reply to unknown request {0}")] UnknownRequest(u64),
    #[error("welcome after the handshake")] LateWelcome,
    #[error("unexpected frame")] Frame,
}
```

`Wire::outbound(&mut self, outgoing, waiter) -> ClientMessage`: first
`self.last_id += 1; let id = self.last_id;`, so ids start at 1 (`hello`
has none). Store the waiter under `id` if there is one, then return
`mapping::client_message(id, outgoing)`.

`Wire::inbound(&mut self, text: &str) -> Result<Option<ServerEvent>,
Violation>`, an exhaustive match on `ServerMessage`:

| Message | Result |
|---|---|
| `Welcome` | `Err(LateWelcome)` |
| `RoomCreated`/`RoomJoined { request_id, member_id, room }` | `waiters.remove(&request_id)` else `Err(UnknownRequest)`, then `view_parts(member_id, &room)?`, then `self.media = parts.media.clone()`, then `let _ = waiter.send(Ok(parts));` -> `Ok(None)` |
| `Error { request_id, code, message }` | `rejection = Rejection { reason: reject_reason(&code), message }`. If `request_id` names a waiter, that waiter gets `Err(GatewayError::Rejected(rejection))` -> `Ok(None)`. Otherwise (no id, or an id with no waiter) -> `Ok(Some(ServerEvent::Rejected(rejection)))` |
| `Accepted { revision, .. }` | `Some(Accepted { revision: Revision(revision) })` |
| `TimePong { client_sent_ms, server_ms, .. }` | `Some(Pong { sent: LocalInstant(client_sent_ms), server: ServerInstant(server_ms) })` |
| `MemberJoined { revision, member }` | `Some(Update(RoomUpdate::MemberJoined { member: mapping::member(&member)?, revision: Revision(revision) }))` |
| `MemberLeft { revision, member_id, host }` | `Some(Update(RoomUpdate::MemberLeft { member: MemberId(member_id), host: MemberId(host), revision: Revision(revision) }))` |
| `PlaybackChanged { revision, active }` | `Some(Update(RoomUpdate::PlaybackChanged { active: active.as_ref().map(\|a\| mapping::active(a, &self.media)).transpose()?, revision: Revision(revision) }))` |

The `run` loop (one task owns the socket; resolve `select!` to a value,
then act, as `adapter-ws-server`'s `run` does):

```rust
enum Input { Command(Option<Command>), Frame(Option<Result<Message, WsError>>) }
enum End { Quiet(Option<oneshot::Sender<()>>), Lost }

pub(crate) async fn run(mut socket: Socket, mut commands: mpsc::Receiver<Command>, events: mpsc::Sender<ServerEvent>) {
    let mut wire = Wire::default();
    let end = loop {
        let input = tokio::select! {
            command = commands.recv() => Input::Command(command),
            frame = socket.next() => Input::Frame(frame),
        };
        match input {
            Input::Command(None) => break End::Quiet(None),           // every WsGateway dropped
            Input::Command(Some(Command::Leave(done))) => break End::Quiet(Some(done)),
            Input::Command(Some(Command::Request { outgoing, waiter })) => {
                let message = wire.outbound(outgoing, waiter);
                if !send(&mut socket, &message).await { break End::Lost; }
            }
            Input::Frame(Some(Ok(Message::Text(text)))) => match wire.inbound(text.as_str()) {
                Ok(Some(event)) => if events.send(event).await.is_err() { break End::Quiet(None) },
                Ok(None) => {}
                Err(violation) => { tracing::warn!("protocol violation: {violation}"); break End::Lost; }
            },
            Input::Frame(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {} // tungstenite answers pings
            Input::Frame(Some(Ok(Message::Binary(_) | Message::Frame(_)))) => {
                tracing::warn!("protocol violation: {}", Violation::Frame); break End::Lost;
            }
            Input::Frame(Some(Ok(Message::Close(_)) | Err(_)) | None) => break End::Lost,
        }
    };
    drop(wire); // waiting create/join callers get Disconnected now, not after the event send below
    drop(commands); // later gateway calls fail with Disconnected before the event is seen
    match end {
        End::Quiet(done) => {
            close(&mut socket).await;
            if let Some(done) = done { let _ = done.send(()); }
        }
        End::Lost => {
            let _ = socket.close(None).await;
            let _ = events.send(ServerEvent::Disconnected).await;
        }
    }
}
```

- `send(socket, &ClientMessage) -> bool` serializes with
  `serde_json::to_string` and sends `Message::Text(json.into())`. `false`
  on either error, exactly like the server's `send`.
- `close(socket)`: `let _ = socket.close(None).await;`, then drain with
  `tokio::time::timeout(CLOSE_TIMEOUT, async { while let Some(Ok(_)) =
  socket.next().await {} })`, ignoring the result. `CLOSE_TIMEOUT` is a
  private `const` of 2 s in `connection.rs`. The server drops the socket
  without answering Close, so `None`/`Err` is the normal end here.
- The rewritten `match` patterns above are a sketch. If clippy wants them
  arranged differently (`match_same_arms`), merge arms but keep every
  `Message` variant explicit (no `_`).

### Step 4: `lib.rs` (public API)

```rust
//! Client-side WebSocket adapter: implements `app::client::ports::SessionGateway`
//! over one connection, speaking the `protocol` crate's JSON messages.
//! (Say also: one task owns the socket; replies and broadcasts reach the
//! event receiver in wire order; `wss://` uses rustls with built-in roots.)

mod connection;
mod mapping;

/// How long `connect` may take, handshake and `hello` included.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Server events buffered for the client's loop. When it is full, the
/// socket stops being read (TCP backpressure; the server drops a member
/// 64 events behind).
pub const EVENT_BUFFER: usize = 64;
const COMMAND_BUFFER: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("cannot connect: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("the server refused the connection: {0}")]
    Refused(String),          // an `error` reply to hello (e.g. unsupported_version); its message
    #[error("unexpected reply to hello: {0}")]
    Protocol(String),         // unparseable text, a binary frame, or any message but welcome/error
    #[error("the server closed the connection during the handshake")]
    Closed,
    #[error("no answer from the server in time")]
    TimedOut,
}

/// The connection to the server. Created by [`WsGateway::connect`].
pub struct WsGateway { commands: mpsc::Sender<Command> }

impl WsGateway {
    pub async fn connect(url: &str) -> Result<(WsGateway, mpsc::Receiver<ServerEvent>), ConnectError>;
    async fn request(&self, outgoing: Outgoing, waiter: Option<Waiter>) -> Result<(), GatewayError>;
}
```

`connect`:

1. Install the provider: `let _ =
   rustls::crypto::aws_lc_rs::default_provider().install_default();`.
   Add a comment saying why (see Context, TLS).
2. `tokio::time::timeout(CONNECT_TIMEOUT, handshake(url))`, where an
   elapsed timeout gives `TimedOut`. `handshake`: `connect_async(url)`,
   send `ClientMessage::Hello { protocol_version: PROTOCOL_VERSION }`
   (a failed send -> `WebSocket`), then read frames. Skip `Ping`/`Pong`.
   For `Text`, parse a `ServerMessage`: `Welcome { .. }` -> done, `Error
   { message, .. }` -> `Refused(message)`, any other message or a parse
   error -> `Protocol(..)`. `Binary`/`Frame` -> `Protocol`. `Close`/`None`
   -> `Closed`. A read `Err(e)` -> `WebSocket(e)`.
3. Create `mpsc::channel(COMMAND_BUFFER)` and `mpsc::channel(EVENT_BUFFER)`,
   `tokio::spawn(connection::run(socket, commands_rx, events_tx))`, and
   return `(WsGateway { commands: commands_tx }, events_rx)`.

Doc comment for `connect`: an `# Examples` block marked `no_run`
(connect to `ws://127.0.0.1:7878/ws`, `join_room`, `events.recv()`),
wrapped in `# #[tokio::main(flavor = "current_thread")]`, plus an
`# Errors` section listing each `ConnectError` variant. The behavior is
tested in `tests/gateway.rs`.

`impl SessionGateway for WsGateway`, written with `async fn`:

- `create_room`/`join_room`: `let (waiter, reply) = oneshot::channel();
  self.request(Outgoing::.., Some(waiter)).await?;
  reply.await.map_err(|_| GatewayError::Disconnected)?`.
- `send_intent`/`select_media`/`ping`: `self.request(Outgoing::.., None).await`.
- `request`: `self.commands.send(Command::Request { .. }).await.map_err(|_|
  GatewayError::Disconnected)`.
- `leave`: `let (done, finished) = oneshot::channel(); if
  self.commands.send(Command::Leave(done)).await.is_ok() { let _ =
  finished.await; }`.

Do not derive `Clone` on `WsGateway`.

### Step 5: `tests/gateway.rs` (adapter integration, scripted server)

The tests need no real server. Each test binds `TcpListener::bind("127.0.0.1:0")`
and builds `url = format!("ws://{addr}/ws")`, then runs the client and
the scripted server side **concurrently** with `tokio::join!`.
`connect` waits for `welcome`, so the server side has to answer in the
same poll set:

```rust
type Server = WebSocketStream<TcpStream>;
async fn accept(listener: TcpListener) -> Server;            // accept + tokio_tungstenite::accept_async
async fn recv(server: &mut Server) -> ClientMessage;         // 5 s timeout, Text frames only, parsed
async fn send(server: &mut Server, message: &ServerMessage);
async fn handshake(listener: TcpListener) -> Server;         // accept, assert recv == Hello { protocol_version: 1 }, send Welcome { 1 }
async fn connected() -> (WsGateway, mpsc::Receiver<ServerEvent>, Server);  // join!(WsGateway::connect(&url), handshake(listener))
async fn next_event(events: &mut mpsc::Receiver<ServerEvent>) -> Option<ServerEvent>;  // 5 s timeout
```

Copy the file-level `#![allow(clippy::unwrap_used, clippy::expect_used,
reason = "...")]` from `adapter-ws-server/tests/rooms.rs`. Use the
fingerprint "film" with duration 5_400_000 throughout.

Tests:

1. `connect_says_hello_and_waits_for_welcome`: `connected()` succeeds.
   The `handshake` assertion is the check.
2. `refused_hello_is_a_connect_error`: the server answers hello with
   `Error { request_id: None, code: UnsupportedVersion, message: "use v1" }`
   -> `Err(ConnectError::Refused(m))` with `m == "use v1"`.
3. `create_room_returns_the_snapshot`: `create_room(Ana, [film])`. The
   server receives exactly `CreateRoom { request_id: 1, display_name:
   "Ana", media: [film dto] }` and replies `RoomCreated { request_id: 1,
   member_id: 1, room }` (revision 0, members [Ana 1], media [film],
   active None, chat []). The result equals the matching
   `RoomViewParts`, and no event is queued (`events.try_recv()` is
   `Err(Empty)`).
4. `refused_join_is_a_gateway_error`: `join_room("K7Q2XM", Bo)`. The
   server receives `JoinRoom { request_id: 1, .. }` and replies `Error {
   request_id: Some(1), code: RoomNotFound, message: "no such room" }`.
   The result is `Err(GatewayError::Rejected(Rejection { reason:
   RoomNotFound, message: "no such room" }))`.
5. `requests_and_replies_keep_wire_order`: join first (snapshot:
   revision 2, members Ana 1 and Bo 2, me 2, media [film], active film
   paused at 0). Then `send_intent(Play)`, `select_media(None)`,
   `ping(LocalInstant(1_000))`, `send_intent(Seek(Millis(60_000)))`. The
   server receives, in order, `Play { request_id: 2 }`, `SelectMedia {
   request_id: 3, fingerprint: None }`, `TimePing { request_id: 4,
   client_sent_ms: 1_000 }`, and `Seek { request_id: 5, position_ms:
   60_000 }`. It then sends, in this order: `Accepted { request_id: 2,
   revision: 3 }`, `PlaybackChanged { revision: 3, active: film Playing {
   from_ms: 0, since_server_ms: 50_000 } }`, `Error { request_id:
   Some(3), code: NotHost, message: "host only" }`, `TimePong {
   request_id: 4, client_sent_ms: 1_000, server_ms: 50_120 }`,
   `MemberJoined { revision: 4, member: Cy 3 }`, `MemberLeft { revision:
   5, member_id: 1, host: 2 }`. The client's events are exactly, in
   order: `Accepted { revision: Revision(3) }`; `Update(PlaybackChanged {
   active: Some(film, playing(Millis(0), ServerInstant(50_000),
   Millis(5_400_000))), revision: Revision(3) })`; `Rejected(Rejection {
   reason: NotHost, message: "host only" })`; `Pong { sent:
   LocalInstant(1_000), server: ServerInstant(50_120) }`;
   `Update(MemberJoined { member: Cy 3, revision: Revision(4) })`; and
   `Update(MemberLeft { member: MemberId(1), host: MemberId(2),
   revision: Revision(5) })`. (The `Seek` gets no reply in this test.
   The gateway doesn't care.)
6. `server_close_is_disconnected`: after `connected()`, the server side
   drops its `Server`. The next event is `Disconnected`, then `None`.
   After that, `send_intent(Play)` is `Err(GatewayError::Disconnected)`.
7. `close_while_waiting_fails_the_call`: `join_room` while the server
   reads the `JoinRoom` and then drops its `Server` without replying ->
   `Err(GatewayError::Disconnected)`.
8. `violations_disconnect`: three cases, each on a fresh connection
   after a join (media [film]). (a) the server sends the text `"{nope"` ->
   next event `Disconnected`. (b) The server sends `PlaybackChanged {
   revision: 3, active: Some("other" paused at 0) }` -> `Disconnected`.
   (c) The server sends `Welcome { protocol_version: 1 }` ->
   `Disconnected`.
9. `leave_closes_quietly`: after a join, `leave().await` returns. The
   server side then reads `None`, `Err`, or a `Close` frame (accept any
   of the three) within 5 s. `next_event` returns `None` (the channel
   closed; no `Disconnected` event).
10. `wss_handshake_reaches_a_public_server`, marked `#[ignore =
    "needs network"]`: `WsGateway::connect("wss://echo.websocket.org")`
    returns `Err(ConnectError::Protocol(_))`. The echo server's first
    text isn't a `ServerMessage`. Getting that far shows that TLS, the
    root store, the crypto provider, and the WebSocket upgrade all
    worked. Any `WebSocket(_)` error (a TLS failure) or a panic is a
    failure.

### Step 6: `bin-e2e` (test-only composition crate)

`crates/bin-e2e/Cargo.toml`:

```toml
[package]
name = "bin-e2e"
description = "Whole-system tests: the real server with real client adapters"
version.workspace = true
edition.workspace = true
license.workspace = true
publish = false

[dev-dependencies]
adapter-ws-server.workspace = true
adapter-ws-client.workspace = true
app.workspace = true
domain.workspace = true
axum.workspace = true
tokio = { workspace = true, features = ["rt", "macros", "net", "time"] }

[lints]
workspace = true
```

`src/lib.rs`: only a `//!` doc saying the crate has no code, only the
`tests/` scenarios that wire the real server and client adapters
in-process.

`tests/two_clients.rs`. The server comes from `start_with_clock()` in
`adapter-ws-server/tests/rooms.rs`: copy it, returning `(SocketAddr,
Arc<InMemoryRooms>, Arc<ManualClock>)` with the clock starting at
`ServerInstant(50_000)`. Each client is

```rust
struct Client {
    session: ClientSession<WsGateway, Arc<FakePlayer>, Arc<ManualLocalClock>>,
    events: mpsc::Receiver<ServerEvent>,
    player: Arc<FakePlayer>,
    clock: Arc<ManualLocalClock>,
}
/// Handles the next `count` events (5 s timeout each); each `handle` must
/// return `Ok(None)`. Returns the events handled.
async fn pump(client: &mut Client, count: usize) -> Vec<ServerEvent>;
```

Both use `FakePlayer::new(Millis(5_400_000))`,
`FixedFingerprinter::new(film)`, and file `"film.mkv"`. Ana's clock
starts at `LocalInstant(1_000)`, Bo's at `LocalInstant(7_000)`.

`FakePlayer` doesn't advance its position over time and emits no
events. That is why step D sets positions by hand, and why echo
expectations only clear by expiring.

| Step | Action | Expected (every value) |
|---|---|---|
| A | `ClientSession::create` for Ana (name "Ana", title "Film"); `pump(ana, 7)` | events (order not fixed between the broadcast and the pongs): one `Accepted { revision: Revision(1) }`, one `Update(PlaybackChanged { revision: Revision(1), active: film paused at 0 })`, five `Pong { sent: LocalInstant(1_000), server: ServerInstant(50_000) }`. `ana.session.offset().map(\|o\| o.offset_ms()) == Some(49_000)`; `ana.player.take_commands()` empty; view revision 1 |
| B | `ClientSession::join` for Bo with `ana.session.view().code().clone()`; `pump(bo, 5)`; `pump(ana, 1)` | Bo: five `Pong { sent: LocalInstant(7_000), server: ServerInstant(50_000) }`, offset 43_000, view revision 2, `me` `MemberId(2)`, no commands. Ana: `[Update(MemberJoined { member: Bo (MemberId(2)), revision: Revision(2) })]` |
| C | `ana.session.handle(Request(Play))` -> `Ok(None)`; `pump(ana, 2)`; `pump(bo, 1)` | Ana: exactly `[Accepted { revision: Revision(3) }, Update(PlaybackChanged { revision: Revision(3), active: film playing from 0 since ServerInstant(50_000) })]`; `ana.player.take_commands() == [Resume]`. Bo: that same `Update`; `bo.player.take_commands() == [Resume]` |
| D | advance the server clock, Ana's clock, and Bo's clock by `Millis(10_000)` (to 60_000 / 11_000 / 17_000); `ana.player.set_status(position 9_000, playing)`; `bo.player.set_status(position 10_000, playing)` | — |
| E | `bo.session.handle(Request(Pause))` -> `Ok(None)`; `pump(bo, 2)`; `pump(ana, 1)` | Bo: exactly `[Accepted { revision: Revision(4) }, Update(PlaybackChanged { revision: Revision(4), active: film paused at Millis(10_000) })]`; `bo.player.take_commands() == [Pause]` (diff 0 ≤ 100: no seek). Ana: that same `Update`; `ana.player.take_commands() == [Seek(Millis(10_000)), Pause]` (diff 1_000 > 100). **Both** `player.status().await == PlayerStatus { position: Millis(10_000), paused: true, seeking: false }` |
| F | `ana.session.leave().await`; `pump(bo, 1)` | `next ana.events` (5 s timeout) is `None`. Bo: `[Update(MemberLeft { member: MemberId(1), host: MemberId(2), revision: Revision(5) })]`; `bo.session.view().is_host()`; one member |
| G | `bo.session.leave().await` | `rooms.is_empty()` within 5 s (poll every 10 ms with `tokio::time::sleep`) |

Arithmetic behind the table. The pongs have a zero round trip, because
the manual clocks don't move while pinging. So offset = server − sent:
50_000 − 1_000 = 49_000 for Ana, and 50_000 − 7_000 = 43_000 for Bo.
The uncertainty is 0, so the playing tolerance is 300 and the paused
tolerance 100. In C, both map local now to server 50_000 -> expected
position 0. In E, the server pauses at 60_000 − 50_000 = 10_000. The
step-C `Resume` expectations were stamped 1_000 and 7_000. At 11_000 and
17_000 they are older than `ECHO_WINDOW` (3_000), so `correct`'s
`expire` drops them and correction isn't blocked.

`ClientSession::leave` consumes the session. Move it out of the `Client`
(destructure the struct) for F and G. Keep the single `#[tokio::test]`
under clippy's 100-line limit by moving each step into an `async fn`
helper (`host_creates`, `guest_joins`, `ana_plays`, `bo_pauses`,
`both_leave`). Do not add `#[allow(clippy::too_many_lines)]`.

## Acceptance checks

1. `scripts/check.sh`: all pass. Clippy is clean with no new
   `#[allow]`/`#[expect]` except the copied test-file `allow` for
   `unwrap_used`/`expect_used`. `check-deps` lists 7 crates and passes.
2. `cargo test -p adapter-ws-client`: the 6 `mapping` unit tests and
   integration tests 1–9 pass, and test 10 is reported as ignored.
3. `cargo test -p adapter-ws-client --test gateway -- --ignored`:
   test 10 passes (needs network; if the machine is offline, say so in
   the report rather than changing the test).
4. `for i in 1 2 3 4 5; do cargo test -q -p bin-e2e || break; done`: 5
   passes, no flakes.
5. `cargo tree -p adapter-ws-client -e normal --depth 1`: exactly `app`,
   `domain`, `protocol`, `futures-util`, `rustls`, `serde_json`,
   `thiserror`, `tokio`, `tokio-tungstenite`, `tracing`.
6. `cargo tree -i ring`: no match (`did not match any packages` is the
   expected output). `cargo tree -i aws-lc-rs` shows it under `rustls`.
7. `git status --short`: only `Cargo.toml`, `Cargo.lock`,
   `crates/adapter-ws-client/`, and `crates/bin-e2e/` (the new crates
   hold exactly the 8 new files in the table).

## Out of scope

- `bin-client`, a production `LocalClock`, the mpv and fingerprint
  adapters (roadmap 3–5).
- Reconnecting, a dead-link timeout, keepalive Ping frames (open question 6).
- Chat, `add_media`, a server passphrase in `hello` (roadmap 5).
- Any change to `protocol` (including a `duration_ms` on `ActiveMediaDto`:
  rejected, see decision 3), `app`'s ports or fakes, or `adapter-ws-server`.
- Windows builds or verifying the aws-lc-sys cross-compile (roadmap 6).
- Updating `docs/architecture.md`: the verifier does that.

## Risks / notes for the implementer

- **Already handled, do not "fix":** no request ids cross the port (the
  adapter keeps them internally). An `error` whose id matches no waiter
  is a normal `Rejected` event. The snapshot's chat is dropped. `leave`
  sends no `Disconnected`. `Ping`/`Pong` frames are ignored on purpose.
  No `split()`.
- **A `wss://` panic about `CryptoProvider`** means the explicit
  `install_default` call is missing or runs after the connect. Don't
  switch to `ring` (deprecated, fails `-D warnings`) or to native-tls.
- **The tests hang in `connect`:** the scripted server side must run
  concurrently (`tokio::join!`). Awaiting `connect` before `accept`
  deadlocks until `CONNECT_TIMEOUT`.
- **`bin-e2e` events in step A arrive in a nondeterministic order.** The
  server may send a pong before the `playback_changed` broadcast. Assert
  by count, not order. In C and E, `accepted` always precedes its
  broadcast, and no pongs are outstanding, so the order there is exact.
- **If step C shows no `Resume`:** correction is held until the session
  has an offset (all pongs of A/B handled) and pending requests have
  settled (`accepted` *and* the broadcast handled). Check that `pump`
  handled every event before asserting. Don't add ticks.
- **If step E shows extra commands:** check the clocks were advanced
  before the pause. Without the advance, the `Resume` echo expectations
  from C are still live and block or alter correction.
- **Drop the `Wire` and `commands` before sending `Disconnected`** in
  `run`. Otherwise a `create_room` caller can wait on a full event
  channel that nobody reads, and test 6's `send_intent` after
  `Disconnected` could still be queued and return `Ok`.
- `#[tokio::test]` defaults to the current-thread runtime, so the
  spawned server and connection tasks run only while the test awaits.
  Every wait in the tests goes through a 5 s `timeout`, never a bare
  `recv().await`.
- Commit (or snapshot) before starting, so the verifier can diff.

## Routing log

- **Implementer:** `plan-implementer` agent (Sonnet), 1 run, 0 follow-up
  round-trips. About 110k tokens, 16 tool calls, about 3.7 min.
- **Deviations found in verification:** none that needed a fix. The
  implementer reported these, and all of them are acceptable:
  - Two clippy-forced edits: `clone_from` instead of
    `= parts.media.clone()` (`assigning_clones`), and backticks around a
    doc identifier.
  - Gateway test 5 was over 100 lines. Its server script and expected
    events moved into `server_script()`/`expected_events()` helpers, with
    the values unchanged.
  - `assert_eq!(.., Vec::<PlayerCommand>::new())` instead of
    `is_empty()` (`assert_is_empty`).
  - Small test helpers the plan left open (`bind`, `send_text`, `joined`,
    `parts`, `playing_at`) and a private `media_item` in `mapping.rs`.
  - No scope creep. Nothing changed outside "Files to touch". The only
    `#[allow]` is the copied test-file `unwrap_used`/`expect_used` one.
- **Checks (re-run by the verifier):** `scripts/check.sh` passed (fmt,
  clippy, 245 tests passed with 1 ignored, deps with 7 crates). The
  `--ignored` wss test passed against `echo.websocket.org`. `bin-e2e`
  passed 3 of 3 re-runs (the implementer ran 5 of 5). `cargo tree` depth 1
  is exactly as listed. `ring` is absent.
- **Plan inaccuracies:**
  - `cargo tree -i ring` prints `warning: nothing to print.` on this cargo,
    not `did not match any packages`.
  - `leave_closes_quietly` takes about 2 s (`CLOSE_TIMEOUT`), because the
    scripted server doesn't read until `leave` returns. This is expected.
  - tokio-tungstenite 0.29 is also in the lockfile, through axum, and only
    on the server side. The client builds only 0.30.
- **Verdict:** routing paid off. A long, fully specified adapter plan
  (about 1,600 lines) landed in one cheap run with no corrections.
