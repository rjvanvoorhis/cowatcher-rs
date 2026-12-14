# Architecture

Status key: **[done]** implemented, **[next]** planned for the first pass,
**[later]** planned after that. The server can host a room (plan 001) that others join (plan 002) and watch with shared play, pause, and seek (plan 003), and answers time-sync pings (plan 004). The client's sync logic
(plan 005), its `app` layer (plan 006: ports, `ClientSession`, fakes), and
its WebSocket adapter (plan 007, with a two-clients end-to-end test), and
its mpv player adapter on Linux and Windows (plan 008, plan 013), a command-line client (plan 009),
and its media fingerprint adapter (plan 010) exist, the server can
require a passphrase (plan 011), members can chat (plan 012), the client
reconnects on its own (plans 015-017: seats held through a drop, the client
rejoins by itself), and there is a first window (plan 020) that asks for the server
and passphrase and remembers them (plan 021); the
rest below is still the planned model. Revise it as behaviors get built: the
code wins when the two disagree, and the disagreement is recorded here.

## Users and deployment

User-stated context that drives the client and hosting decisions:
- **Two users:** the owner (host, on Linux) and their partner in New
  Zealand (on Windows). Scale features (member and room limits, accounts)
  never matter; reliability over a long-distance link does.
- **Server:** the owner's Proxmox machine, inside an LXC container, as a
  systemd service. It is exposed through **Tailscale Funnel**, which ends TLS
  at `https://<machine>.<tailnet>.ts.net` and forwards to the server's plain
  `ws://127.0.0.1:7878`. Clients connect to `wss://<machine>.<tailnet>.ts.net/ws`.
  Funnel only serves ports 443, 8443, and 10000.
- **Round trips of about 150–300 ms** between the two. Clock-offset
  uncertainty is about half that, which drift thresholds must tolerate.
- **The partner's setup must be minimal:** a zip with the client and
  `mpv.exe`; unzip, double-click, and enter a name and room code. The server
  URL and the passphrase are typed once in the window and remembered (they
  may also be baked in at build time as the first defaults). An unsigned
  executable's one-time SmartScreen prompt is accepted. The partner
  double-clicks `cowatcher.exe` (the window; `cowatcher-client.exe` is the
  terminal mode).
- **Media:** one user shares the exact file with the other, so copies are
  byte-identical.

## Roadmap

Plans 001–025 are done: the full server side, the client's pure sync
logic, the client `app` layer, the client WebSocket, mpv, and fingerprint
adapters, a command-line client, a server passphrase, chat, reconnecting,
a first window, the window's server settings
(plan 021), its restyle per `docs/ui-styleguide.md` (plans 022–024:
theme and widgets, the setup screen, and the room screen with emoji
and markdown in chat), and rooms that start without media on the wire
and server (plan 025). Next, in order (each a `/write-plan` ->
`/implement-plan` round):

1. **Client `app` layer** [done] (plan 006): ports `SessionGateway`, `MediaPlayer`,
   `MediaFingerprinter`, and a local clock; client use cases (clock-offset
   estimation, applying room updates to a `RoomView`, handling player
   events through the `EchoFilter`, periodic drift correction, playback
   requests); in-memory fakes. Settles the client event-loop shape.
2. **`adapter-ws-client`** [done] (plan 007): implements `SessionGateway`; a
   two-clients-one-server test against the real server (`bin-e2e`).
3. **`adapter-player-mpv`** [done] (plan 008): a Unix socket,
   tested against a live mpv. The Windows named pipe and the bundled
   `mpv.exe` lookup came in plan 013 (compile-checked; first run on Windows
   at packaging).
4. **A minimal command-line `bin-client` on Linux** [done] (plan 009):
   `cowatcher-client --name NAME --file PATH [--join CODE]`, to test real
   sync over the NZ link before any GUI. Playback is controlled in the mpv
   window. Two-window sync with a display is still to be checked by hand.
5. **`adapter-fingerprint`** [done] (plan 010), **a server passphrase**
   [done] (plan 011), **and chat** [done] (plan 012; in the terminal for
   now). Chat is also drawn over the video with mpv's `show-text` (plan
   018, a `MediaPlayer` port method).
6. **`adapter-ui-egui`, Windows packaging (zip with `mpv.exe`), and
   deployment** to the Proxmox LXC behind Tailscale Funnel.
   The Windows build itself is done (plans 013, 014):
   `scripts/check-windows.sh` builds the client on Linux or Windows. The
   window is done (first version, plan 020; checked by hand on Linux
   with two windows and a local server on 2026-12-13). The zip is still
   to do, after item 8. Deployment comes first (user decision,
   2026-12-13; see Decisions, "Server deployment"): this repo's side is
   [done] (`scripts/build-server.sh`, `deploy/cowatcher-server.service`);
   the container, Funnel, and reverse proxy are planned in the infra
   repo and wait for host access.
7. **Reconnecting** [done] (open question 6, answered; see Decisions). Plan 015
   [done]: domain (seats with a reconnect token and connected/disconnected
   presence, auto-pause, grace expiry) and the server use cases. Plan 016
   [done]: the protocol on both sides (rejoin, leave, presence broadcasts;
   no version bump) and the server adapter's wiring (disconnect on drop,
   the expiry timer, an idle timeout). Plan 017
   [done]: the client rejoins automatically (the adapter redials with
   backoff and `rejoin_room`; the session pauses and holds while offline).
   Item 7 is [done].
8. **Chat-first rooms and sharing** [next] (user decisions, 2026-12-13;
   see Decisions). In order:
   - The window asks for the server URL and passphrase and remembers them
     **[done] (plan 021)**: `settings.json` in `dirs::config_dir()/cowatcher`.
   - The wire and server **[done] (plan 025)**: `create_room` carries only
     a name; `add_media` (host only) is answered with `accepted` and
     broadcast as `media_added`; the server's `AddMedia` use case. No
     version bump, since the server is not deployed yet. Until the next
     bullet, `ClientSession::create` opens the host's file first, then
     sends `create_room`, `add_media`, and `select_media`.
   - The client **[next]**: a session without a player. The host shares a file, each
     member picks their own copy, mpv opens for the shared item and can be
     closed (which pauses the room) and reopened, and "Stop sharing"
     clears the active item.

## Behaviors

