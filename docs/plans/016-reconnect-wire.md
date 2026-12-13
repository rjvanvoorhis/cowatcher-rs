# Plan 016: Reconnecting, part 2: the wire, and the server holding seats

## Context / why

This is part 2 of 3 (architecture.md, Roadmap item 7). Plan 015 added
everything below the adapters:
- **Domain:** seats with a reconnect token, presence, `disconnect`,
  `rejoin`, `expire`, and `RECONNECT_GRACE`.
- **Server use cases:** `DisconnectMember`, `RejoinRoom`, `ExpireMember`,
  and `CreatedRoom.token`/`JoinedRoom.token`. All are unused so far.

This plan:
- **Puts them on the wire.**
- **Makes the server hold seats:** a dropped connection disconnects, a
  timer expires the seat, an idle connection counts as dropped, and an
  explicit `leave_room` leaves.
- **Teaches the client adapter and `RoomView` about presence.** The client
  still exits on `Disconnected`; automatic rejoining is plan 017.

**Read first:** architecture.md, Decisions: "Reconnecting: a dropped
member keeps their seat" and "Seats are held by links (plan 015)"; Wire
protocol (v1); and skill `wire-protocol`.

**Design settled while planning (do not revisit):**

- **No version bump.** `wire-protocol` says the protocol stays at v1 until
  the server is first deployed, with incompatible changes made in place.
  The server is not deployed (Roadmap 6). Keep `PROTOCOL_VERSION = 1`.
- **Wire shapes** (all `snake_case`, as in the existing enums):
  - **Client to server:**
    - `rejoin_room { request_id, code, member_id, token }`, only when ready
      (not in a room).
    - `leave_room { request_id }`, only when in a room.
  - **Server to client:**
    - `room_created` and `room_joined` gain `reconnect_token: String`. A
      successful rejoin is answered with `room_joined`, the same member id,
      and the same token.
    - `RoomSnapshot` gains `disconnected: Vec<u64>`: the member ids that
      are disconnected, in join order. Presence is not on `MemberDto`,
      because `member_joined` would always say `true`.
    - New broadcasts `member_disconnected { revision, member_id }` and
      `member_reconnected { revision, member_id }`.
    - New reply `left { request_id }` to `leave_room`.
    - New `ErrorCode::CannotRejoin` (`cannot_rejoin`): the seat is gone
      (expired or left) or the token is wrong.
- **What ends a connection, and what that means:**
  - **`leave_room`** runs `LeaveRoom` (unchanged). The reply is `left`, the
    connection goes back to ready, and it drops its event receiver. The
    client closes afterwards.
  - **A close, a socket error, the idle timeout, or the event channel
    ending** (falling behind, or replaced by a rejoin that took over) while
    in a room runs `DisconnectMember(code, member, link)`.
    - On `Disconnect::Disconnected`, spawn the expiry timer: sleep
      `Timing::expiry_delay`, then call `ExpireMember(code, member)`.
    - On `Disconnect::Stale`, do nothing.
