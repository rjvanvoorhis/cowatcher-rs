# Plan 002: Join a room, and broadcast membership changes

## Context / why

The server can create a room (plan 001), but nobody else can enter it, so
nothing is shared yet. This plan adds:

- `JoinRoom` (server): a second connection joins a room by code.
- The `RoomEvents` port: one connection's change reaches every other member.
  Every later server feature (chat, playback intents, media selection) will
  reuse it, so its ordering guarantee matters more than this feature.
- Broadcasts for joining and leaving, including the host passing to someone
  else.

Decided with the user:
- **Small events, not snapshots:** `member_joined { revision, member }` and
  `member_left { revision, member_id, host }`. A snapshot holds up to 500
  chat messages, too heavy to resend on every change.
- **Dedicated error codes** `room_not_found` and `room_full`. A code that
  doesn't parse stays `invalid_request`.
- **The protocol stays at v1** (architecture.md, Decisions): add messages
  and codes without bumping `PROTOCOL_VERSION`.

Design decisions made here (the verifier records them in architecture.md):

1. **Events are published inside `RoomRepository::update`'s closure**, so
   they go out under the same lock that orders a room's changes. One room's
   events are therefore published in revision order, and a member's
   subscription starts at exactly the revision of the snapshot it was sent.
   The joiner subscribes in the same closure that admits it, after the
   `member_joined` publish, so it never receives its own join and never
   misses the event that follows its snapshot. The host subscribes the same
   way in `CreateRoom`.
2. **So `RoomEvents` is a sync port**, unlike the async-port rule in
   Decisions: the `update` closure is a sync `FnOnce` run under a
   `std::sync::Mutex`, and delivery is a non-blocking enqueue. Its
   `Subscriber` is an associated type, opaque to `app`; the WebSocket
   adapter's is an `mpsc::Sender`.
3. **Each subscriber has a bounded queue (64 messages).** A member whose
   queue is full is dropped from the room's subscribers. Its connection sees
   the channel close, ends, and leaves the room through the normal path. An
   unbounded queue would let one stalled client grow memory without limit,
   and `publish` must never block while holding the room lock.