| Side | Area | Use cases |
|---|---|---|
| Server | Rooms | `CreateRoom` [done], `LeaveRoom` [done] (called by `leave_room`), `JoinRoom` [done], `DisconnectMember` [done], `RejoinRoom` [done], `ExpireMember` [done] |
| Server | Media | `SelectMedia` [done], `AddMedia` [done] (host only; plan 025) |
| Server | Playback | `SubmitIntent` [done] (play / pause / seek from a member, ordered into the room's state and broadcast) |
| Server | Chat | `SendChat` [done] (any member; broadcast to every member, the sender included) |
| Server | Timing | `ServerTime` [done] (answer a time-sync ping with the server clock) |
| Client | Session | `CreateRoom` [done], `JoinRoom` [done], `LeaveRoom` [done] (`ClientSession::create`/`join`/`leave`, through the `SessionGateway` port) |
| Client | Media | `VerifyMedia` [done] (the loaded file's fingerprint must be the active item's, or the player is held paused) |
| Client | Playback | `RequestPlay`/`RequestPause`/`RequestSeek` [done] (user intent -> server), `ApplyRoomState` [done] (server state -> local player), `HandlePlayerEvent` [done] (local player event -> intent, unless it is an echo), `CorrectDrift` [done] (after every input but player events) |
| Client | Timing | `EstimateClockOffset` [done] |
| Client | Chat | `ClientInput::Chat` [done] (sent like any request); incoming chat goes into the `RoomView` and comes back as `Notice::Chat` |

Use cases don't know who invoked them. The server's WebSocket adapter drives
server use cases. On the client, the client use cases are methods of one
`app::client::session::ClientSession`, driven by `ClientInput`s (server
events, player events, UI requests, a timer tick) that `bin-client` picks
one at a time with `tokio::select!` (see Decisions).

## Domain model

Shared by server and client (`domain` has no notion of which side it runs on).

**Ids** [done]: `domain::ids`. `RoomCode`: 6 characters from
`ABCDEFGHJKLMNPQRSTUVWXYZ23456789` (no `I`, `O`, `0`, `1`); `parse` drops dashes
and whitespace and uppercases; `from_alphabet_indices` builds one infallibly
from positions (what id generators use). `MemberId(u64)`. Both minted outside
`domain` by the `IdGenerator` port. `LinkId(u64)`: one connection's hold on a
seat; the adapter mints one per connection. `ReconnectToken`: opaque, trimmed
visible ASCII, at most 64 characters, `Debug` redacted (prints
`ReconnectToken(..)`), minted by `IdGenerator`.

**Member** [done]: `domain::member`. `DisplayName` (trimmed, non-empty, no
control characters, at most 32 chars); `Member { id, name }` is plain data.

**Millis / time** [done]:
`domain::time`. Media positions and lengths are `Millis(u64)` from the start of
the media. Clock readings are separate types per clock, so they can't be mixed
by accident: `ServerInstant(u64)` (server clock, ms) and
`LocalInstant(u64)` (a client's monotonic clock, ms). Converting one to the
other requires a `ClockOffset`. `ServerInstant::saturating_since` gives elapsed
`Millis`, zero when the "earlier" instant is actually later.

**Media** [done]: `domain::media`. `MediaFingerprint`: opaque, computed at the
edge by a `MediaFingerprinter` port (the same arm's-length treatment as a
content hash: `domain` stores and compares, never hashes); visible ASCII, at
most 128 chars. `MediaTitle`: at most 200 chars. `MediaItem { fingerprint,
title, duration }` with a non-zero duration. Within a room an item is
identified by its fingerprint.

**PlaybackState** [done]: `domain::playback`. The room's authoritative state:
private `{ duration: Millis, phase: Phase }`, where `Phase` is
`Paused { at: Millis } | Playing { from: Millis, since: ServerInstant }` (plain
data, read through `phase()`). Invariants: the duration is non-zero and no
stored position is past it (`ZeroDuration`, `PastEnd`). `position_at(now)` is
pure, clamped to the duration, and is `from` when `now` is before `since`.
Transitions, each taking the server's `now`: `play` (`AtEnd` if the position is
the end; already playing keeps its anchor), `pause` (stops at the position
reached; already paused is a no-op), `seek(to)` (`PastEnd` past the duration;
keeps paused/playing). A failed transition leaves the state unchanged.
Playback rate is fixed at 1.0 for now (see Open questions).

**Room** [done]: `domain::room`. Code, `host: MemberId`, seats in join
order (a seat is member, reconnect token, and link; presence is `Connected |
Disconnected { since }`; never empty, at most `MAX_MEMBERS` = 16), available media in the order
added (unique fingerprints, at most `MAX_MEDIA_ITEMS` = 100), `active:
Option<ActiveMedia>` (`{ fingerprint, playback: PlaybackState }`, always one of
the room's items), a `ChatHistory`, and a `Revision`.
- `create(code, host, token, link)`: the host is the only member,
  with no media and nothing active.
- `admit(member, token, link)`, `remove_member` (returns `Departure::Left | HostPassed { to } |
  LastMember`; host passes to the longest-present member; for the last member
  the room is left unchanged and the caller closes it).
- `disconnect(id, link, now)`: only acts if `link` still holds the seat
  (`Disconnect::Stale` otherwise). Marks the member disconnected (one
  revision bump); if the room was playing it also pauses at `now` (a second
  bump), reported as `Disconnected { revision, paused }`.
  `rejoin(id, &token, link)`: `WrongToken` on mismatch; a disconnected
  member reconnects (one bump, `Reconnected`), a still-connected seat moves to
  `link` (`TookOver`, no bump). `expire(id, now)`: due when `now` is at least
  `RECONNECT_GRACE` (120 000 ms) after the drop (`Expiry::NotDue |
  Removed(Departure)`); a due expiry is exactly `remove_member`. A
  disconnected member counts toward `MAX_MEMBERS` and can be host.
- `add_media` and `select_media` are host only. Selecting an item starts it
  paused at 0; selecting the already-active item changes nothing; `None`
  clears it.
- `post_chat` by any member.
- `Revision` goes up by one on every accepted change to members, media, or the
  active item, and not for no-ops, errors, or chat. Every mutator leaves the
  room unchanged on error.
- `apply(by, intent, now)`: any member; `NoActiveMedia` if nothing is
  selected; bumps the revision only if the playback state changed.

**PlaybackIntent** [done]: `domain::playback`. What a member asks for:
`Play | Pause | Seek(Millis)`. A `based_on: Revision` (the state the member
saw when it acted) is deferred until open question 4 is decided.

**Chat** [done]: `domain::chat`. `ChatText` (trimmed, non-empty, at most 2,000
chars; newlines allowed). `ChatMessage { seq, author, author_name, text,
sent_at: ServerInstant }` copies the author's name so history survives the
author leaving. `ChatHistory` keeps the last `CHAT_HISTORY_CAPACITY` (500)
messages; `ChatSeq` starts at 1 and never resets or repeats.

**PendingRequests** [done]: `domain::pending`. The client's unanswered
requests: a count, plus the highest revision an `accepted` reported.
`is_settled(view_revision)` is true when nothing is outstanding and the
view has reached that revision. Stray replies saturate at zero.

**ClockOffset** [done]: `domain::clock`. A `TimeSample { sent: LocalInstant,
server: ServerInstant, received: LocalInstant }` (`ReceivedBeforeSent` if
received < sent) gives a `ClockOffset { offset_ms: i64, uncertainty }`:
server stamp minus the send/receive midpoint, uncertainty half the round
trip rounded up. `ClockOffset::estimate(samples)` is pure: the
lowest-round-trip sample, the later one on a tie. `to_server`/`to_local`
convert, saturating at 0 and `u64::MAX`.

**Correction** [done]: `domain::drift`. `correction(target, offset, now,
player)` is the client's pure decision of what to tell the local player:
`Correction { seek: Option<Millis>, pause: Option<bool> }`, sent as seek then
pause/resume (`commands()`). It seeks when the player is more than
`PLAYING_TOLERANCE` (300 ms) plus the offset's uncertainty away while
playing, or more than `PAUSED_TOLERANCE` (100 ms) away while paused. At the
tolerance is not a drift. Nothing is done while the player is seeking. Rate
nudging may come later.

**Echo filter** [done]: `domain::echo`. `EchoFilter` records `PlayerCommand`s
(`Seek | Pause | Resume`) and classifies each `PlayerEvent` (`Paused |
Resumed | Seeked { to }`) as `Echo` or `User`. A matching expectation within
`ECHO_WINDOW` (3,000 ms local) is used up; seek echoes match within
`SEEK_ECHO_TOLERANCE` (250 ms). `PlayerEvent::intent()` turns a user action
into a `PlaybackIntent`. `expire(now)` drops stale expectations without
classifying anything.

**RoomView** [done]: `domain::view`. The client's copy of a room, built from
`RoomViewParts` (`me` and `host` must be members, and the active item must
be listed) and advanced by `RoomUpdate`s. The next revision applies; an
older or equal one is `Stale`; a skipped one is `Gap`, and the caller must
resync. It validates before changing anything. `ActiveMedia::new` exists so
clients can build one. It also keeps the chat (`RoomViewParts.chat`,
`receive_chat`, `chat()`): chat has no revision, so it is ordered by
`ChatSeq` (one not after the last kept is `Stale`, gaps are tolerated) and
capped at `CHAT_HISTORY_CAPACITY`. It also keeps presence:
`RoomViewParts.disconnected` (members whose connection is down, in join
order; each must be a member), `disconnected()` and `is_connected(id)`.
`RoomUpdate::MemberDisconnected` and `MemberReconnected` change it (each
needs a member and bumps the revision), and `MemberLeft` clears the
leaver. `MediaAdded` appends an item; one already listed is
`DuplicateMedia`.

## Sync semantics

- **The server is the single authority** for each room's `PlaybackState`.
  Clients send *intents*, never states. The server applies each intent to the
  room with its own clock reading, bumps `Revision`, and broadcasts the
  resulting state to every member, including the one who asked.
- **Clients render state, they don't predict it.** A client's player follows
  the last state it received. A client may apply its own intent optimistically
  for responsiveness, but the server's broadcast always wins.
- **Ordering:** intents are applied in the order the server receives them.
  `based_on` lets the server notice a member acting on stale state; what it does
  with that is an open question (start: apply anyway, last writer wins).
- **Positions are computed, not streamed.** A `Playing` state carries its
  anchor (`from`, `since`); every participant computes the current position from
  its own clock plus the offset estimate. Nobody broadcasts "I'm at 12:03" on a
  timer.
- **Clock offset:** each client estimates `server - local` by pinging
  `ServerTime` and keeping the best (lowest round trip) samples. Re-estimated
  periodically, since clocks drift.
- **Drift correction:** on a timer, the client compares the player's actual
  position with the expected one. Beyond a threshold it seeks; below it, it
  leaves the player alone. Thresholds live in `domain` as named constants, with
  tests.
- **Echo suppression:** applying a remote state to the player makes the player
  emit play/pause/seek events of its own. Those must not be sent back as new
  intents, or two clients will ping-pong forever. The client records what it
  just asked the player to do and classifies each player event as an expected
  echo or a genuine user action. This classification is pure logic in `domain`.
- **Same media check:** a room offers a list of media items, each identified
  by fingerprint, and the host picks the active one. A member checks its local
  file against the active item's fingerprint: at session start and whenever
  the active item changes. A mismatch holds the player paused (see Decisions).

## Ports (traits in `app`)

Server (`app::server::ports`):
- `IdGenerator` [done]: sync; `room_code()` (may collide; `CreateRoom`
  retries up to 8 times), `member_id()`, and `reconnect_token()` (random and
  unguessable in production).
- `RoomRepository` [done]: `insert(room)` (`CodeTaken`) and `update(code, f)`,
  where `f: FnOnce(&mut Room) -> (T, AfterUpdate)` runs atomically and
  `AfterUpdate::Delete` removes the room in the same step. There is no
  get-then-save.
- `RoomEvents` [done]: sync `subscribe(code, member, subscriber)`,
  `unsubscribe`, and `publish(code, &RoomEvent)`, called inside `update`'s
  closure (see Decisions). `Subscriber` is an associated type opaque to
  `app`; the WebSocket adapter's `Broadcaster` uses a bounded
  `mpsc::Sender<ServerMessage>`. `RoomEvent` is `MemberJoined { member,
  revision } | MemberLeft { member, host, revision } | MemberDisconnected { member,
  revision } | MemberReconnected { member, revision } | MediaAdded { item,
  revision } | PlaybackChanged {
  active, revision } | ChatPosted { message }` (chat carries no revision).
- `ServerClock` [done]: sync `now() -> ServerInstant`, read inside `update`
  closures. Fake: `app::testing::ManualClock`; production: `MonotonicClock`
  in `bin-server` (ms since process start).

Each port has forwarding impls for `&T` and `Arc<T>`. Fakes and the production
in-memory store live in `app::testing` (`InMemoryRooms`, `SequentialIds`).

Client (`app::client::ports`) [done], with the same async/forwarding style:
- `LocalClock`: sync `now() -> LocalInstant`, monotonic. Fake:
  `app::testing::ManualLocalClock`.
- `SessionGateway`: `create_room(name)`/`join_room` await the reply and return
  `RoomViewParts`. `send_intent`, `add_media(item)`, `select_media`, `send_chat(text)`, and
  `ping(sent)` return once queued; their replies arrive later as
  `ServerEvent`s (`Update`, `Accepted { revision }`, `Rejected(Rejection)`,
  `Pong { sent, server }`, `Chat(ChatMessage)`, `ConnectionLost`,
  `Rejoined(RoomViewParts)`, `Disconnected`), all
  through one channel in wire order. `ConnectionLost` means the transport
  dropped while in a room and the gateway is reconnecting; it is followed by
  exactly one `Rejoined` (a fresh snapshot) or `Disconnected`, with nothing
  in between. `Disconnected` is final: outside a room, after a protocol
  violation, or when the gateway gave up reconnecting. `leave` closes
  the connection. `GatewayError` is `Rejected | Disconnected`, and
  `RejectReason` maps protocol codes: `room_not_found`, `room_full`,
  `not_host`, `no_active_media`, and `invalid_request` to their own
  variants; anything else to `Internal`. Fake: `FakeGateway`.
- `MediaPlayer`: `load(path)` opens the file paused at the start and
  returns its duration; `status() -> PlayerStatus`; `command(PlayerCommand)`;
  `show_text(text, duration)` (cosmetic; mpv's OSD, sent with the `raw`
  prefix so no property expansion). Its `PlayerEvent`s reach the session as inputs, never through a
  callback. Fake: `FakePlayer` (applies commands to its status).
- `MediaFingerprinter`: `fingerprint(path)`. Fake: `FixedFingerprinter`.
The UI reads the session's accessors (`view`, `offset`, `active_is_local`)
and the `Notice`s `handle` returns; a richer snapshot or sink waits for the
UI.

## Crate layout

See `CLAUDE.md` for the dependency rules. Planned crates:

| Crate | Side | Status |
|---|---|---|
| `domain` | both | [done] (rooms, members, media, chat, playback, clock offset, client drift, echo, and room view) |
| `app` (`server`, `client` modules) | both | [done] server: `CreateRoom`, `JoinRoom`, `LeaveRoom`, `DisconnectMember`, `RejoinRoom`, `ExpireMember`, `AddMedia`, `SelectMedia`, `SubmitIntent`, `SendChat`, `ServerTime`; client: ports and `ClientSession` |
| `protocol` | both | [done] v1: hello, create and join room, membership events, media (add and select), playback intents, and chat |
| `adapter-ws-server` (axum WebSocket at `GET /ws`; drives server use cases, implements `RoomEvents` as `Broadcaster`) | server | [done] for rooms, membership, and playback; reconnecting (`leave_room`, rejoin, presence, the expiry timer, an idle timeout) is wired, with `Timing` for tests |
| `adapter-ws-client` (WebSocket client; implements `SessionGateway`; `WsGateway::connect` does the handshake and `hello`) | client | [done] (`ws://` and `wss://` via rustls); `leave` sends `leave_room`; reconnects and rejoins on transport loss (`Timing`, `connect_with`) |
| `adapter-player-mpv` (drives mpv over its JSON IPC: a Unix socket on Linux, a named pipe on Windows; implements `MediaPlayer`) | client | [done] (Unix socket; Windows named pipe, compile-checked) |
| `adapter-fingerprint` (`SampledFingerprinter` implements `MediaFingerprinter`; `cw1` format, `sha2`) | client | [done] |
| `adapter-ui-egui` (the window: setup, room, members, chat, playback; a driving adapter; `UiHandle` + `UiAction` + `Screen`) | client | [done] first version (plan 020); theme, glyphs, and widgets per `docs/ui-styleguide.md` (plan 022); the setup screen (plan 023) and the room screen, emoji and markdown (plan 024) use them |
| `bin-server` (binary `cowatcher-server`, `--bind` / `COWATCHER_BIND`, default `127.0.0.1:7878`) | server | [done] |
| `bin-client` (a library, `bin_client`: start-up, event loop, clock, build-time defaults, the window's settings file, shared by its binaries; `cowatcher-client` (terminal) [done], `cowatcher` (window) [done]; the terminal binary: `--server` / `COWATCHER_SERVER`, default `ws://127.0.0.1:7878/ws`; `--name` / `COWATCHER_NAME`; `--file`; `--join CODE`; repeatable `--mpv-arg`; mpv: the one next to the executable if present, else `PATH`) | client | [done] (command line; Linux and Windows); rides out drops |
| `bin-e2e` (test-only: no code, only `tests/` that wire the real server and client adapters in-process) | both | [done] two clients, one server |

The in-memory `RoomRepository` (`app::testing::InMemoryRooms`) is wired in
production directly, as long as rooms stay ephemeral (same reasoning as an
in-process cache). A persistent store would be its own adapter.

## Wire protocol (v1)

`protocol::PROTOCOL_VERSION` is 1. Messages are JSON text frames tagged by
`"type"`.
- **Client to server:** `hello { protocol_version, passphrase | null }`
  (`passphrase` may also be absent), `create_room {
  request_id, display_name }`,
  `join_room { request_id, code, display_name }`, and, once in a room,
  `add_media { request_id, item: { fingerprint, title, duration_ms } }`
  (host only),
  `select_media { request_id, fingerprint | null }` (host only),
  `time_ping { request_id, client_sent_ms }` (any time after `hello`),
  `play { request_id }`, `pause { request_id }`, `seek { request_id,
  position_ms }`, `send_chat { request_id, text }`, `leave_room { request_id
  }`. A ready connection (not in a room) may instead send `rejoin_room {
  request_id, code, member_id, token }`.
- **Server to client:** `welcome { protocol_version }`, `room_created {
  request_id, member_id, room, reconnect_token }` (a full `RoomSnapshot`:
  code, host, revision, members, `disconnected` (member ids, in join order),
  media, active with playback, chat), `room_joined { request_id,
  member_id, room, reconnect_token }` (it also answers a successful
  `rejoin_room`, with the same member id and token), `left { request_id }`
  (the reply to `leave_room`), `time_pong { request_id, client_sent_ms, server_ms }`,
  `accepted { request_id, revision }` (for adding and
  selecting media, intents including no-ops, and chat, whose revision is the
  room's unchanged current one), and `error { request_id, code,
  message }`.
- **Broadcasts** (no `request_id`): `member_joined { revision, member }` and
  `member_left { revision, member_id, host }`, sent to every other member.
  A member receives exactly the events after the snapshot it was sent, never
  its own join or leave. `media_added { revision, item }` likewise
  goes to every member, the requester included, after its `accepted`.
  `playback_changed { revision, active }` goes to
  every member, including the requester, after its `accepted`; a no-op
  sends none. `chat_posted { message: { seq, author, author_name, text,
  sent_at_server_ms } }` likewise goes to every member, the sender
  included, after its `accepted`; it has no revision.
  `member_disconnected { revision, member_id }` and `member_reconnected {
  revision, member_id }` go to every other member when a seat's connection
  drops or comes back.
- **Error codes:** `unsupported_version`, `wrong_passphrase`, `hello_required`,
  `malformed_message`, `invalid_request`, `already_in_room`,
  `room_not_found`, `room_full`, `not_in_room`, `not_host`,
  `no_active_media`, `cannot_rejoin` (the seat is gone or the token is
  wrong), `internal`. A join code that doesn't parse, an unknown
  fingerprint, a seek past the end, play at the end, and blank or too-long
  chat text are `invalid_request`, and so are an item that doesn't parse
  (zero duration included), a fingerprint already in the room, and more
  than 100 items.

Per connection, the server waits for `hello`, then is ready, then in a room.
- The wrong version gets `unsupported_version` and the connection is closed.
  The version is checked first. Then, if the server has a passphrase, a
  missing or wrong one gets `wrong_passphrase` and the connection is closed.
- Anything else before `hello` gets `hello_required`.
- Bad JSON or a binary frame gets `malformed_message`, and the connection
  stays open.
- A request that fails a domain rule gets `invalid_request`, with the domain
  error's message.
- Every inbound message gets exactly one reply; broadcasts are extra.
- `leave_room` leaves the room, and the connection goes back to ready.
- A close, an error, the idle timeout, or the event channel ending
  (falling behind, or a rejoin took over) disconnects the member, who
  keeps their seat for the grace period.
- The idle timeout is 30 s without an inbound frame.
- Incompatible changes are made in place until the server is first deployed
  (plan 016 added reconnecting without a version bump).

## Decisions

- Port behavior and dependency direction from `book-converter-rs`'s setup:
  hexagonal workspace, inward-only crate edges, pure `domain`, ports in `app`,
  wiring by hand in the composition roots, doctests first, fakes over mocks.
- **Two composition roots, one `app` crate.** Server and client share `domain`
  (the playback model and sync math must agree on both sides) and are wired by
  `bin-server`/`bin-client`. Use cases sit in `app::server` and `app::client`
  rather than two `app` crates: neither side's use cases pull in infrastructure,
  so splitting would add crates without separating any dependencies. Split if
  that stops being true.
- **`protocol` is a leaf crate of wire DTOs**, the one shared edge between the
  server and client WebSocket adapters. It depends on no workspace crate, so it
  can't leak domain types onto the wire, and `domain` stays serde-free.
- **The protocol stays at v1 until the server is first deployed** (user
  decision). There are no users yet, so incompatible changes are made in
  place without bumping `PROTOCOL_VERSION`; the `wire-protocol` skill's
  compatibility rules apply from the first deployment on.
- **WebSocket with JSON messages** as the transport, tagged enums
  (`{"type": "...", ...}`), and a protocol version exchanged on connect. JSON
  because the messages are tiny and readable in logs; revisit only with a
  measured reason.
- **The server is authoritative and stores no media.** Clients send intents;
  the server orders them and broadcasts state. Media stays on each participant's
  disk; only a fingerprint is compared.
- **App-layer ports are async, generics-first, and `Send`** (as in
  `book-converter-rs`): port methods are declared
  `fn name(&self, ...) -> impl Future<Output = Result<...>> + Send`, use
  `#[async_trait]` only for a port that must be `dyn`, and each port gets a
  forwarding `impl Port for &T`. `app` takes `tokio` as a dev-dependency only.

- **`PlaybackState` carries the media's duration.** Every position it
  computes is clamped to the end, so no caller (the server's `Room`, the
  client's drift correction) has to remember to clamp, and seeks past the end
  are rejected where the state lives. Since fields of a public enum's variants
  are always public, the invariant needs a struct around the `Phase` enum
  rather than a bare enum.
- **Playing at the end is an error, not a restart.** `play` when the position
  is the end of the media returns `AtEnd`; a member seeks first. A state that
  plays to the end stays `Playing` with its position clamped there until
  someone pauses or seeks; nothing needs a timer to flip it to paused.
- **Repeated intents are no-ops, not errors.** `play` while playing keeps the
  original anchor (re-anchoring would add rounding jitter for nothing), and
  `pause` while paused changes nothing. Whether a no-op bumps the room's
  revision is `Room`'s decision; it can compare states (`PlaybackState: Eq`).

- **A room offers a list of media and has an optional active item** (plan
  001), replacing the first sketch of one fingerprint per room. Each item is
  identified by its fingerprint. The `PlaybackState` belongs to the active item
  and takes its duration, so switching items never carries a position over.
- **The creator is the host; the host manages media; everyone controls
  playback and chats** (user decision). Only the host adds media or picks the
  active item. When the host leaves, the member who has been present longest
  becomes host (members are kept in join order), so handover never depends on
  id values.
- **A room closes when its last member leaves**, with no grace period. The
  domain reports `Departure::LastMember` without emptying the room (a room is
  never memberless), and `LeaveRoom` deletes it through
  `AfterUpdate::Delete` in the same atomic update. A *dropped* connection is
  not a leave (next decision).
- **Reconnecting: a dropped member keeps their seat** (user decisions,
  answering open question 6; built in plans 015-017).
  - **Identity by reconnect token.** The server gives each member a random
    token when they create or join. A rejoin sends code, member id, and
    token. A name alone never reclaims a seat.
  - **Grace period: 2 minutes.** A dropped member stays in the room as
    disconnected. If they haven't rejoined after 2 minutes, it counts as a
    normal leave (host handover; a room whose last member expires closes).
    The host stays host while disconnected.
  - **The room auto-pauses** when a member drops while it is playing.
    Nothing resumes it automatically; anyone presses play once everyone is
    back. A deliberate leave does not pause.
  - **Others see who is disconnected** (a per-member connected flag in the
    room, broadcast when it changes).
  - **A deliberate exit is an explicit `leave_room`**, so quitting leaves
    at once rather than holding the seat and pausing the room.
- **Seats are held by links** (plan 015).
  - A member's seat is held by one link (`LinkId`, one connection). A client
    can notice a dead link and rejoin before the server notices; the rejoin
    moves the seat to the new link (took over). When the old connection
    finally closes, its `disconnect` is stale and a no-op.
  - Link ids come from the caller (the adapter, from a counter), like `now`.
  - The reconnect token is fixed for the whole membership (a rejoin does not
    rotate it) and compared with plain `==`: it is a per-member random value
    behind the server passphrase.
  - A took-over rejoin publishes nothing and bumps nothing; only the
    subscription moves.
- **The server holds a dropped seat with a timer** (plan 016).
  - What ends a connection: `leave_room` runs `LeaveRoom`. A close, a
    socket error, the idle timeout, or the event channel ending (falling
    behind, or replaced by a rejoin that took over) runs `DisconnectMember`
    with the connection's link.
  - On `Disconnected`, a task sleeps `Timing::expiry_delay` and calls
    `ExpireMember`. The delay is `RECONNECT_GRACE` + 1 s: tokio's timer and
    the server clock are different clocks, and an early fire would be
    `NotDue` and hold the seat forever.
  - The idle timeout is 30 s, three of the client's 10 s `time_ping`s; any
    inbound frame, including WebSocket ping and pong, resets it.
  - `Timing { idle_timeout, expiry_delay }` is a parameter of `router` so
    tests can shrink both; `Default` is production.
  - A rejoin that took over replaces the old subscription in the
    `Broadcaster`; the old connection sees its event channel end and
    closes, and its `DisconnectMember` is stale.
- **Chat keeps the last 500 messages in memory** (user decision), with
  sequence numbers that keep counting after old ones drop off.
- **`RoomRepository::update` takes a closure** that returns its result plus
  keep-or-delete, so check-then-act on a room (leave, then close if empty)
  can't interleave with another member's change. In-memory implementations run
  the closure under a `std::sync::Mutex` and return `std::future::ready`;
  nothing awaits while holding the lock.
- **The server's id generator lives in `bin-server`** (`ServerIds`: random room
  codes via `rand`, sequential member ids). Like `book-converter-rs`'s
  `RandomIds`, minting ids belongs to no adapter, and member ids only need to be
  unique within one server process, since rooms don't outlive it.
- **The adapter's connection logic is a pure decision function plus the socket
  loop.** `decide(state, message)` covers every state and message and only
  defers to the async use case for `create_room` when ready. The socket loop
  just sends replies, so adding a message is a compile error until every state
  handles it.
- **The cargo used here (1.100) warns about unused dependencies and unused
  workspace dependencies.** Workspace entries are added only when a crate uses
  them.
- **Broadcasts are small events carrying the room revision, not snapshots**
  (user decision, plan 002): a snapshot holds up to 500 chat messages, too
  heavy to resend on every change. Failed joins get dedicated codes
  (`room_not_found`, `room_full`) so a client can react without parsing text.
- **Room events are published inside `RoomRepository::update`'s closure**
  (plan 002), so they go out under the lock that orders the room's changes:
  in revision order, with each subscription starting exactly at the snapshot
  taken in the same closure (publish then subscribe on join; unsubscribe
  then publish on leave). Hence `RoomEvents` is a **sync** port, an
  exception to the async-port rule: the closure is a sync `FnOnce` under a
  `std::sync::Mutex`, and delivery is a non-blocking enqueue. Lock order is
  room store, then broadcaster; the broadcaster never calls the store.
- **Each member's event queue is bounded (64).** A member that falls that
  far behind is dropped from the subscribers; its connection sees the
  channel close and leaves the room normally. An unbounded queue would let
  one stalled client grow memory without limit, and `publish` must never
  block under the room lock.
- **Time sync is Cristian's algorithm over one ping/pong** (plan 004): the
  pong echoes `client_sent_ms` and carries one server stamp; the estimate
  takes the lowest-round-trip sample. Averaging waits for measured jitter.
  Pings work from `Ready` on, so a client can estimate before joining.
  The offset is a signed `i64` (the server's process-relative clock is
  usually far behind a client's), computed in `i128`. `ServerTime` and
  `SubmitIntent` share one clock instance (`Arc<MonotonicClock>`), so pongs
  and `Playing` anchors have the same origin.
- **Playback requests get `accepted` plus the same `playback_changed`
  broadcast everyone gets** (user decision, plan 003), so clients apply
  every state change through one code path. The reply always precedes the
  broadcast: the broadcast is only enqueued under the room lock, and the
  connection sends the reply before draining its queue.
- **Repeated intents and re-selecting the active item are accepted without
  a broadcast** (plan 003): no state change, no revision bump, `accepted`
  with the current revision.
- **The server clock is read inside the `update` closure** (plan 003), so
  `Playing` anchors follow apply order. **It is monotonic and counts from
  process start** (`MonotonicClock`): rooms don't outlive the process,
  clients only use `server - local` offsets, and wall-clock time can jump
  under NTP, which would move every `Playing` position.
- **Mechanical rules are enforced by tools, not by review.** Clippy bans
  clock reads, file and socket I/O, environment reads, and threads in
  `domain` and `app` (`crates/{domain,app}/clippy.toml`), and warns on
  `unwrap`/`expect` outside tests; `check-deps.py` guards crate edges;
  `scripts/check.sh` runs everything with terse output. This keeps LLM review
  and verification for design questions, and keeps check output small in an
  LLM's context. For the same reason `CLAUDE.md` no longer imports this file:
  it is read on demand.

- **Client sync decisions are pure `domain` logic** (plan 005), with
  thresholds sized for the two users' link (see Users and deployment). The
  playing tolerance adds the clock offset's uncertainty, because a drift
  smaller than the clock error can't be seen. Every threshold is a named
  constant, tested at, one below, and one above.
- **The client view relies on contiguous revisions** (plan 005): every
  revision bump a client can observe must be broadcast as exactly one event.
  `add_media` publishes `media_added` for this reason (plan 025).
- **The client is mpv in its own window plus an `egui`/`eframe` window**
  (user decision). mpv is portable on Windows (no installer, so it ships in
  the zip), plays nearly everything, and reports pause, seek, and position
  over JSON IPC. Chat can also be drawn over the video with mpv's
  `show-text`, so it stays visible in fullscreen. `egui` gives one native
  executable per platform with no runtime to install. Embedding the video in
  the app window (mpv's `--wid` or libmpv) is deferred: much more platform
  work for little gain with two users.
- **The window's shape** (user decisions, plans 018-019).
  - **Two binaries from `bin-client`** (user decision, revised).
    - `cowatcher` is the window, with no console on Windows.
    - `cowatcher-client` is the terminal mode, unchanged.
    - The zip ships `cowatcher.exe` and `mpv.exe`.
    - Why not one binary: Windows decides per executable whether it has a
      console. A console-less `.exe` can't print to the terminal it was
      started from without `AttachConsole`, and that needs `unsafe`, which
      is forbidden workspace-wide.
  - **Picking the file:** a "Choose file…" button with the native dialog
    (the `rfd` crate), and dropping a file on the window.
  - **The first version shows:**
    - Join or create.
    - Members, with who is connected and who is host.
    - Chat.
    - A status line: connected or reconnecting, the room code with a copy
      button, and file-mismatch warnings.
    - Play/pause buttons and the room's position.
  - **Chat is also drawn over the video** with mpv's `show-text`, so it is
    visible in fullscreen.
  - **On Windows the window mode opens no console.** It logs to a file
    next to the `.exe`, so problems can be sent to the owner. The terminal
    mode logs to the terminal.
- **The window runs on the main thread and the session on tokio** (plan
  020).
  - eframe runs on the main thread. `main` builds a multi-thread tokio
    runtime by hand and spawns `bin_client::window::control` on it.
  - The window sends `UiAction`s (start, play/pause, chat, leave) over an
    unbounded channel. The session side publishes a `Screen` snapshot into
    a shared `Arc<Mutex<Screen>>`, rebuilt in `after` after every input,
    ticks included.
  - The `egui::Context` is created in `UiHandle` and passed to
    `run_native_ext`, so `UiHandle::show` can `request_repaint` from any
    thread.
  - Closing the window ends the action channel, which leaves the room.
  - On Windows the log goes to `cowatcher.log` next to the `.exe`,
    replaced each run (the temp dir if there is no usable exe folder).
  - Pinned `eframe =0.37.0` (0.38 was under the two-week age rule) and
    `rfd =0.18.0` (xdg-portal, no GTK), both only in `adapter-ui-egui`.
  - The model module is pure and tested; rendering is checked by hand.
- **Chat over the video** (plan 018). The session shows other members'
  messages only (never your own echo, never a stale one) as `Name: text`
  through `MediaPlayer::show_text`, for 6 s, cut to 200 characters plus
  `…`. The adapter sends mpv's `show-text` with the `raw` prefix: the text
  is user-typed, and mpv expands `${...}` properties in it by default
  (e.g. `${path}` would reveal the local file path on another screen). A
  failed overlay (`PlayerError::Failed`) is ignored and never ends the
  session; only `Exited` does.
- **Client targets: Linux and Windows** (user decision). Windows builds come
  from either host (plan 014): cross-compiled with MinGW on Linux or built
  natively with MSVC on Windows, and packaged as a zip with `mpv.exe`.
- **Media fingerprint: file size plus a hash of sampled chunks** (user
  decision: shared, byte-identical copies). Hashing the full file would be
  slow on multi-GB files, and identical copies make sampling safe. A
  mismatch blocks playing that item with a clear message rather than warning,
  because with identical copies a mismatch means the wrong file.

- **The client is one `ClientSession` per joined room, driven by one input
  enum** (user decision, plan 006). Applying updates, handling player
  events, drift correction, and offset estimation share mutable state, so
  they are methods of one struct with `handle(ClientInput)`, not one struct
  per use case as on the server. `bin-client` picks the next input from
  server events, player events, UI requests, and a timer tick with one
  `tokio::select!` per loop iteration and calls `handle` with it (see the
  plan 009 decision below).
  The UI reads `room_position()` too: the room's position now, from the
  active item's playback state, the offset, and the local clock (the same
  arithmetic drift correction uses).
- **In-room client requests return once queued and are answered later**
  (user decision, plan 006). Only creating and joining a room wait for the
  reply. `accepted`, `error`, and `time_pong` come back as inputs, so the
  loop never waits out a round trip. Pong receive times are read when the
  loop handles them; queueing delay only inflates a sample's round trip,
  which the lowest-round-trip estimate discards. No request ids cross the
  port: replies come back in order.
- **No drift correction while this client's own requests are unresolved**
  (user decision, plan 006): until every request is answered and the view
  has reached the highest accepted revision (`PendingRequests`). Otherwise
  a tick between a user's pause and its broadcast would resume the player.
  Room updates still apply to the view meanwhile. Likewise, no correction
  while an echo is still expected (`EchoFilter::expire` first, so one lost
  echo can't block correction), to avoid duplicate commands and stray
  expectations that could swallow a user action.
- **A `RoomView` error ends the client session** (user decision, plan 006):
  over one ordered WebSocket a `Gap` means a bug. Resync waits for open
  question 6.
- **The player follows the room only when the active item is the loaded
  file** (plan 006); otherwise the session holds it paused, ignores its user
  events, and reports `Notice::MediaMismatch` when the room switches to
  another item. The host's file becomes the room's only item and is
  selected right after creation. `ClientSession::join` takes the player,
  so mpv is already running when the join is sent (see plan 009 below).

- **Client TLS: rustls with its default provider (aws-lc-rs) and webpki
  roots** (user decision, plan 007). Clients reach the server through
  Tailscale Funnel, which serves a Let's Encrypt certificate; the roots are
  compiled in, so the OS certificate store doesn't matter. The
  `rustls-tls-webpki-roots` feature of tokio-tungstenite brings no crypto
  provider, so `WsGateway::connect` installs aws-lc-rs explicitly (ring's
  `default_provider` is deprecated). aws-lc-rs builds for
  Windows both by the MinGW cross-compile (plan 013) and natively with MSVC
  (plan 014), so native-tls is not needed.
- **Whole-system tests live in a test-only crate, `bin-e2e`** (user
  decision, plan 007). Adapters may not depend on each other, dev
  dependencies included, so a test that needs both WebSocket adapters goes
  in a `bin-*` crate, which may depend on any adapter.
- **The client adapter remembers the room's media list** (user decision,
  plan 007). `ActiveMediaDto` carries only a fingerprint, but
  `PlaybackState` needs the item's duration, so the connection keeps the
  snapshot's `MediaItem`s and looks the active item up there. No protocol
  change. A fingerprint not in the list is a protocol violation. Since
  plan 025 it appends the item of each `media_added`.
- **Connecting is not part of `SessionGateway`** (plan 007).
  `WsGateway::connect(url)` does the TCP/TLS/WebSocket handshake and
  `hello`/`welcome` within `CONNECT_TIMEOUT` (10 s) and returns the gateway
  plus an event receiver that `bin-client`'s loop selects over.
  One task owns the socket (no `split()`), so tungstenite answers Ping
  frames while it reads, and events arrive in wire order.
- **Any server output the client adapter can't map is a protocol
  violation** (plan 007): bad JSON, a binary frame, a domain parse failure,
  a reply to an unknown request id, or a `welcome` after the handshake. The
  adapter logs it, closes the socket, and reports `ServerEvent::Disconnected`.
  Server and client are built from one workspace, so nothing tolerates
  unknown messages.
- **`leave` closes the socket quietly** (plan 007): no `Disconnected`
  event; the event channel just ends. The same happens when every
  `WsGateway` or the event receiver is dropped.
- **The client adapter reconnects** (plan 017).
  - Transport loss (a close frame, a socket error, end of stream, or the
    idle timeout) while in a room is reconnectable. A protocol violation is
    not: it stays final, since server and client are built together. A loss
    before create/join finished is not either: there is no seat yet.
  - The idle timeout is 30 s without any inbound frame, three of the
    session's 10 s pings, mirroring the server's. It applies only once a
    seat exists.
  - The adapter sends `ConnectionLost`, then redials at once. After a
    failed attempt it waits 1 s, doubling up to 15 s, and gives up with
    `Disconnected` 120 s (`RECONNECT_GRACE`) after the loss. Each attempt
    (connect, `hello`, `rejoin_room`) is bounded by `CONNECT_TIMEOUT`.
  - Fatal replies end it: `cannot_rejoin`, `room_not_found`,
    `wrong_passphrase`, `unsupported_version`, and a refused `hello`.
    Anything else is retried.
  - The reconnect token stays in the adapter (the wire string, never
    logged, no `Debug`); the port only gains `ConnectionLost` and
    `Rejoined`.
  - Requests arriving while offline are dropped with a debug log. `leave`
    while reconnecting stops quietly.
  - `Timing { idle_timeout, first_retry, max_retry, give_up_after }` is a
    parameter of `WsGateway::connect_with` so tests can shrink it; `Default`
    is production.
- **The session pauses and holds while offline** (plan 017).
  - `ConnectionLost` pauses the player (if it was playing) to mirror the
    server's auto-pause, and the session goes offline.
  - Offline, nothing is sent: `Request`, `SelectMedia`, and `Chat` give
    `Notice::NotConnected`; ticks neither ping nor correct; user player
    actions are classified (echoes are used up) but not forwarded.
  - `Rejoined` rebuilds the view from the snapshot, resets the pending
    requests (their replies died with the old connection), keeps the clock
    samples (same server clock), sends a ping burst, and then corrects as
    usual. Other members' drops and returns are notices.
- **mpv exiting ends the player's event channel** (plan 008).
  `MpvPlayer::start` spawns mpv and returns `(MpvPlayer, Receiver<PlayerEvent>)`,
  like `WsGateway::connect`. When mpv exits (window closed, crash) or the
  player is dropped, the receiver yields `None`, which `bin-client` turns
  into `ClientInput::PlayerExited`. No new port or type. On drop the
  adapter sends `quit`, reaps mpv, and removes the socket file (mpv leaves
  it behind) before the channel ends.
- **The user's mpv config is kept** (plan 008). The adapter passes no
  `--no-config`; the options it relies on (`--idle=yes`, `--pause`,
  `--keep-open=yes`, `--force-window=yes`, `--no-terminal`,
  `--no-resume-playback`) go on the command line, which overrides config
  files. `MpvConfig::extra_args` come after them (the last option wins).
- **Player events never block the mpv adapter** (plan 008). They are
  `try_send`'d into a 64-slot channel (`EVENT_BUFFER`) and dropped with a
  warning when it is full; otherwise a session awaiting `status()` with a
  full buffer would deadlock against the task that answers it.
- **A seek is reported at its landing position** (plan 008). After a
  `seek` event, the next `playback-restart` triggers a `time-pos` read,
  reported as `Seeked`. A burst (user arrow keys) collapses into one
  `Seeked`, since a newer seek or a new file makes a pending read stale. A
  load produces no `Seeked`. The adapter's own seeks are always
  `absolute+exact` with a 3-decimal string target, so they land on the
  frame at or after the target, well within `SEEK_ECHO_TOLERANCE`. In
  `status()`, mpv's "property unavailable" (no frame yet) reads as
  `seeking: true`, which drift correction leaves alone. Reaching the end
  with `--keep-open` pauses there and yields `Paused`, which the session
  sends as a user pause: everyone ends paused at the end.
- **The mpv adapter tolerates what it doesn't understand** (plan 008):
  unparseable lines and replies to unknown ids are logged and ignored. This
  is the opposite of the ws-client rule, because mpv is an external program
  whose versions vary.

- **Without `--join`, `cowatcher-client` creates a room** (user decision,
  plan 009) and prints `Room code: <CODE>` on stdout (logs go to stderr).
  With `--join CODE` it joins that room instead. Only a client can create a
  room, so a join-only command line could never be used on its own.
- **A stopgap fingerprint, `size:<bytes>`** (user decision, plan 009),
  computed by `SizeFingerprinter` in `bin-client`. Replaced in plan 010
  by `adapter-fingerprint`.
- **The fingerprint format is `cw1:<size>:<sha256-hex>`** (plan 010).
  Both clients must compute exactly the same string, so this is a contract
  between clients, though not part of `protocol`. `<size>` is the file
  length in decimal, and the hash is 64 lowercase hex digits (at most 89
  characters in all). A file of at most 16 MiB is hashed whole. A larger
  file is hashed over 16 ranges of 1 MiB each, concatenated: range `i`
  starts at `(size - 1 MiB) * i / 15` (integer division), so the first
  starts at 0 and the last ends at `size`. The size is in the string, not
  the hash input. SHA-256 comes from `sha2`, which is pure Rust and so
  cross-compiles to Windows without a C toolchain, unlike `blake3`'s
  default build. Any change to the hash or the sampling gets a new prefix
  (`cw2`); clients on different versions then see a mismatch, which is
  safe. The crate's tests pin known answers, computed independently with
  Python's `hashlib`.
- **One `tokio::select!` per loop iteration in place of one mpsc channel**
  (plan 009; idiomatic Rust over the earlier wording). `event_loop::run`
  selects (biased: shutdown, server, player, tick) one input, then awaits
  `handle` outside the `select!`, so no half-handled input is cancelled.
  The result is the same single ordered stream of `ClientInput`s, without
  forwarding tasks or a third channel. A server channel that ends without
  `Disconnected` is treated as `Disconnected`. Any `PlayerError::Exited`
  ends the session normally (window closed), so a closed window and Ctrl-C
  both exit 0, and a lost connection exits 1.
  Since plan 019 the loop takes `ClientInput`s from any front end (stdin
  lines parsed in the terminal binary, or the window) and calls
  `after(&session, notice)` after each handled input, so each front end
  renders in its own way.
- **mpv starts before the join** (plan 009). `ClientSession::join` takes
  the player, so `bin-client` starts mpv before joining, and a room code
  that parses but doesn't exist briefly opens and closes the mpv window. A
  code that doesn't parse fails before anything starts. Not worth
  restructuring `app` for. After the session ends, `main` drains the
  player's event channel (up to 3 s) so the adapter can reap mpv and
  remove its socket before the runtime shuts down.
- **One server-wide passphrase, checked at `hello`** (plan 011; answers
  most of Open question 9). `COWATCHER_PASSPHRASE` (or `--passphrase`) on
  the server. With none set, the server runs open and warns at startup, so
  local dev keeps working. A blank value is a startup error, not an open
  server. The check lives in `adapter-ws-server` next to the version check
  (version first), because admission is a transport concern. `domain` and
  `app` never see the passphrase: no port, no use case. The comparison is
  exact (no trimming) and touches every byte when the lengths match. There
  is no rate limiting; a long passphrase is the defense. The wire change
  is additive (an optional `hello.passphrase`, error code
  `wrong_passphrase`), so the protocol stays at v1. On the client,
  `--passphrase` / `COWATCHER_PASSPHRASE` is read at runtime. Its default,
  like `--server`'s from `COWATCHER_SERVER`, is baked in at compile time
  with `option_env!`, so the partner's release build needs no flags. The
  passphrase can be read from the `.exe`, which is accepted for a zip sent
  only to the partner, and `--help` hides it. `ConnectError::WrongPassphrase`
  is its own variant so a future UI can ask again.

- **Chat is a request like any other, with a broadcast to everyone**
  (plan 012). `send_chat` gets `accepted` with the room's current
  revision (chat never bumps it), then `chat_posted` goes to every member,
  the sender included, so the sender shows its own message with the
  server's seq and time. The change is additive, so the protocol stays
  at v1, and no new error code was needed.
- **A sent chat counts in `PendingRequests`** (plan 012). Replies are
  matched by count, not id, so leaving chat out would let its `accepted`
  settle someone else's request. The cost is that drift correction waits
  about one round trip after a chat, which is harmless.
- **The client's chat lives in `RoomView`, outside the revision chain**
  (plan 012). `receive_chat` orders by `ChatSeq`: a message not after the
  last kept one is `Stale`, and a skipped seq is tolerated (unlike a
  revision `Gap`, it can't desync playback). The view keeps the last
  `CHAT_HISTORY_CAPACITY` messages, like the server.
- **The command-line client chats in the terminal** (user decision, plan
  012). Each stdin line is one message (blank lines are skipped), and
  messages print as `Name: text` on stdout, with the snapshot's history
  printed on joining. stdin is read on a dedicated `std::thread` feeding
  an mpsc channel, not with tokio's `Stdin`, whose pending read can't be
  cancelled and would hold up shutdown until Enter. The thread is never
  joined. A closed stdin only turns chat off, not the session. Chat over
  the video (mpv `show-text`) is drawn too (plan 018).
- **The Windows client is cross-compiled with MinGW, and aws-lc-rs
  stays** (plan 013). aws-lc-sys builds with `x86_64-w64-mingw32-gcc`
  alone. rustls's default features turn on its `prebuilt-nasm`, so it
  needs no nasm or cmake. The `.exe` imports only Windows system DLLs,
  so the zip holds just the client and `mpv.exe`.
  Plan 014 added the native MSVC build (next decision).
- **On Windows the mpv adapter uses a named pipe** (plan 013),
  `\\.\pipe\cowatcher-mpv-<pid>-<n>`. The only platform code is the
  stream type, its open call, the default name, and skipping the
  socket-file removal. tokio's pipe `open` is synchronous and fails
  until mpv creates the pipe, so the existing connect poll covers it.
- **`bin-client` prefers the mpv next to its own executable** (plan
  013): `mpv` plus the platform's exe suffix in `current_exe()`'s folder,
  else `mpv` on `PATH`. Where the zip puts mpv is a packaging decision,
  so the lookup lives in the composition root, not the adapter.
- **The Windows `.exe` is built per host, with a static C runtime on
  MSVC** (plan 014, user decision over always-MSVC or always-MinGW).
  - On Linux, `scripts/check-windows.sh` cross-compiles
    `x86_64-pc-windows-gnu` with MinGW. On Windows, it builds
    `x86_64-pc-windows-msvc` natively.
  - `.cargo/config.toml` sets `+crt-static` for the MSVC target. Without
    it, the `.exe` imports `VCRUNTIME140.dll` and the `api-ms-win-crt-*`
    DLLs and won't start without the Visual C++ runtime. The setting
    applies to native dev builds on Windows too, which pass unchanged.
  - Both builds import only Windows system DLLs, so either can go in the
    zip. The two `.exe`s differ, so the zip depends on which host built
    it.
  - The DLL check uses `llvm-objdump` from rustup's `llvm-tools` on both
    hosts. It fails on MinGW runtime DLLs (`libgcc`, `libwinpthread`,
    `libstdc++`) and MSVC runtime DLLs (`vcruntime`, `msvcp`,
    `ucrtbase`, `api-ms-win-crt-*`).
  - The script stays out of `check.sh`: the release build is slow and
    needs per-host tooling.
- **The window asks for the server URL and passphrase, and remembers
  them** (user decision, 2026-12-13; revises "the URL and passphrase come
  preconfigured"). The setup screen has both fields, prefilled from the
  last successful connection, else from the build-time defaults
  (`COWATCHER_SERVER`, `COWATCHER_PASSPHRASE`). They are saved to a small
  settings file in the user's config folder only after a connection
  succeeds. The passphrase is saved in plain text, which is accepted: it
  is no more exposed than when baked into the `.exe`. Reading and writing
  the file is the composition root's job (`bin-client`), not a port: only
  the window uses it, and nothing needs to fake it. The terminal mode
  keeps its flags. Plan 021: saved after `hello` succeeds and before the
  room is created or joined, so a wrong room code still remembers a good
  server; `0600` on Unix; an unreadable file is ignored with a warning.
- **Security stays TLS plus one shared passphrase, with no accounts**
  (user decision, 2026-12-13, confirming open question 9). Funnel's TLS
  encrypts everything between each client and the server. The server
  sees plaintext, which is accepted because it is the owner's machine.
  Per-person keys and end-to-end encrypted chat were considered and
  declined.
- **A room starts without media; the host shares a file later** (user
  decisions, 2026-12-13).
  - Creating a room needs only a name, so you can chat before anyone picks
    a file.
  - Only the host shares (adds and selects) media, as already decided.
    The host's client fingerprints the file, then sends `add_media`
    followed by `select_media`.
  - When an item becomes active, each member picks their own copy. It
    must match the item's fingerprint before their player opens. A member
    without a matching file stays in the room and chats.
  - **Closing your own mpv window pauses the room for everyone**, like a
    dropped connection does. You go back to chat and can reopen the player
    to keep watching. The item stays active.
  - **"Stop sharing"** (host only) clears the active item
    (`select_media(None)`). Everyone's player closes and everyone goes
    back to chat.
  - Plan 025 did the wire and server: `create_room` and `Room::create`
    take no media. `ClientSession::create` sends `create_room`,
    `add_media`, and `select_media` in a row until the client step.

- **Emoji in chat: `:` shortcodes and a picker grid** (user decisions,
  2026-12-13).
  - Typing `:` and at least two letters opens a popup over the composer
    with up to 8 matches. Shortcodes that start with the query rank
    first, then those that contain it. ↑/↓ moves, Tab or Enter inserts,
    Esc dismisses. While the popup is open, Enter picks rather than
    sends. A complete `:name:` converts without the popup.
  - A smiley button on the composer opens a small grid of frequent
    emoji.
  - The names come from the `emojis` crate (GitHub/Slack shortcodes), a
    new external dependency of `adapter-ui-egui` only.
  - The emoji character itself is inserted, so chat stays plain text on
    the wire and in mpv's overlay. The matching is a pure function in
    `adapter-ui-egui`'s model, not `domain`: it is a window concern.
  - The `:` popup is egui's own `CompletionPopup`. The picker grid is
    `FREQUENT_EMOJI` (24 shortcodes). The crate is pinned as
    `emojis = "=0.9.1"`.

- **Markdown in chat** (user decision, 2026-12-13). An inline subset:
  bold, italic, inline code, strikethrough, and bare URLs as links.
  - It is parsed in-house, in `domain::markup`. Both `app` (the mpv
    overlay) and `adapter-ui-egui` (rendering) need it, adapters can't
    share code, and `app` can't depend on an adapter, so `domain` is the
    only shared home. It is pure text logic with no new dependency.
  - It is rendering only: the wire carries the raw text, and `ChatText`'s
    rules are unchanged.
  - It is stripped to plain text in mpv's overlay.

- **The window has snapshot tests.** `egui_kittest` with `wgpu`, as a
  dev-dependency of `adapter-ui-egui`, Linux only.
  - The references live in `crates/adapter-ui-egui/tests/snapshots/`.
  - `UPDATE_SNAPSHOTS=1` regenerates them, and every changed PNG is
    reviewed.
  - Emoji aren't covered, because the harness has no system fonts.
  - The harness is built with `build_eframe`, not `build_ui_state`: the
    latter wraps the UI in an 8px margin the real window doesn't have.
  - Each test holds a shared `GPU` mutex. Several live wgpu devices under
    load crashed Mesa's lavapipe (SIGSEGV) about once per `check.sh` run.
- **Server deployment** (user decisions, 2026-12-13; not yet applied).
  - **Split by concern.** The infra repo (`new-proxmox`) owns the
    container, Tailscale, Funnel, the systemd unit as installed, and the
    passphrase. This repo owns building the server binary and a reference
    systemd unit.
  - **Deploy from Linux or Windows.** The server is a static
    `x86_64-unknown-linux-musl` binary linked with the toolchain's
    `rust-lld`, so neither machine needs a C toolchain or cross linker
    (`bin-server` has no C dependencies; verified on Windows 2026-12-13:
    a 4.7 MB static-pie ELF in 32 s). It is copied into the container
    with `pct push`; no CI and no toolchain in the container.
  - **Funnel goes through a reverse proxy** shared with the owner's other
    apps, one path each (user decision, 2026-12-13). The proxy strips
    `/cowatcher`, so the server keeps serving `/ws` and clients use
    `wss://<node>.<tailnet>.ts.net/cowatcher/ws` (the client takes the URL
    as typed; no code change). Where the proxy and server run is planned
    in the infra repo.
  - **The passphrase** comes from the infra repo's git-ignored `.env`
    (`COWATCHER_PASSPHRASE`) and is written to a `0600` systemd
    `EnvironmentFile` without being printed.

## Open questions

1. ~~Media player~~ Answered: mpv in its own window, driven over JSON IPC
   (see Decisions).
2. ~~Client UI technology~~ Answered: `egui`/`eframe` (see Decisions).
3. ~~Who may control playback?~~ Answered: everyone controls playback; only
   the host manages media (see Decisions).
4. **Stale intents.** When `based_on` is older than the room's revision, apply
   anyway (last writer wins), or reject and let the client re-decide?
5. ~~Fingerprint~~ Answered: copies are byte-identical, so the check is
   strict, with size plus a hash of sampled chunks, checked against the
   active item when a session starts and whenever it changes (see Decisions).
6. ~~Reconnecting~~ Answered: a dropped member keeps their seat for a
   grace period and rejoins with a reconnect token; the room auto-pauses
   and shows them as disconnected (see Decisions).
7. **Waiting for everyone.** Should play wait until every member has loaded the
   media / buffered (a "ready" barrier), or start immediately?
8. ~~Chat history~~ Answered: the last 500 messages, in memory.
9. ~~Hosting and security~~ Answered: Proxmox LXC behind Tailscale Funnel,
   which provides TLS (see Users and deployment). Funnel is public and
   `ts.net` hostnames appear in certificate-transparency logs, so the server
   requires one server-wide passphrase at `hello` (see Decisions). Rate
   limiting is not planned.
10. **The live mpv tests on Windows.** `tests/player.rs` passes a temp-dir
   file path as `socket_path`. On Windows, mpv would turn that into a pipe
   name that `ClientOptions::open` doesn't match, so if mpv is installed on a
   Windows dev machine, those tests fail instead of skipping. Plan 013 left
   this out of scope. Options: a per-platform test path helper, or skipping
   the tests on Windows.
11. ~~Markdown in chat~~ Answered: an inline subset, parsed in
    `domain::markup`, rendering only, and stripped in mpv's overlay (see
    Decisions, "Markdown in chat").
12. **Getting the file to members.** Today each member gets the file out
    of band (e.g. a Drive link sent separately). The user wants the room
    to do it (2026-12-13), from the cheapest to the most direct:
    - *Link sharing:* the host attaches a URL (direct HTTP(S), Dropbox,
      S3 presigned, Google Drive) to a media item; each client downloads
      it itself, with resume, and the existing fingerprint check accepts
      the result. Only the URL crosses the server. Needs a protocol field
      on the item and a client download port and adapter.
    - *Direct transfer, peer to peer:* the server relays only connection
      setup; bytes flow host to member (e.g. a QUIC/WebRTC library with
      NAT traversal and a relay fallback). Keeps "media bytes never pass
      through the server", but is a large new dependency.
    - *Host-served link:* the host's machine serves the file over its own
      Tailscale Funnel port and shares that as a link (reusing link
      sharing's downloader). Limited by Funnel's bandwidth.
    - *Relaying through the server:* rejected unless the rule changes:
      it breaks "media bytes never pass through the server", and Funnel is
      not meant for bulk transfer.
    **For now (user decision, 2026-12-13): nothing is built.** The host
    posts a Google Drive link in chat, and each member downloads it and
    picks their copy. A link field would only add convenience (auto
    download and pick), since chat already carries the link. Leans if it
    is ever built: download rather than stream into mpv (seeks over the NZ
    link would rebuffer and desync), into the Downloads folder by default,
    with no full hash (size and sampled chunks, plus `If-Range` on
    resume). Before any peer-to-peer work, measure a real transfer to NZ
    with n0's `sendme` (direct or relayed, throughput, Windows firewall
    prompt); a router port forward to the host is the cheaper direct
    alternative.