- **`Timing`.** `router` takes a `Timing { idle_timeout, expiry_delay }`,
  so tests can shrink both. The defaults:
  - `idle_timeout = 30 s`. That is three of the client's 10 s
    `time_ping`s (`PING_INTERVAL`). Any inbound frame, including WebSocket
    ping and pong, resets it.
  - `expiry_delay = RECONNECT_GRACE + 1 s`. The slack makes sure the
    domain's `now - since >= grace` check is true when the timer fires
    (tokio's timer and the server clock are different clocks). An early
    fire would be `NotDue` and leave the seat held forever.
- **The client in this plan:**
  - It maps the new snapshot field and broadcasts into `RoomView`.
  - It ignores `reconnect_token` for now (plan 017 stores it).
  - It maps `cannot_rejoin` to `RejectReason::Internal` (plan 017 adds a
    variant).
  - Its `leave()` sends `leave_room` before closing, so quitting leaves at
    once instead of holding the seat and pausing the room.
  - It never sends `rejoin_room` yet.

## Skills to load

`wire-protocol`, `domain-modeling`, `ports-and-adapters`,
`testing-patterns`, `rust-idioms`

## Files to touch (and nothing else)

- `crates/protocol/src/lib.rs`: protocol (shared).
- `crates/domain/src/view.rs`: domain (client's view). Presence in
  `RoomViewParts`, `RoomView`, and `RoomUpdate`.
- `crates/adapter-ws-server/src/{lib.rs,connection.rs,mapping.rs,events.rs}`
  and `tests/rooms.rs`: adapter, server.
- `crates/adapter-ws-client/src/{lib.rs,connection.rs,mapping.rs}` and
  `tests/gateway.rs`: adapter, client.
- `crates/bin-server/src/main.rs`: composition root, server.
- `crates/bin-e2e/tests/two_clients.rs`: wiring only (the new `Handlers`
  fields and `Timing`).
- **Construction sites of `RoomViewParts`** that must gain
  `disconnected: vec![]`: `crates/app/src/client/session.rs`,
  `crates/app/src/client/session/tests.rs`,
  `crates/bin-client/src/event_loop.rs`, and any other site the compiler
  points to. These need that field only, nothing else.
- `docs/architecture.md`: the sections in step 7.

**New protocol messages:** `rejoin_room`, `leave_room`,
`member_disconnected`, `member_reconnected`, `left`, the error code
`cannot_rejoin`, and the new fields listed above. No new port, dependency
edge, or external crate. Do not change `app` beyond the `RoomViewParts`
sites: no new `RejectReason`, no `SessionGateway` change, and no
`ClientSession` behavior change.

**Must NOT be modified:** `domain::room`, the `app::server` use cases,
`adapter-player-mpv`, `adapter-fingerprint`, every `Cargo.toml`, and
`Cargo.lock`.

## Steps

### 1. `protocol` (shared)

1. **`ClientMessage`** gains:

   ```rust
   RejoinRoom { request_id: u64, code: String, member_id: u64, token: String },
   LeaveRoom { request_id: u64 },
   ```

2. **`ServerMessage`:**
   - `RoomCreated` and `RoomJoined` gain `reconnect_token: String`, after
     `room`.
   - New variants:

     ```rust
     MemberDisconnected { revision: u64, member_id: u64 },
     MemberReconnected { revision: u64, member_id: u64 },
     Left { request_id: u64 },
     ```

3. `RoomSnapshot` gains `disconnected: Vec<u64>`, after `members`.
4. `ErrorCode` gains `CannotRejoin`.
5. **Doc comments:**
   - Say when each new message is valid.
   - `reconnect_token`: "secret; send it back in `rejoin_room`; never log
     it".
   - `room_joined`: it also answers a successful `rejoin_room`.
6. **Tests:** a fixed-JSON `assert_wire` fixture for each new variant and
   each changed one (`room_created`, `room_joined` and the snapshot helper
   with the new fields), plus `cannot_rejoin`. Update the existing fixtures
   that the new fields change.

### 2. `domain::view` (client's view, shared crate)

- `RoomViewParts` gains `pub disconnected: Vec<MemberId>` ("members whose
  connection is down, in join order").
- `RoomView` stores `disconnected: Vec<MemberId>`. `new` returns
  `ViewError::NotAMember(id)` for the first listed id that isn't a member,
  checked after the `me`/`host` checks.
- `RoomUpdate` gains `MemberDisconnected { member: MemberId, revision }`
  and `MemberReconnected { member: MemberId, revision }`. `revision()`
  covers them.
- In `apply`, keeping the validate-then-mutate shape:
  - `MemberDisconnected`: `NotAMember` if not a member, otherwise add the
    member to `disconnected` if it isn't there already.
  - `MemberReconnected`: `NotAMember` if not a member, otherwise remove the
    member from `disconnected`.
  - `MemberLeft`: also removes the leaver from `disconnected`.
- Accessors:
  - `pub fn disconnected(&self) -> &[MemberId]`.
  - `pub fn is_connected(&self, id: MemberId) -> bool`: a member not in
    `disconnected`; `false` for non-members.
- **Tests:**
  - Doctests on `is_connected`, and on `apply` with a disconnect then a
    reconnect.
  - `#[cfg(test)]` cases:
    - `new` with an unknown disconnected id gives `NotAMember`.
    - A disconnect of a non-member gives `NotAMember`, with the revision
      unchanged.
    - `MemberLeft` of a disconnected member clears it.
  - Add `disconnected: vec![]` to every existing `RoomViewParts { .. }`
    (the compiler lists them).

### 3. `adapter-ws-server` (server)

1. **`lib.rs`:**
   - `Handlers` gains:

     ```rust
     pub disconnect_member: DisconnectMember<R, C, Arc<Broadcaster>>,
     pub rejoin_room: RejoinRoom<R, Arc<Broadcaster>>,
     pub expire_member: ExpireMember<R, C, Arc<Broadcaster>>,
     ```

   - Add the public timing type:

     ```rust
     /// Connection and seat timing. `Default` is production.
     #[derive(Debug, Clone, Copy, PartialEq, Eq)]
     pub struct Timing {
         /// No inbound frame for this long: the connection is treated as dropped.
         pub idle_timeout: Duration,
         /// After a drop, when to try expiring the seat. Must be at least `RECONNECT_GRACE`.
         pub expiry_delay: Duration,
     }
     ```

     `Default` gives `idle_timeout: 30 s` and
     `expiry_delay: Duration::from_millis(RECONNECT_GRACE.0) + Duration::from_secs(1)`.
     Name the 30 s `IDLE_TIMEOUT` (`pub const`, with a doc comment
     explaining the three pings).
   - `router(handlers, passphrase, timing: Timing)`. `Shared` stores
     `timing`.
2. **`mapping.rs`:**
   - `event_message` returns `ServerMessage` again, not `Option`. Remove
     the plan 015 `None` arm and map `MemberDisconnected`/`MemberReconnected`
     to the new messages.
   - `snapshot` fills `disconnected` with the ids of members whose
     `room.presence(id)` is `Some(Presence::Disconnected { .. })`, in join
     order.
3. **`events.rs`:** undo plan 015's `let Some(message) = ... else`, and the
   `.unwrap()`s in its tests.
4. **`connection.rs`:**
   - **`decide_ready`:**
     - `RejoinRoom` gives a new `Decision::Rejoin { request_id, code: &str, member_id: u64, token: &str }`.
     - `LeaveRoom` gives `not_in_room` (in the same arm as the other
       in-room-only requests).
   - **`decide_in_room`:**
     - `RejoinRoom` gives `already_in_room` (in the create/join arm).
     - `LeaveRoom` gives a new `Decision::Leave { request_id, code, member }`.
   - **`decide_awaiting_hello`:** both new messages give `hello_required`
     (add them to the existing arm).
   - **`rejoin(...)`**, modeled on `join`:
     - Parse with `RoomCode::parse` and `ReconnectToken::parse`. A parse
       failure gives `invalid_request`.
     - Call `rejoin_room.execute(RejoinRoomRequest { code, member: MemberId(member_id), token }, link, tx)`.
     - `Ok(room)` gives a `RoomJoined` reply with
       `reconnect_token: <the request's token>.as_str()` and the snapshot,
       and the next state is `InRoom`. Install the receiver the way `Join`
       does.
     - `Err(Repository(NotFound))` gives `room_not_found`.
     - `Err(Room(NotAMember(_) | WrongToken(_)))` gives `cannot_rejoin`
       (message: "that seat is gone or the token is wrong").
     - Anything else gives `internal` and is logged.
   - **`Decision::Leave`:**
     - Run `leave_room.execute(&code, member)`.
     - `Ok(departure)`: log `room {code} closed` on `LastMember`, reply
       `Left { request_id }`, set the next state to `Ready`, and set
       `*events = None`.
     - `Err(e)`: log at warn, reply `internal`, and stay `InRoom`.
   - **`create`/`join`:** put `reconnect_token: created.token.as_str().to_owned()`
     (or `joined.token`) in the reply.
   - **`run`:**
     - Track `let mut last_inbound = tokio::time::Instant::now();`.
     - Add a `select!` branch
       `() = tokio::time::sleep_until(last_inbound + shared.timing.idle_timeout) => break`,
       logged at info as "idle; dropping".
     - Set `last_inbound = Instant::now()` on every `Input::Frame(Some(Ok(_)))`.
     - Rename the `Input::Event(None)` log to "event channel closed (fell
       behind, or a rejoin took over); closing".
   - **The end of `run`** replaces `LeaveRoom`:

     ```rust
     if let ConnState::InRoom { code, member } = state {
         match shared.handlers.disconnect_member.execute(&code, member, link).await {
             Ok(Disconnect::Disconnected { .. }) => {
                 tracing::info!("member {member} dropped from room {code}; holding the seat");
                 let shared = Arc::clone(&shared);
                 tokio::spawn(async move {
                     tokio::time::sleep(shared.timing.expiry_delay).await;
                     match shared.handlers.expire_member.execute(&code, member).await {
                         Ok(Expiry::Removed(Departure::LastMember)) => tracing::info!("room {code} closed"),
                         Ok(Expiry::Removed(_)) => tracing::info!("member {member} did not come back to room {code}"),
                         Ok(Expiry::NotDue) => {}
                         // The member left, or the room closed, in the meantime.
                         Err(e) => tracing::debug!("expiring member {member} in room {code}: {e}"),
                     }
                 });
             }
             Ok(Disconnect::Stale) => {}
             Err(e) => tracing::warn!("disconnecting member {member} from room {code} failed: {e}"),
         }
     }
     ```

   - Never log a token.
5. **`tests/rooms.rs`:**
   - `start_with` takes a `Timing` and builds the three new handlers. Keep
     `start`, `start_with_clock` and `start_protected` with
     `Timing::default()`. Add `start_timed(timing) -> (addr, rooms, clock)`.
   - Fix every `RoomSnapshot`/`RoomCreated`/`RoomJoined` literal: tokens
     are `token-1`, `token-2`, and so on in creation order (from
     `SequentialIds`), and `disconnected: vec![]`.
   - **Change the existing "leave by closing" tests to send `leave_room`:**
     - `closing_deletes_the_room` becomes `leaving_deletes_the_room`
       (expect `Left`, then the room is gone).
     - `host_leaving_passes_host` and `member_leaving_is_broadcast`: the
       leaver sends `leave_room` and gets `Left`. The others' assertions
       stay the same.
   - **New tests.** Member ids, tokens and revisions follow from
     `SequentialIds`. Compute them; don't guess.
     - `leave_room_outside_a_room_is_not_in_room`.
     - `rejoin_inside_a_room_is_already_in_room`.
     - **`a_dropped_member_is_held_and_announced`:** Bo closes. Ana gets
       `member_disconnected { revision: 2, member_id: 2 }`, and
       `rooms.len() == 1`.
     - **`a_drop_while_playing_pauses_the_room`:**
       1. Ana creates the room with an item, selects it and plays.
       2. Bo joins.
       3. Advance the `ManualClock` by 5 000.
       4. Bo closes. Ana gets `member_disconnected`, then
          `playback_changed` with `Paused { at_ms: 5000 }` at the next
          revision.
     - **`rejoin_restores_the_seat`:**
       1. Bo closes, and Ana sees `member_disconnected`.
       2. A new connection sends hello, then
          `rejoin_room { code, member_id: 2, token: "token-2" }`.
       3. It gets `room_joined` with `member_id` 2,
          `reconnect_token: "token-2"` and `disconnected: []`.
       4. Ana gets `member_reconnected { revision: 3, member_id: 2 }`.
     - **`rejoin_with_a_wrong_token_is_refused`:** this gives
       `cannot_rejoin`. Rejoining a room that doesn't exist gives
       `room_not_found`, and a malformed code gives `invalid_request`.
     - **`rejoin_takes_over_a_live_seat`:**
       1. While Bo's first connection is still open, a second connection
          rejoins as Bo and gets `room_joined`.
       2. Bo's first connection is closed by the server (`expect_closed`).
       3. Ana receives nothing within 300 ms: no disconnect, because the
          old link's disconnect is stale.
     - **`an_expired_member_leaves`:**
       1. Use `start_timed(Timing { expiry_delay: 300 ms, ..Default })`.
       2. Bo closes, and Ana gets `member_disconnected`.
       3. Then call `clock.advance(Millis(120_000))`.
       4. Ana gets `member_left { revision: 3, member_id: 2, host: 1 }`.
     - **`an_idle_connection_is_closed`:** use
       `start_timed(Timing { idle_timeout: 300 ms, ..Default })`, send
       hello, then say nothing. Expect `expect_closed` within the helper's
       wait.

### 4. `adapter-ws-client` (client)

1. **`mapping.rs`:**
   - `view_parts` fills `disconnected` from `room.disconnected` (as
     `MemberId`s).
   - In `reject_reason`, `ErrorCode::CannotRejoin` maps to
     `RejectReason::Internal`, with the comment `// plan 017 gives
     rejoining its own reason`.
   - Add `Outgoing::Leave`, which maps to `ClientMessage::LeaveRoom { request_id }`.
2. **`connection.rs`, `Wire::inbound`:**
   - Destructure `RoomCreated`/`RoomJoined` with `reconnect_token: _`, and
     add the comment `// stored by plan 017`.
   - `MemberDisconnected`/`MemberReconnected` map to
     `ServerEvent::Update(RoomUpdate::MemberDisconnected/MemberReconnected { member: MemberId(member_id), revision })`.
   - `Left { .. }` returns `Ok(None)`. It only answers our own
     `leave_room`, which is sent while the connection is closing.
3. **`connection.rs`, `run`:** on `Command::Leave(done)`, first
   `send(&mut socket, &wire.outbound(Outgoing::Leave, None))`, ignoring a
   failed send, then `break End::Quiet(Some(done))` as now. `close` already
   drains the incoming frames (including `left`) until the server closes.
4. **`lib.rs`:** update the `leave` doc: it sends `leave_room` (the server
   frees the seat at once), then closes.
5. **`tests/gateway.rs`:**
   - Update the `RoomSnapshot`/`RoomCreated`/`RoomJoined` literals.
   - New tests:
     - **A snapshot with `disconnected: [2]`** gives
       `RoomViewParts.disconnected == [MemberId(2)]`.
     - **`member_disconnected` and `member_reconnected`** become the
       matching `ServerEvent::Update`s, in wire order.
     - **`leave` sends `leave_room` before closing:** the scripted server
       `recv`s `ClientMessage::LeaveRoom { .. }`, then sees the close.

### 5. Composition roots

- `bin-server/src/main.rs`: construct the three new use cases. They take
  `rooms`, `clock` and `events` clones like their neighbours;
  `RejoinRoom::new(rooms, events)` takes no clock. Then call
  `router(handlers, passphrase, Timing::default())`. Watch the
  `.clone()`/move order: the last use of each `Arc` moves it.
- `bin-e2e/tests/two_clients.rs`: the same wiring in its start helper, with
  `Timing::default()`. The test's assertions should pass unchanged:
  `session.leave()` now sends `leave_room`, so the `member_left` at
  revision 5 still arrives and the room is still deleted.

### 6. Run the checks

`bash scripts/check.sh`. This is Windows with Git Bash; use timeouts of
about 3 to 4 minutes.

### 7. `docs/architecture.md`

- **Wire protocol (v1):** document the new messages, fields and error
  code. Change "When the connection closes, its member leaves the room" to:
  - `leave_room` leaves.
  - A close, an error, the idle timeout, or the event channel ending
    disconnects the member, who keeps their seat for the grace period.
  - The idle timeout is 30 s without an inbound frame.

  Add "Incompatible changes are made in place until the server is first
  deployed (plan 016 added reconnecting without a version bump)."
- **Domain model, RoomView paragraph:** presence (`disconnected`,
  `is_connected`), and the two new `RoomUpdate` variants.
- **Behaviors table, Server/Rooms row:** remove "(called when a connection
  drops)" from `LeaveRoom` (it is now called by `leave_room`), and remove
  "(the last three are wired in plan 016)".
- **Crate layout:** in the `adapter-ws-server` row, add the reconnecting
  wiring and `Timing`. In the `adapter-ws-client` row, add "`leave` sends
  `leave_room`".
- **Decisions:**
  - In "Seats are held by links", drop the bullet about `event_message`
    dropping events.
  - Add a bullet **"The server holds a dropped seat with a timer"** (plan
    016). It covers:
    - What ends a connection.
    - The expiry timer, `RECONNECT_GRACE` + 1 s, and why the slack.
    - The idle timeout of 30 s, which is three pings.
    - `Timing` existing for tests.
    - A rejoin that took over closing the old connection through its
      replaced event channel.
- **The "No dead-link timeout in the client adapter yet" decision:** add
  "The server side has one since plan 016 (30 s idle); the client's comes
  with plan 017."
- **Roadmap item 7:** mark plan 016 [done].

## Acceptance checks

- `bash scripts/check.sh` passes all four steps.
- `cargo test -p protocol` has a fixture for every new or changed message.
- `cargo test -p adapter-ws-server --test rooms` runs the new tests listed
  in step 3.5, and the three rewritten leave tests, all passing.
- `cargo test -p adapter-ws-client --test gateway` runs the three new
  tests.
- `cargo test -p bin-e2e` passes unchanged in its assertions.
- `git diff --stat` touches only the files in "Files to touch".
  `domain/src/room.rs` and `app/src/server/` are unchanged.
- `grep -rn "token" crates/adapter-ws-server/src | grep -i "tracing"` finds
  no token being logged.

## Out of scope

- The client rejoining: `SessionGateway::rejoin_room`, storing the token,
  `RejectReason::CannotRejoin`, `ClientSession` resync, the reconnect loop
  in `bin-client`, the client's dead-link timeout, and user-facing notices
  for disconnects (plan 017).
- A `PROTOCOL_VERSION` bump.
- WebSocket ping frames from the server, and a configurable grace.
- Open questions 4, 7 and 10.

## Risks / notes for the implementer

- **`sleep_until` in `select!` with a moving deadline:** compute
  `last_inbound + idle_timeout` fresh each loop iteration. The `select!` is
  rebuilt every iteration, so this is natural. Don't hold one pinned
  `Sleep` across iterations unless you `reset` it.
- **`tokio::spawn` needs `'static`:** move clones of `code`, `member` and
  `Arc<Shared>` into the task. `run` already has `shared: Arc<Shared<..>>`.
  `R`, `I` and `C` are already `'static` there.
- **The took-over test depends on the `Broadcaster` replacing the old
  sender** on `subscribe` (`HashMap::insert`). The old connection's
  `Input::Event(None)` then ends it, and its `DisconnectMember` is
  `Stale`. If Ana *does* get a `member_disconnected` in that test, the link
  plumbing is wrong. Check that each connection's `link` reaches
  create/join/rejoin, rather than changing the test.
- **The expiry test** must advance the `ManualClock` *after* Ana sees
  `member_disconnected` (the disconnect has run) and before the 300 ms
  timer fires. If it's flaky, raise `expiry_delay` to 1 s. Do not make the
  domain's comparison looser.
- **Existing tests that assert exact snapshots** will fail on the new
  fields first. Fix those literals. A changed *behavior* in an existing
  test, other than the three leave tests in step 3.5, means stop and
  report.
- **e2e:** if `bin-e2e` now sees a `member_disconnected` instead of
  `member_left`, the client's `leave` isn't sending `leave_room` before the
  close. Fix that, not the test.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 164k
  tokens, 43 tool uses, about 20 minutes.
- **Verification (Opus):** read the server's `rejoin`, `leave`,
  `drop_member` and `run`; the client's `Command::Leave`; and
  `RoomView::apply`'s presence arms, against the plan.
  - A leave drops the event receiver. A rejoin installs one. A drop
    disconnects and spawns the expiry timer. A stale disconnect is silent.
    The idle deadline resets on every inbound frame. The client sends
    `leave_room` before closing. No token is logged.
  - There is no new `#[allow]` or `#[expect]`.
  - Nothing outside "Files to touch" changed.
- **Deviations, accepted:**
  - `Decision::Reply(Box<Step>)` (clippy `large_enum_variant`).
  - `leave()` and `drop_member()` were extracted (clippy
    `too_many_lines`).
  - The existing `leave_closes_quietly` client test now reads the
    `leave_room` frame first. That follows from the planned change.
  - `CannotRejoin` shares the `Internal` arm (clippy `match_same_arms`).
  - One extra server test (`leave_room_before_hello_needs_hello`).
  - The `leave` doc went on the impl method.
- **Checks (re-run here):**
  - `scripts/check.sh` passes 4/4, with 378 tests.
  - `cargo test -p adapter-ws-server --test rooms` was run 3 times in a
    row, 45/45 each time, so the timer tests are stable.
