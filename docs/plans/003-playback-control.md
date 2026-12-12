# Plan 003: Playback control

## Context / why

Members can share a room (plans 001–002) but can't watch anything together
yet. This plan exposes the playback model that `domain` already has
(`PlaybackState::play`/`pause`/`seek`, `Room::select_media`) over the wire:

- The host picks the active media item (`select_media`, host only, per
  Decisions).
- Any member plays, pauses, or seeks.
- Every member, including the one who asked, gets a `playback_changed`
  broadcast with the new state. Positions are not streamed: a `Playing`
  state carries its anchor (see architecture.md, Sync semantics).

Decided with the user:
- **The requester gets `accepted { request_id, revision }` AND the same
  `playback_changed` broadcast as everyone else**, so clients apply every
  state change through one code path. The `accepted` reply always arrives
  before the broadcast (see step 6.4).
- The protocol stays at v1.

Decisions made here (the verifier records them in architecture.md):
1. **`PlaybackIntent` has no `based_on` yet.** Open question 4 (stale
   intents) is still open, and the default is "apply anyway". Add the field
   when that is decided; v1 can still change.
2. **No-op intents succeed without a broadcast.** Examples are play while
   playing, pause while paused, a seek to the current paused position, or
   selecting the item that is already active. The room's revision doesn't
   change (architecture.md: the revision doesn't move for no-ops), the
   reply is `accepted` with the current revision, and nothing is published.
3. **New port `ServerClock`** (`fn now(&self) -> ServerInstant`), sync like
   `IdGenerator`. **Use cases read it inside the `update` closure**, so
   timestamps follow the order intents are applied in.
4. **The production clock is monotonic and counts from process start**
   (`MonotonicClock` in `bin-server`, built on `std::time::Instant`), not
   wall-clock time. Rooms don't outlive the process, clients only ever use
   `server - local` offsets, and wall-clock time can jump under NTP, which
   would move every `Playing` position.
5. **New error codes:** `not_in_room` (a room request before joining),
   `not_host`, and `no_active_media`. Other playback refusals (seek past
   the end, play at the end, unknown media) are `invalid_request` with the
   domain message.

## Skills to load

`domain-modeling`, `ports-and-adapters`, `testing-patterns`,
`wire-protocol`, `rust-idioms`.

## Files to touch (and nothing else)

| Path | Crate / layer | Side |
|---|---|---|
| `crates/domain/src/playback.rs` | domain | shared: new type `PlaybackIntent` |
| `crates/domain/src/room.rs` | domain | shared: `Room::apply`, `RoomError::NoActiveMedia` |
| `crates/app/src/server/ports.rs` | app | server: new port `ServerClock`; new variant `RoomEvent::PlaybackChanged` |
| `crates/app/src/server/select_media.rs` (new) | app | server: use case `SelectMedia` |
| `crates/app/src/server/submit_intent.rs` (new) | app | server: use case `SubmitIntent` |
| `crates/app/src/server/mod.rs` | app | server: the two modules |
| `crates/app/src/testing.rs` | app | fake `ManualClock` |
| `crates/protocol/src/lib.rs` | protocol | messages `select_media`, `play`, `pause`, `seek`, `accepted`, `playback_changed`; codes `not_in_room`, `not_host`, `no_active_media` |
| `crates/adapter-ws-server/src/mapping.rs` | adapter | server |
| `crates/adapter-ws-server/src/connection.rs` | adapter | server |
| `crates/adapter-ws-server/src/lib.rs` | adapter | server: `Handlers` gains two use cases and a clock type parameter |
| `crates/adapter-ws-server/tests/rooms.rs` | adapter | tests |
| `crates/bin-server/src/clock.rs` (new) | bin | `MonotonicClock` |
| `crates/bin-server/src/main.rs` | bin | wiring |

No new dependency edges and no new external crates.

Do NOT modify: `PlaybackState`'s existing methods or `time.rs`, `events.rs`
(the `Broadcaster` is generic over `RoomEvent` already), any
`Cargo.toml`, `scripts/`, `clippy.toml` files, `CLAUDE.md`,
`docs/architecture.md`, `.claude/`, `PROTOCOL_VERSION`.

## Steps

After each crate, run `cargo test -p <crate>` and `cargo clippy -p <crate>
--all-targets`. Doctests on each new public item: success, each `# Errors`
arm, and "state unchanged on error" for `Room::apply`.

### Step 1: domain (shared)

**1.1 `playback.rs`:** add

```rust
/// What a member asks the room's playback to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackIntent {
    Play,
    Pause,
    Seek(Millis),
}
```

**1.2 `room.rs`:** add `#[error("no media is active")] NoActiveMedia` to
`RoomError`, and:

```rust
/// Applies a member's playback intent to the active item at server time
/// `now`. Any member may do this. The revision goes up only if the playback
/// state actually changed; a repeated intent is accepted and changes nothing.
pub fn apply(&mut self, by: MemberId, intent: PlaybackIntent, now: ServerInstant)
    -> Result<(), RoomError>
{
    if !self.is_member(by) {
        return Err(RoomError::NotAMember(by));
    }
    let Some(active) = self.active.as_mut() else {
        return Err(RoomError::NoActiveMedia);
    };
    let mut next = active.playback; // PlaybackState is Copy
    match intent {
        PlaybackIntent::Play => next.play(now)?,
        PlaybackIntent::Pause => next.pause(now),
        PlaybackIntent::Seek(to) => next.seek(to, now)?,
    }
    if next == active.playback {
        return Ok(());
    }
    active.playback = next;
    self.bump(); // `active`'s borrow has ended here (NLL)
    Ok(())
}
```

Error check order: `NotAMember`, then `NoActiveMedia`, then
`Playback(AtEnd | PastEnd)` (via the existing `#[from]`). Doctests:
- a paused-at-0 item, then `Play` at `ServerInstant(1_000)`: `Phase::Playing
  { from: Millis(0), since: ServerInstant(1_000) }`, and the revision is up
  by one.
- `# Errors`: `NotAMember`, `NoActiveMedia`, `Playback(PastEnd { .. })` for
  a seek past the duration, each with the revision and `active()` unchanged.

`#[cfg(test)]` table of no-ops: each leaves the revision unchanged. Cover
`Pause` while paused, `Play` while playing, and `Seek(to)` to the current
paused position. Add one row showing that `Seek` to the same position while
*playing*, at a `now` later than `since`, does change state, because the
anchor moves to `now`.

### Step 2: app, server side

**2.1 `ports.rs`:**

```rust
/// The server's clock, in integer milliseconds. Read it inside
/// `RoomRepository::update` closures, so timestamps follow apply order.
pub trait ServerClock {
    fn now(&self) -> ServerInstant;
}
```

Add forwarding impls for `&P` (`P: ServerClock + Sync`) and `Arc<P>`
(`P: ServerClock + Send + Sync`). Add a `RoomEvent` variant:

```rust
/// The active item or its playback changed; `active` is the new value.
PlaybackChanged { active: Option<ActiveMedia>, revision: Revision },
```

(`domain::room::ActiveMedia` is `Clone + Eq`.)

**2.2 `testing.rs`: `ManualClock`.**

```rust
/// A clock that only moves when told to.
#[derive(Debug, Default)]
pub struct ManualClock { now: AtomicU64 }
impl ManualClock {
    #[must_use] pub fn new(start: ServerInstant) -> Self;
    pub fn set(&self, to: ServerInstant);
    pub fn advance(&self, by: Millis); // saturating
}
impl ServerClock for ManualClock { /* Ordering::SeqCst load */ }
```

**2.3 `submit_intent.rs`:**

```rust
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubmitIntentError {
    #[error(transparent)] Room(#[from] RoomError),
    #[error(transparent)] Repository(#[from] RepositoryError),
}
pub struct SubmitIntent<R, C, E> { rooms: R, clock: C, events: E }
// new(rooms, clock, events); bounds R: RoomRepository + Sync, C: ServerClock + Sync, E: RoomEvents + Sync

/// Returns the room's revision after the intent (unchanged for a no-op).
pub async fn execute(&self, code: &RoomCode, by: MemberId, intent: PlaybackIntent)
    -> Result<Revision, SubmitIntentError>
{
    let outcome = self
        .rooms
        .update(code, |room| {
            let before = room.revision();
            let result = room.apply(by, intent, self.clock.now()).map(|()| {
                if room.revision() != before {
                    self.events.publish(code, &RoomEvent::PlaybackChanged {
                        active: room.active().cloned(),
                        revision: room.revision(),
                    });
                }
                room.revision()
            });
            (result, AfterUpdate::Keep)
        })
        .await?;
    Ok(outcome?)
}
```

Tests, using `InMemoryRooms`, `RecordingEvents`, and `ManualClock`. Build
the room with `CreateRoom` + `JoinRoom`, then select media with
`SelectMedia` (step 2.4):
- doctest: `Play` gives the new revision and one `Delivery` to both members
  with `PlaybackChanged { active: Some(..Playing { from: 0, since: clock
  }..), revision }`.
- `# Errors` doctest: `NoActiveMedia` when nothing is selected.
- `#[cfg(test)]`: a no-op (`Pause` while paused) returns the same revision
  and records no delivery. `NotFound` for an unknown code. `NotAMember`
  for a stranger.

**2.4 `select_media.rs`:** same shape, without the clock.

```rust
pub struct SelectMedia<R, E> { rooms: R, events: E }
pub async fn execute(&self, code: &RoomCode, by: MemberId, fingerprint: Option<MediaFingerprint>)
    -> Result<Revision, SelectMediaError>   // Room / Repository, as above
// closure: before = revision; room.select_media(by, fingerprint.as_ref()); publish
// PlaybackChanged only if the revision moved; return room.revision().
```

Tests: doctest selecting an item (state `Paused { at: 0 }`, one delivery).
`# Errors` doctest: `NotHost` for a non-host member. `#[cfg(test)]`:
re-selecting the active item gives no delivery; `None` clears it with a
delivery whose `active` is `None`.

**2.5 `mod.rs`:** `pub mod select_media; pub mod submit_intent;`.

### Step 3: protocol

```rust
// ClientMessage
SelectMedia { request_id: u64, fingerprint: Option<String> },  // null clears
Play { request_id: u64 },
Pause { request_id: u64 },
Seek { request_id: u64, position_ms: u64 },
// ServerMessage
Accepted { request_id: u64, revision: u64 },
PlaybackChanged { revision: u64, active: Option<ActiveMediaDto> },
// ErrorCode
NotInRoom, NotHost, NoActiveMedia,
```

Fixed-JSON round trips via `assert_wire`:
- `{"type":"select_media","request_id":4,"fingerprint":"sha256:abc"}`
- `{"type":"select_media","request_id":5,"fingerprint":null}`
- `{"type":"play","request_id":6}`, `{"type":"pause","request_id":7}`
- `{"type":"seek","request_id":8,"position_ms":60000}`
- `{"type":"accepted","request_id":6,"revision":4}`
- `{"type":"playback_changed","revision":4,"active":{"fingerprint":"sha256:abc","playback":{"state":"playing","from_ms":0,"since_server_ms":51234}}}`
- `{"type":"playback_changed","revision":5,"active":null}`
- an `error` fixture for each of `"not_in_room"`, `"not_host"`,
  `"no_active_media"` (one test is fine).

### Step 4: adapter-ws-server

**4.1 `mapping.rs`:** extract the snapshot's inline active mapping into
`fn active_to_dto(active: &ActiveMedia) -> ActiveMediaDto`, use it in
`snapshot`, and map `RoomEvent::PlaybackChanged { active, revision }` to
`ServerMessage::PlaybackChanged { revision: revision.0, active:
active.as_ref().map(active_to_dto) }` in `event_message`.

**4.2 `lib.rs`:**

```rust
pub struct Handlers<R, I, C> {
    pub create_room: CreateRoom<R, I, Arc<Broadcaster>>,
    pub join_room: JoinRoom<R, I, Arc<Broadcaster>>,
    pub leave_room: LeaveRoom<R, Arc<Broadcaster>>,
    pub select_media: SelectMedia<R, Arc<Broadcaster>>,
    pub submit_intent: SubmitIntent<R, C, Arc<Broadcaster>>,
}
```

`router`, `ws_handler`, and `connection::run` gain `C: ServerClock + Send +
Sync + 'static`. Helpers that only touch other use cases need no `C` bound
beyond the type parameter.

**4.3 `connection.rs`:**

`decide` arms to add (all four new client messages carry `request_id`):
- `AwaitingHello` + any of them: `hello_required` (extend the existing
  or-pattern).
- `Ready` + any of them: `not_in_room`, "join or create a room first".
- `InRoom { code, member }` + `SelectMedia { request_id, fingerprint }`:
  `Decision::Select { request_id, code: code.clone(), member: *member,
  fingerprint: fingerprint.as_deref() }`.
- `InRoom` + `Play`/`Pause`/`Seek { position_ms }`: `Decision::Intent {
  request_id, code, member, intent }`, with `intent` one of
  `PlaybackIntent::Play`, `Pause`, or `Seek(Millis(*position_ms))`.

`select(...)` and `intent(...)` return the reply `ServerMessage`; `run`
wraps it as `Step::reply(reply, state.clone())`, because these never change
the connection state. `select` parses the fingerprint with
`MediaFingerprint::parse`; a failure gives `invalid_request`. Map results
the same way in both:

| Result | Reply |
|---|---|
| `Ok(revision)` | `Accepted { request_id, revision: revision.0 }` |
| `Room(NotHost(_))` | `not_host` |
| `Room(NoActiveMedia)` | `no_active_media` |
| `Room(UnknownMedia(_) \| Playback(_))` | `invalid_request`, domain message |
| anything else (`NotAMember`, `NotFound`, ...: a connection's member is always in its room) | `tracing::error!` + `internal` |

**4.4 Ordering, already handled, do not change.** The use case publishes
inside `update`, which only enqueues into the requester's channel. `run`
sends the `accepted` reply in the same loop pass, before the next `select!`
drains the channel. So the requester always sees `accepted` before its own
`playback_changed`. Don't send the broadcast to the requester separately.

**4.5 `tests/rooms.rs`:** add `start_with_clock() -> (SocketAddr,
Arc<InMemoryRooms>, Arc<ManualClock>)`, with the clock starting at
`ServerInstant(50_000)`. Make `start()` call it and drop the clock, so
existing tests are unchanged. Add a helper that creates a room as Ana with
`item("sha256:abc", 5_400_000)`, joins Bo, and drains Ana's
`member_joined`. The revision is then 1. New tests:

1. `host_selects_media`: Ana selects `sha256:abc`. Ana gets `Accepted {
   revision: 2 }`, then `PlaybackChanged { revision: 2, active: paused at 0
   }`. Bo gets the same `PlaybackChanged`.
2. `member_plays_pauses_seeks`: after the select, the clock is set to
   51_234 and Bo sends `play`. Bo gets `accepted{3}` then `playing from 0
   since 51234`, and Ana gets the same broadcast. Advance the clock 10_000;
   Ana pauses, giving `paused at 10_000`, revision 4. Bo seeks to 60_000,
   giving `paused at 60_000`, revision 5.
3. `noop_is_accepted_without_broadcast`: paused, Ana pauses again and gets
   `accepted { revision }` with the unchanged revision. Then Ana plays. Bo's
   next message is the `play` broadcast, with revision + 1, which proves no
   broadcast was sent for the no-op. No sleeps.
4. `clear_selection`: Ana selects `null`, and both get `PlaybackChanged {
   active: None }`.
5. `playback_errors`:
   - Bo selects: `not_host`.
   - `play` with nothing selected: `no_active_media`.
   - select `"sha256:zzz"`: `invalid_request`.
   - seek to 5_400_001: `invalid_request`.
   - seek to 5_400_000 then play: the seek is accepted, and the play is
     `invalid_request` (`AtEnd`).
6. `playback_requires_a_room`: after `hello`, `play` gives `not_in_room`;
   before `hello`, `play` gives `hello_required`.

### Step 5: bin-server

**5.1 `clock.rs` (new):**

```rust
/// Milliseconds since the server started: monotonic, so `Playing` anchors
/// never jump with wall-clock adjustments.
pub struct MonotonicClock { start: Instant }
impl MonotonicClock { pub fn new() -> Self { Self { start: Instant::now() } } }
impl ServerClock for MonotonicClock {
    fn now(&self) -> ServerInstant {
        ServerInstant(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }
}
```

Add a `#[cfg(test)]` test that two reads are non-decreasing (no sleep).
`Instant::now` is allowed here, since the clippy ban covers only
`domain`/`app`.

**5.2 `main.rs`:** `mod clock;`. Build `SelectMedia::new(rooms.clone(),
events.clone())` and `SubmitIntent::new(rooms.clone(),
MonotonicClock::new(), events.clone())`, and adjust the existing
`clone`/move order so it compiles.

## Acceptance checks

1. `scripts/check.sh`: all four steps pass.
2. `cargo test -p domain`: the `Room::apply` doctests and the no-op table.
3. `cargo test -p app`: the `SubmitIntent` and `SelectMedia` doctests and
   tests, plus doctests for `ManualClock`.
4. `cargo test -p protocol`: the fixtures from step 3.
5. `cargo test -p adapter-ws-server --test rooms`: the 16 existing and 6 new
   tests pass.
6. `git diff --stat HEAD` plus untracked files: only the files above.

## Out of scope

- `based_on` and stale-intent handling (open question 4).
- `add_media` over the wire, playback rate, a "ready" barrier (open
  question 7), and auto-pausing at the end (by design a state stays
  `Playing`, clamped at the end).
- Time sync (`ServerTime` ping), chat, and anything on the client side.
- Refactoring `PlaybackState` or `Broadcaster`. If `PlaybackState` seems
  to need a change, stop and report.

## Risks / notes for the implementer

- **Read the clock inside the closure** (`self.clock.now()` in `update`'s
  closure), never before `update`. Reading it outside lets two concurrent
  intents be stamped in the opposite order from the one they're applied in.
- **The `Room::apply` borrow:** compare and assign through `active`, then
  call `self.bump()` after the last use of `active`. If the borrow checker
  complains, `active` is being used after `bump`, so reorder rather than
  cloning the room.
- **A seek while playing always changes state** (the anchor `since` moves to
  `now`), so it always broadcasts, even to the same position. That is
  intended.
- **Revision numbers in the integration tests** count every accepted change:
  create 0, join 1, select 2, then one per state-changing intent. Chat
  doesn't count (none here).
- **`Option<String>` fields in serde** deserialize a missing field as `None`
  too. The fixtures use explicit `null`, which is the canonical form.
- **The existing `room_full` test** creates 16 connections. Keep the new
  helper's room separate per test (each test calls `start*()`).

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip (no
  follow-ups). About 127k tokens, 25 tool uses, 3 min 15 s.
- **Verification:**
  - **Diff:** compared against `9aa4b19`. Only files in "Files to touch"
    changed (11 modified, 3 new). No new `#[allow]`/`#[expect]`.
  - **Domain:** `Room::apply` matches the sketch: check order, no-op
    detection by state equality, and `bump` after the last use of `active`.
  - **App:** both use cases read the clock (intents) and publish inside the
    `update` closure, and publish only when the revision moved.
  - **Adapter:** the result mapping matches the plan's table.
  - **Layers:** no domain types in `protocol`. No business rules in the
    adapter (decisions stay in `Room`). Only `ServerInstant` is used; there
    is no client clock yet.
- **Checks, re-run by the verifier:** `scripts/check.sh` all pass, 156 tests
  (up from 130). `adapter-ws-server --test rooms` run 5 times: 22/22 each
  time. Acceptance checks 1–6 pass.
- **Deviations, all accepted:**
  1. `decide` was split into `decide`/`decide_in_room`, and the dispatch
     moved out of `run` into `handle_message`, because clippy
     `too_many_lines` fired. They were restructured rather than allowed,
     and `decide_in_room` still matches every message explicitly, so a new
     message remains a compile error.
  2. A private adapter `RoomOutcomeError` bridges the identical
     `SelectMediaError` and `SubmitIntentError` shapes. Its `Display` is
     written by hand, because the adapter has no `thiserror` and
     `Cargo.toml` was off-limits. Good restraint.
  3. `ManualClock::advance` uses `AtomicU64::try_update`, since the
     toolchain deprecates `fetch_update`.
  4. An extra doctest on `PlaybackIntent`.
- **Notes for next time:** the plan didn't foresee that `decide` would cross
  clippy's 100-line limit. Future plans that add messages should expect
  `decide` to grow and say where to split it. Tokens per line were similar
  to plan 002 (about 127k for a slightly larger diff). The extra glue error
  type suggests the server use-case errors could share one
  `RoomUseCaseError` in `app`; consider it when chat adds a third.