Lock order: the room store's mutex is taken first, then the broadcaster's
mutex inside it. The broadcaster never calls the room store, and the
connection never holds the broadcaster's lock while calling a use case, so
this cannot deadlock.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `wire-protocol`, `rust-idioms`.
(No `domain` change: `Room::admit`, `remove_member`, `Departure`, and
`Revision` already do what's needed.)

## Files to touch (and nothing else)

| Path | Crate / layer | Side |
|---|---|---|
| `crates/app/src/server/ports.rs` | app | server: new port `RoomEvents`, new type `RoomEvent` |
| `crates/app/src/server/join_room.rs` (new) | app | server: new use case `JoinRoom` |
| `crates/app/src/server/mod.rs` | app | server: `pub mod join_room;` |
| `crates/app/src/server/create_room.rs` | app | server: takes `RoomEvents`, subscribes the host |
| `crates/app/src/server/leave_room.rs` | app | server: takes `RoomEvents`, unsubscribes and publishes |
| `crates/app/src/testing.rs` | app | fake `RecordingEvents`, `Delivery` |
| `crates/protocol/src/lib.rs` | protocol | new messages `join_room`, `room_joined`, `member_joined`, `member_left`; error codes `room_not_found`, `room_full` |
| `crates/adapter-ws-server/Cargo.toml` | adapter | `tokio` in `[dependencies]` with features `["sync", "macros"]` |
| `crates/adapter-ws-server/src/events.rs` (new) | adapter | server: `Broadcaster` implements `RoomEvents` |
| `crates/adapter-ws-server/src/lib.rs` | adapter | server: `Handlers` gains `join_room`; `pub use events::Broadcaster` |
| `crates/adapter-ws-server/src/connection.rs` | adapter | server: join handling, event forwarding |
| `crates/adapter-ws-server/src/mapping.rs` | adapter | server: `RoomEvent` -> `ServerMessage` |
| `crates/adapter-ws-server/tests/create_room.rs` -> `tests/rooms.rs` | adapter | rename with `git mv`, then add join tests |
| `crates/bin-server/src/main.rs` | bin | wiring |

New dependency edge: the existing external crate `tokio` moves from a
dev-dependency to a regular dependency of `adapter-ws-server` (it is already
in the build via axum). No other new edges, no new external crates.

Do NOT modify: anything in `crates/domain/`, `PROTOCOL_VERSION`,
`crates/bin-server/src/ids.rs`, `scripts/`, any `clippy.toml`, the workspace
`Cargo.toml`, `CLAUDE.md`, `docs/architecture.md`, `.claude/`.

## Steps

After each crate, run `cargo test -p <crate>` and `cargo clippy -p <crate>
--all-targets`. Doctests on every new public item: success, plus each
`# Errors` arm.

### Step 1: app, server side: the port (`ports.rs`)

```rust
use domain::member::Member;
use domain::room::Revision;

/// A change to a room that its members are told about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomEvent {
    /// `member` was admitted; the room is now at `revision`.
    MemberJoined { member: Member, revision: Revision },
    /// `member` left; `host` is the host afterwards (changed if the host left).
    MemberLeft { member: MemberId, host: MemberId, revision: Revision },
}

/// Delivers room events to the room's members.
///
/// Sync and non-blocking on purpose: use cases call it inside
/// `RoomRepository::update`'s closure, so a room's events go out in revision
/// order and a subscription starts exactly at the snapshot taken in the same
/// closure.
pub trait RoomEvents {
    /// How the adapter reaches one member; opaque to `app`.
    type Subscriber: Send;
    /// Delivers `code`'s future events to `member` through `subscriber`.
    fn subscribe(&self, code: &RoomCode, member: MemberId, subscriber: Self::Subscriber);
    /// Stops delivering to `member`; no-op if not subscribed.
    fn unsubscribe(&self, code: &RoomCode, member: MemberId);
    /// Delivers `event` to every current subscriber of `code`.
    fn publish(&self, code: &RoomCode, event: &RoomEvent);
}
```

Add forwarding impls in the same style as the other ports:
`impl<P: RoomEvents + Sync> RoomEvents for &P` and
`impl<P: RoomEvents + Send + Sync> RoomEvents for Arc<P>`, each with
`type Subscriber = P::Subscriber;`.

### Step 2: app: the fake (`testing.rs`)

```rust
/// One `publish` call: who was subscribed at that moment, and what was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery { pub code: RoomCode, pub to: Vec<MemberId>, pub event: RoomEvent }

/// Records subscriptions and deliveries. `Subscriber = ()`.
#[derive(Debug, Default)]
pub struct RecordingEvents { /* Mutex<(HashMap<RoomCode, Vec<MemberId>>, Vec<Delivery>)> or two fields */ }
impl RecordingEvents {
    #[must_use] pub fn new() -> Self;
    /// Members subscribed to `code`, in subscription order.
    #[must_use] pub fn subscribers(&self, code: &RoomCode) -> Vec<MemberId>;
    /// Every `publish` so far, in order.
    #[must_use] pub fn deliveries(&self) -> Vec<Delivery>;
}
```

`subscribe` appends the member (no duplicates). `unsubscribe` removes it, and
drops the room's entry once it is empty. `publish` records a `Delivery` whose
`to` is the current subscriber list. Use the file's existing `lock` helper.
Add a doctest for each method.

### Step 3: app: `CreateRoom` subscribes the host (`create_room.rs`)

- `CreateRoom<R, I, E>`; `new(rooms, ids, events)`; bounds add
  `E: RoomEvents + Sync`.
- `execute(&self, request, subscriber: E::Subscriber)`. Keep the retry loop
  as it is, but on a successful insert `break` with the code instead of
  returning. Then:

```rust
let room = self
    .rooms
    .update(&code, |room| {
        self.events.subscribe(&code, host.id, subscriber);
        (room.clone(), AfterUpdate::Keep)
    })
    .await?;
Ok(CreatedRoom { host: host.id, room })
```

  The `room` returned is now the clone taken inside `update`, not the one
  built before the insert.
- `NoFreeCode` and the other errors subscribe nothing; the subscriber is
  just dropped.
- Update the existing doctests and tests to pass a `RecordingEvents` and
  `()`. Add: after a successful create, `subscribers(code) == [host]` and
  `deliveries()` is empty; after `NoFreeCode`, nobody is subscribed.

### Step 4: app: `JoinRoom` (new `join_room.rs`)

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRoomRequest { pub code: RoomCode, pub name: DisplayName }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedRoom { pub member: MemberId, pub room: Room }

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JoinRoomError {
    #[error(transparent)] Room(#[from] RoomError),
    #[error(transparent)] Repository(#[from] RepositoryError),
}

pub struct JoinRoom<R, I, E> { rooms: R, ids: I, events: E }
// new(rooms, ids, events); bounds as CreateRoom.

pub async fn execute(&self, request: JoinRoomRequest, subscriber: E::Subscriber)
    -> Result<JoinedRoom, JoinRoomError>
{
    let member = Member { id: self.ids.member_id(), name: request.name };
    let id = member.id;
    let code = request.code;
    let outcome = self
        .rooms
        .update(&code, |room| match room.admit(member.clone()) {
            Ok(()) => {
                // Publish first: the joiner must not receive its own join.
                self.events.publish(&code, &RoomEvent::MemberJoined { member, revision: room.revision() });
                self.events.subscribe(&code, id, subscriber);
                (Ok(room.clone()), AfterUpdate::Keep)
            }
            Err(e) => (Err(e), AfterUpdate::Keep),
        })
        .await?;
    Ok(JoinedRoom { member: id, room: outcome? })
}
```

Tests:
- Doctest (happy path): create (host 1), then join "Bo". Assert
  `member == MemberId(2)`, two members, `revision() == Revision(1)`,
  `subscribers == [1, 2]`, and `deliveries() == [Delivery { code, to:
  vec![MemberId(1)], event: MemberJoined { member: bo, revision: Revision(1) } }]`.
- `# Errors` doctest: an unknown code gives
  `Repository(RepositoryError::NotFound(code))`.
- `#[cfg(test)]`: a full room. Create, then 15 joins succeed (16 members);
  the 16th join gives `Room(RoomError::RoomFull { max: 16 })`, with no new
  delivery and no new subscriber. Use `domain::room::MAX_MEMBERS`, not a
  literal.

### Step 5: app: `LeaveRoom` publishes (`leave_room.rs`)

`LeaveRoom<R, E>`; `new(rooms, events)`. The closure becomes:

```rust
|room| match room.remove_member(member) {
    Ok(Departure::LastMember) => {
        self.events.unsubscribe(code, member);
        (Ok(Departure::LastMember), AfterUpdate::Delete)
    }
    Ok(departure) => {
        self.events.unsubscribe(code, member);
        self.events.publish(code, &RoomEvent::MemberLeft {
            member, host: room.host(), revision: room.revision(),
        });
        (Ok(departure), AfterUpdate::Keep)
    }
    Err(e) => (Err(e), AfterUpdate::Keep),
}
```

Unsubscribe before publishing, so the leaver isn't sent its own departure.
On `NotAMember`, touch nothing. Extend the tests:
- host leaves with Bo present: one delivery to `[2]` with
  `MemberLeft { member: 1, host: 2, revision: Revision(2) }`;
  `subscribers == [2]`.
- the last member leaves: no delivery, `subscribers` empty, room deleted.
- non-member: no delivery, subscribers unchanged.

Seed the second member through `JoinRoom` (not a raw `update`/`admit`), so
it is subscribed.

### Step 6: protocol (`lib.rs`)

Add exactly these (`snake_case` tags, as the existing ones):

```rust
// ClientMessage
JoinRoom { request_id: u64, code: String, display_name: String },
// ServerMessage
RoomJoined { request_id: u64, member_id: u64, room: RoomSnapshot },
MemberJoined { revision: u64, member: MemberDto },
MemberLeft { revision: u64, member_id: u64, host: u64 },
// ErrorCode
RoomNotFound, RoomFull,
```

Fixed-JSON round-trip tests (via `assert_wire`), one per new variant:
- `{"type":"join_room","request_id":3,"code":"K7Q2XM","display_name":"Bo"}`
- `room_joined`: reuse the `room_created` test's snapshot, with
  `"type":"room_joined","request_id":3,"member_id":2`.
- `{"type":"member_joined","revision":1,"member":{"id":2,"display_name":"Bo"}}`
- `{"type":"member_left","revision":2,"member_id":1,"host":2}`
- the error codes: one `error` fixture each, with `"code":"room_not_found"`
  and `"code":"room_full"`.

### Step 7: adapter-ws-server

**7.1 `Cargo.toml`:** under `[dependencies]` add
`tokio = { workspace = true, features = ["sync", "macros"] }`. Leave the
`[dev-dependencies]` tokio line as it is; cargo merges the features.

**7.2 `mapping.rs`:** `pub fn event_message(event: &RoomEvent) -> ServerMessage`,
mapping to `MemberJoined { revision, member: MemberDto { id, display_name } }`
and `MemberLeft { revision, member_id, host }`. Reuse the snapshot's
member-to-DTO conversion (extract a `member_to_dto` helper).

**7.3 `events.rs` (new):**

```rust
/// How many undelivered events a member may have queued before it is dropped.
pub const EVENT_BUFFER: usize = 64;

/// Fans room events out to member connections. Implements `RoomEvents`.
#[derive(Debug, Default)]
pub struct Broadcaster {
    rooms: Mutex<HashMap<RoomCode, HashMap<MemberId, mpsc::Sender<ServerMessage>>>>,
}
// pub fn new() -> Self;
impl RoomEvents for Broadcaster {
    type Subscriber = mpsc::Sender<ServerMessage>;
    // subscribe: entry(code).or_default().insert(member, tx)
    // unsubscribe: remove; drop the room's entry once it is empty
    // publish: map once with event_message, then
    //   members.retain(|member, tx| match tx.try_send(message.clone()) {
    //       Ok(()) => true,
    //       Err(TrySendError::Full(_)) => { tracing::warn!(...fell behind, dropping); false }
    //       Err(TrySendError::Closed(_)) => false,
    //   });
    //   and drop the room's entry if it is now empty.
}
```

Lock poisoning: copy the `lock` helper from `app::testing`
(`unwrap_or_else(PoisonError::into_inner)`), with no `unwrap`.

`#[cfg(test)]` (no runtime needed: `mpsc::channel`, `try_send`, and
`try_recv` are sync):
- publish reaches every subscriber except one that unsubscribed;
- a subscriber whose receiver never drains gets exactly `EVENT_BUFFER`
  messages and is then dropped: after the next publish, its `try_recv`
  yields those messages and then `TryRecvError::Disconnected`.

**7.4 `lib.rs`:**

```rust
mod events;
pub use events::{Broadcaster, EVENT_BUFFER};

pub struct Handlers<R, I> {
    pub create_room: CreateRoom<R, I, Arc<Broadcaster>>,
    pub join_room: JoinRoom<R, I, Arc<Broadcaster>>,
    pub leave_room: LeaveRoom<R, Arc<Broadcaster>>,
}
```

The `router`/`ws_handler` bounds stay as they are.

**7.5 `connection.rs`:**

- `decide`: add `ClientMessage::JoinRoom` arms that mirror `CreateRoom`:
  `AwaitingHello` -> `hello_required` (with `request_id`); `InRoom` ->
  `already_in_room`; `Ready` -> `Decision::Join { request_id, code: &str,
  display_name: &str }`.
- `join(handlers, request_id, code, display_name, tx) -> Step`: parse with
  `RoomCode::parse` and `DisplayName::parse`; a parse failure gives
  `invalid_request` with the error's message, and the state stays `Ready`.
  Map the use case's result:

| Result | Reply | Next state |
|---|---|---|
| `Ok(joined)` | `RoomJoined { request_id, member_id, room: snapshot(&joined.room) }` | `InRoom { code, member }` |
| `Err(Repository(NotFound(_)))` | error `room_not_found` | `Ready` |
| `Err(Room(RoomFull { .. }))` | error `room_full` | `Ready` |
| any other `Err` | `tracing::error!` + error `internal` ("could not join room") | `Ready` |

- `create(...)` gains a `tx` parameter, passed to `execute`.
- `run`: keep `let mut events: Option<mpsc::Receiver<ServerMessage>> = None;`.
  For each `Decision::Create`/`Decision::Join`, make a fresh
  `mpsc::channel(EVENT_BUFFER)`, pass `tx` to the use case, and set
  `events = Some(rx)` only if `step.next` is `InRoom` (otherwise drop
  `rx`). The loop waits on both sources; resolve `select!` to a value and
  handle it outside, so no borrow outlives the `select!`:

```rust
enum Input { Frame(Option<Result<Message, axum::Error>>), Event(Option<ServerMessage>) }

async fn next_event(events: &mut Option<mpsc::Receiver<ServerMessage>>) -> Option<ServerMessage> {
    match events {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

loop {
    let input = tokio::select! {
        frame = socket.recv() => Input::Frame(frame),
        event = next_event(&mut events) => Input::Event(event),
    };
    match input {
        Input::Event(Some(message)) => if !send(&mut socket, &message).await { break },
        Input::Event(None) => { tracing::warn!("member fell behind; closing"); break }
        Input::Frame(Some(Ok(frame))) => { /* the existing per-frame handling */ }
        Input::Frame(_) => break,
    }
}
```

  `Message::Close(_) => break` and `Ping`/`Pong => continue` keep their
  meaning inside the frame arm. Leaving the room after the loop is
  unchanged.

**7.6 Tests:** `git mv tests/create_room.rs tests/rooms.rs`. In `start()`,
share one `Arc<SequentialIds>` and one `Arc<Broadcaster>` across all three
use cases. Keep every existing test passing unchanged, and add:

1. `join_room_and_broadcast`: Ana creates; Bo joins with code `"aaa-aaa"`
   (it parses to `AAAAAA`). Bo gets `RoomJoined { request_id, member_id: 2,
   room }` with `revision: 1`, host 1, members `[Ana(1), Bo(2)]`. Ana gets
   `MemberJoined { revision: 1, member: {2, "Bo"} }`.
2. `joiner_does_not_get_its_own_join`: Ana creates; Bo joins; Cy joins. Bo's
   next message after its `room_joined` is `MemberJoined { revision: 2,
   member: {3, "Cy"} }`.
3. `host_leaving_passes_host`: Ana creates, Bo joins, Ana closes. Bo gets
   `MemberLeft { revision: 2, member_id: 1, host: 2 }`.
4. `member_leaving_is_broadcast`: Ana creates, Bo and Cy join, Bo closes.
   Ana and Cy each get `MemberLeft { revision: 3, member_id: 2, host: 1 }`.
5. `join_errors`: `"ZZZZZZ"` gives `room_not_found`; `"!!"` gives
   `invalid_request`; a blank name gives `invalid_request`; after these,
   a valid join on the same connection succeeds (the state stayed `Ready`).
6. `join_before_hello`: gives `hello_required` with the `request_id`.
7. `join_while_in_room`: gives `already_in_room`.
8. `room_full`: create, then 15 joins succeed; the next join gives
   `room_full`. Keep all 16 clients alive until the assertion.

### Step 8: bin-server (`main.rs`)

```rust
let rooms = Arc::new(InMemoryRooms::new());
let ids = Arc::new(ServerIds::new());
let events = Arc::new(Broadcaster::new());
let handlers = Handlers {
    create_room: CreateRoom::new(rooms.clone(), ids.clone(), events.clone()),
    join_room: JoinRoom::new(rooms.clone(), ids, events.clone()),
    leave_room: LeaveRoom::new(rooms, events),
};
```

## Acceptance checks

1. `scripts/check.sh`: all four steps pass.
2. `cargo test -p protocol`: four new message fixtures plus the two
   error-code fixtures.
3. `cargo test -p app`: the doctests and tests from steps 2–5, including the
   full-room case.
4. `cargo test -p adapter-ws-server --test rooms`: the 8 old and 8 new tests
   pass, and `events.rs`'s unit tests pass.
5. `git diff --stat HEAD` lists only the files under "Files to touch" (the
   rename shows as `tests/{create_room.rs => rooms.rs}`).
6. Manual, if `websocat` is installed (otherwise skip and say so): run
   `cargo run -p bin-server`, then in two terminals run
   `websocat ws://127.0.0.1:7878/ws`. Send hello and create in one and
   hello and join in the other; the first shows `member_joined`. Closing
   the first shows `member_left` with `host` set to the second member's id.

## Out of scope

- The client side (`app::client`, `adapter-ws-client`), even though the
  `wire-protocol` skill says both sides change together: no client exists
  yet, and its handling of these messages comes with it.
- Chat, playback intents, media management, time sync, and a `Clock` port.
  These will reuse `RoomEvents`, but none is added here.
- Reconnect tokens, unique display names (two "Ana"s are allowed; ids tell
  them apart), rate limits on guessing codes.
- `docs/architecture.md`, `CLAUDE.md` (the verifier updates them).
- Changes to `domain`. If something seems to need one, stop and report.

## Risks / notes for the implementer

- **One shared id generator.** `CreateRoom` and `JoinRoom` must share one
  `Arc<SequentialIds>`/`Arc<ServerIds>`. With two separate generators, a
  joiner gets `MemberId(1)` and `admit` fails with `AlreadyMember`. If you
  see `AlreadyMember` from a join, this is why.
- **Order inside the closures is the point of the design:** publish then
  subscribe in `JoinRoom`; unsubscribe then publish in `LeaveRoom`. Don't
  move either call out of the `update` closure "to avoid holding the lock".
  That would bring back the race this plan removes.
- **The `room` in `CreatedRoom` now comes from inside `update`.** It is
  identical except in the (theoretical) case of someone joining between
  insert and subscribe, in which case it correctly includes them.
- **`socket.recv()` is cancel-safe** (axum 0.8.9: `recv` is
  `self.next().await` on a `Stream`), and so is tokio 1.54's
  `mpsc::Receiver::recv`. Using both in `select!` loses nothing.
- **`unit_arg`:** passing a literal `()` as the fake's subscriber doesn't
  trip clippy; passing a call that returns `()` would.
- **Integration timing:** `member_left` arrives after the server notices the
  close. The existing `recv` helper's 5 s timeout covers that; don't add
  sleeps.
- If the borrow checker rejects `self.events` inside the `update` closure,
  check that the bound is `E: RoomEvents + Sync` (the closure must be
  `Send`, so `&E` must be `Send`). Don't clone the port into the closure.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip (no
  follow-ups). About 107k tokens, 19 tool uses, 2 min 50 s.
- **Verification:**
  - **Diff:** compared against `0cd1798` with `git diff HEAD` plus untracked
    files. Only files in "Files to touch" changed, and the rename is
    recorded. No new `#[allow]`/`#[expect]`.
  - **App:** `CreateRoom`, `JoinRoom`, and `LeaveRoom` call the port inside
    the `update` closure in the planned order (join: publish then
    subscribe; leave: unsubscribe then publish; last member: unsubscribe,
    no publish).
  - **Adapter:** `Broadcaster` maps once per publish, `try_send`, and drops
    full or closed subscribers. `run` resolves `select!` to an `Input` value,
    and an event receiver is kept only when the next state is `InRoom`. The
    `room_joined` reply is sent before any queued event, because the reply
    goes out in the same loop pass.
  - **Layers:** no domain types in `protocol`, no business rules in the
    adapter (error mapping only).
- **Checks, re-run by the verifier:** `scripts/check.sh` all pass, 130 tests
  (up from 107). `adapter-ws-server` tests run 5 times: 16/16 each time, no
  flakes. Acceptance checks 1–5 pass. Check 6 (manual `websocat`) was
  skipped because `websocat` isn't installed; integration tests 1–4 cover the
  same scenarios.
- **Deviations found:** none that matter. Reported by the implementer and
  accepted:
  - `decide`'s `AwaitingHello`/`InRoom` arms are or-patterns shared with
    `CreateRoom` (clippy `match_same_arms`).
  - `create_room.rs` clones `code` for `Room::create`.
  - Two tests use `assert_eq!(x, vec![])` rather than `is_empty()`. The
    reason given (a pedantic `assert_is_empty` lint) is doubtful but
    harmless.
- **Notes for next time:** the plan's code sketches for the closures and
  the `select!` loop carried over almost verbatim, and the "risks" notes
  (shared id generator, order inside closures) needed no follow-up. The
  "Skills to load" line and the terse `check.sh` were in use for the first
  time. Cost to compare with: about 107k implementer tokens for roughly
  840 lines changed.
