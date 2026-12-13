# Plan 015: Reconnecting, part 1: seats, presence, and the server use cases

## Context / why

The link to New Zealand drops now and then. Today a dropped connection
counts as a leave: the server runs `LeaveRoom` when the socket closes
(`adapter-ws-server/src/connection.rs`, the end of `run`), and the client
exits. The user has decided how reconnecting works. See architecture.md,
Decisions, "Reconnecting: a dropped member keeps their seat":

- A reconnect token proves identity.
- The grace period is 2 minutes.
- The room auto-pauses when a member drops while it is playing.
- Others see who is disconnected.
- An explicit `leave_room` message is a deliberate leave.

This is part 1 of 3 (Roadmap item 7):
- **015 (this plan):** `domain` and the `app::server` use cases. Pure, and
  tested with fakes.
- **016:** protocol v2 on both sides, plus the server adapter's real wiring
  (disconnect on drop, the expiry timer, `rejoin_room`, `leave_room`, an
  idle timeout).
- **017:** the client rejoins automatically.

**After this plan, server behavior is unchanged.** The adapter still runs
`LeaveRoom` on close, and nothing on the wire changes. The adapter only
changes enough to compile.

**Design settled while planning (do not revisit):**

- **Links.** A member's seat is held by one *link*, meaning one
  connection, identified by `LinkId(u64)`.
  - The ws-server adapter mints one per connection, from a counter.
  - `disconnect` only acts if the given link still holds the seat.
  - Why it matters: a client can notice a dead link and rejoin *before* the
    server notices. The rejoin moves the seat to the new link ("took
    over"). When the old connection finally closes, its `disconnect` is
    stale and must not touch the new link.
  - Link ids come from the caller, like `now`. Domain and use cases never
    mint them.
- **The token stays the same for the whole membership.** A rejoin does not
  rotate it. It is compared with plain `==`: it is a per-member random
  value behind the server passphrase, so a timing attack isn't practical.
  Its `Debug` output is redacted so it never reaches logs.
- **Presence changes bump the revision.** A disconnect and a reconnect are
  visible changes to membership, so clients order them by revision like
  any other change.
- **The auto-pause is a second change with its own revision.** When the
  room was playing, `disconnect` bumps once for the presence change and once
  more for the pause. The use case then publishes `MemberDisconnected`
  followed by `PlaybackChanged`. A deliberate leave (`remove_member`) never
  pauses.
- **A rejoin over a link that is still connected ("took over") bumps
  nothing and publishes nothing.** Others saw no change. Only the
  subscription moves.
- **Expiry is due when `now.saturating_since(since) >= RECONNECT_GRACE`**
  (120 000 ms). At exactly the grace it is due. Once due, expiry *is*
  `remove_member`: the same host handover, and `LastMember` leaves the room
  unchanged so the caller deletes it.
- **A disconnected member can be host.** Admission counts disconnected
  seats toward `MAX_MEMBERS`.

## Skills to load

`domain-modeling`, `ports-and-adapters`, `testing-patterns`, `rust-idioms`

## Files to touch (and nothing else)

- `crates/domain/src/ids.rs`: domain (shared). Add `ReconnectToken`,
  `TokenError` and `LinkId`.
- `crates/domain/src/room.rs`: domain (shared). Seats, presence,
  `disconnect`/`rejoin`/`expire`, and `RECONNECT_GRACE`.
- `crates/app/src/server/ports.rs`: app, server. Add
  `IdGenerator::reconnect_token` and two `RoomEvent` variants.
- `crates/app/src/server/create_room.rs`, `join_room.rs`: app, server. Take
  a `LinkId`, mint and return the token.
- `crates/app/src/server/disconnect_member.rs`, `rejoin_room.rs`,
  `expire_member.rs`: app, server. **New** use cases.
- `crates/app/src/server/mod.rs`: declare the three modules.
- `crates/app/src/testing.rs`: `SequentialIds::reconnect_token`.
- **Any other `crates/app/src/server/*.rs`** only where a test or doctest
  calls `CreateRoom`/`JoinRoom` and must pass the new `LinkId` argument.
- `crates/adapter-ws-server/src/connection.rs`, `mapping.rs`, `events.rs`:
  adapter, server. Only what step 6 says.
- `crates/bin-server/src/ids.rs`: composition root, server. Add
  `reconnect_token`.
- `docs/architecture.md`: the sections listed in step 8.

**New port method:** `IdGenerator::reconnect_token`. **New `RoomEvent`
variants:** `MemberDisconnected`, `MemberReconnected`. No new port, no
dependency edge, no external crate.

**Must NOT be modified:** `protocol` (wire changes are plan 016), the
`adapter-ws-server` integration tests in `tests/`, `adapter-ws-client`,
`bin-client`, `bin-e2e`, `domain::view`, every `Cargo.toml`, and
`Cargo.lock`. Do not wire the three new use cases into `Handlers` or the
connection loop. That is plan 016.

## Steps

### 1. `domain::ids` (shared)

1. **`LinkId(pub u64)`**: one connection's hold on a seat. Copy
   `MemberId`'s derives and `Display`, and give it a doc comment saying the
   adapter mints one per connection. Add a doctest like `MemberId`'s.
2. **`ReconnectToken(String)`**, private field. Model it on
   `MediaFingerprint::parse` (media.rs):
   - `pub const MAX_CHARS: usize = 64;`
   - `parse` trims, then checks in this order: empty gives
     `TokenError::Empty`; a non-`is_ascii_graphic` char gives
     `TokenError::InvalidChar(char)`; more than `MAX_CHARS` gives
     `TokenError::TooLong { len, max }`.
   - Add `as_str()`.
   - Derive `Clone, PartialEq, Eq, Hash`, but **not** `Debug`. Write `Debug`
     by hand so it prints `ReconnectToken(..)`. No `Display`.
   - Doctests: a success; each error; and
     `assert_eq!(format!("{token:?}"), "ReconnectToken(..)")`.
   - The doc comment says tokens are minted by the server's `IdGenerator`
     and compared, never generated, here.
3. **`TokenError`**: a `thiserror` enum, `Debug, Clone, PartialEq, Eq`,
   with messages in the style of `MediaError`.

### 2. `domain::room` (shared)

1. **Storage.** Replace `members: Vec<Member>` with `seats: Vec<Seat>`, kept
   in join order:

   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   struct Seat {
       member: Member,
       token: ReconnectToken,
       link: Link,
   }

   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   enum Link {
       Connected(LinkId),
       Disconnected { since: ServerInstant },
   }
   ```

   Update the `Room` invariants doc: "...the host is a member (connected or
   not)...".
2. **Public types:**

   ```rust
   /// How long a dropped member keeps their seat (user decision): long enough
   /// for Wi-Fi and router hiccups; a laptop that slept for an hour starts fresh.
   pub const RECONNECT_GRACE: Millis = Millis(120_000);

   /// Whether a member's connection is up.
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum Presence {
       Connected,
       Disconnected { since: ServerInstant },
   }

   /// What `disconnect` did.
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum Disconnect {
       /// `link` no longer holds the seat (a newer link took it over, or it
       /// already dropped). Nothing changed.
       Stale,
       /// The member is now disconnected, at `revision`. `paused` is the
       /// revision of the auto-pause, if the room was playing.
       Disconnected { revision: Revision, paused: Option<Revision> },
   }

   /// What `rejoin` did.
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum Rejoin {
       /// The member was disconnected and is connected again, at `revision`.
       Reconnected { revision: Revision },
       /// The member's seat was still connected; `link` now holds it instead.
       /// Nothing others can see changed (no revision bump).
       TookOver,
   }

   /// What `expire` did.
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum Expiry {
       /// Connected, or disconnected for less than `RECONNECT_GRACE`. Nothing changed.
       NotDue,
       /// The grace ran out and the member was removed, exactly as by `remove_member`.
       Removed(Departure),
   }
   ```

   Add `RoomError::WrongToken(MemberId)` with the message
   `"wrong reconnect token for member {0}"`.
3. **Changed signatures.** The host and admitted members start
   `Connected(link)`.
   - `create(code, host: Member, token: ReconnectToken, link: LinkId, media)`.
     The error behavior is unchanged.
   - `admit(&mut self, member: Member, token: ReconnectToken, link: LinkId)`.
     Same errors, same order.
   - `members(&self) -> impl ExactSizeIterator<Item = &Member> + '_`.
     It returns members in join order. Callers that did `.members().iter()`
     drop the `.iter()`, and `.len()` keeps working.
   - `member`, `is_member`, `post_chat` and `remove_member` keep their
     signatures and behavior, now over `seats`. `remove_member` works the
     same for connected and disconnected members.
4. **New methods.** Each leaves the room unchanged on error. Errors are
   checked in the order listed.
   - `presence(&self, id) -> Option<Presence>`: `None` for a non-member.
   - `disconnect(&mut self, id, link, now: ServerInstant) -> Result<Disconnect, RoomError>`.
     - `NotAMember`.
     - If the seat is `Connected(l)` with `l == link`:
       1. Set it to `Disconnected { since: now }` and `bump()`.
       2. Record `revision`.
       3. If `active` is `Some` and its playback phase is `Phase::Playing`,
          call `playback.pause(now)` (pause doesn't fail), `bump()`, and set
          `paused = Some(self.revision)`.
       4. Return `Disconnected { revision, paused }`.
     - Otherwise (another link, or already disconnected) return `Stale`.
   - `rejoin(&mut self, id, token: &ReconnectToken, link) -> Result<Rejoin, RoomError>`.
     - `NotAMember`, then `WrongToken(id)` if `token != seat.token`.
     - Disconnected: set it to `Connected(link)`, `bump()`, and return
       `Reconnected { revision }`.
     - Connected: set it to `Connected(link)`, and return `TookOver` with no
       bump.
   - `expire(&mut self, id, now) -> Result<Expiry, RoomError>`.
     - `NotAMember`.
     - Connected gives `NotDue`.
     - `Disconnected { since }` with
       `now.saturating_since(since) < RECONNECT_GRACE` gives `NotDue`.
     - Otherwise `Ok(Expiry::Removed(self.remove_member(id)?))`.
5. **Tests.**
   - Doctests on each new method: success, plus each `# Errors` case with
     the revision unchanged.
   - `disconnect`'s doctest shows the auto-pause: a room playing from
     `Millis(0)` since `ServerInstant(10_000)`, disconnected at
     `ServerInstant(25_000)`, ends `Paused { at: Millis(15_000) }`, with
     `paused == Some(revision + 1)`.
   - Add `#[cfg(test)]` cases:
     - **Stale disconnect:** after `rejoin` took over with link 2, a
       `disconnect` with link 1 is `Stale`. The seat stays
       `Presence::Connected` and the revision is unchanged.
     - **Not playing:** disconnecting while paused, or with no active item,
       gives `paused: None` and exactly one bump.
     - **Expiry boundary:** disconnect at `ServerInstant(10_000)`;
       `expire` at `129_999` is `NotDue`, and at `130_000` it is
       `Removed(Departure::Left)` or `HostPassed`, as appropriate.
     - **Expiring the host** passes the host to the longest-present
       remaining member, even if that member is disconnected too.
     - **The last member expiring** is `Removed(Departure::LastMember)`,
       and the room is unchanged.
     - **Reconnect after disconnect** bumps by one, and the presence is
       `Connected`.
     - **A disconnected member still counts** toward `MAX_MEMBERS`.
   - Update every existing `create`/`admit` call (about 30 in `room.rs`) to
     pass a token and a link. Use `ReconnectToken::parse("t1")?` (or
     `.unwrap()` in `#[cfg(test)]`) and `LinkId(1)`. In `#[cfg(test)]`, a
     small `fn token(s: &str) -> ReconnectToken` helper is fine.

### 3. `app::server::ports` (server)

- `IdGenerator::reconnect_token(&self) -> ReconnectToken`. Add the doc line
  "A fresh random token; unguessable in production". Add the forwarding
  impls for `&P` and `Arc<P>`.
- `RoomEvent` gains:

  ```rust
  /// A member's connection dropped; they keep their seat for `RECONNECT_GRACE`.
  MemberDisconnected { member: MemberId, revision: Revision },
  /// A disconnected member is back.
  MemberReconnected { member: MemberId, revision: Revision },
  ```

  Update the `RoomEvent` doc comment that lists the variants.

### 4. `app::server` use cases (server)

**`create_room.rs` and `join_room.rs`:**
- `execute(&self, request, link: LinkId, subscriber)`. The link goes
  *before* the subscriber.
- Mint `let token = self.ids.reconnect_token();` once, with the member id,
  before the code-retry loop in `CreateRoom`.
- Pass `token.clone()` and `link` to `Room::create`/`admit`.
- `CreatedRoom` and `JoinedRoom` gain `pub token: ReconnectToken`.
- Update every caller in `app` (doctests and tests) to pass `LinkId(1)`, or
  a distinct link per member where a test has several.

**New `disconnect_member.rs`:** `DisconnectMember<R, C, E>`, with
`new(rooms, clock, events)`, following `SubmitIntent`'s shape (the clock is
read inside the `update` closure).

```rust
pub async fn execute(&self, code: &RoomCode, member: MemberId, link: LinkId)
    -> Result<Disconnect, DisconnectMemberError>
// inside update:
match room.disconnect(member, link, self.clock.now()) {
    Ok(Disconnect::Disconnected { revision, paused }) => {
        self.events.unsubscribe(code, member);
        self.events.publish(code, &RoomEvent::MemberDisconnected { member, revision });
        if let Some(revision) = paused {
            self.events.publish(code, &RoomEvent::PlaybackChanged {
                active: room.active().cloned(), revision });
        }
        (Ok(..), AfterUpdate::Keep)
    }
    Ok(Disconnect::Stale) => (Ok(Disconnect::Stale), AfterUpdate::Keep), // the newer link stays subscribed
    Err(e) => (Err(e), AfterUpdate::Keep),
}
```

`DisconnectMemberError { Room(RoomError), Repository(RepositoryError) }`,
in the same style as `LeaveRoomError`.

**New `rejoin_room.rs`:** `RejoinRoom<R, E>`, with `new(rooms, events)`.

```rust
pub struct RejoinRoomRequest { pub code: RoomCode, pub member: MemberId, pub token: ReconnectToken }
pub async fn execute(&self, request: RejoinRoomRequest, link: LinkId, subscriber: E::Subscriber)
    -> Result<Room, RejoinRoomError>   // the room after the rejoin (the snapshot to send)
// inside update:
match room.rejoin(member, &token, link) {
    Ok(Rejoin::Reconnected { revision }) => {
        // Publish first: the rejoiner must not receive its own reconnect (as in JoinRoom).
        self.events.publish(code, &RoomEvent::MemberReconnected { member, revision });
        self.events.subscribe(code, member, subscriber);
    }
    Ok(Rejoin::TookOver) => self.events.subscribe(code, member, subscriber), // replaces the old link's
    Err(e) => return (Err(e), AfterUpdate::Keep),
}
(Ok(room.clone()), AfterUpdate::Keep)
```

`RejoinRoomError { Room, Repository }`. `subscriber` is moved into exactly
one branch. Restructure as needed to satisfy the borrow checker, but keep
the publish-then-subscribe order.

**New `expire_member.rs`:** `ExpireMember<R, C, E>`, with
`new(rooms, clock, events)`.

```rust
pub async fn execute(&self, code: &RoomCode, member: MemberId) -> Result<Expiry, ExpireMemberError>
// inside update, with now = self.clock.now():
match room.expire(member, now) {
    Ok(Expiry::NotDue) => (Ok(Expiry::NotDue), AfterUpdate::Keep),
    Ok(Expiry::Removed(Departure::LastMember)) => {
        self.events.unsubscribe(code, member);
        (Ok(..), AfterUpdate::Delete)
    }
    Ok(Expiry::Removed(departure)) => {
        self.events.unsubscribe(code, member);
        self.events.publish(code, &RoomEvent::MemberLeft {
            member, host: room.host(), revision: room.revision() });
        (Ok(..), AfterUpdate::Keep)
    }
    Err(e) => (Err(e), AfterUpdate::Keep),
}
```

`ExpireMemberError { Room, Repository }`. The adapter (plan 016) calls this
when a timer fires after the grace. Calling it early is harmless
(`NotDue`).

**Tests:** for each new use case, a doctest of the main path (see
`LeaveRoom`'s doctest for the setup style), using `ManualClock`,
`RecordingEvents`, `InMemoryRooms` and `SequentialIds`. Then `#[cfg(test)]`
cases asserting `events.deliveries()` and `events.subscribers(code)`
exactly:
- `DisconnectMember`:
  - While playing: two deliveries, `MemberDisconnected` at r+1 and
    `PlaybackChanged` (paused) at r+2, sent only to the *other* members.
  - While paused: one delivery.
  - Stale: no deliveries, and the subscribers are unchanged.
  - Unknown room: `Repository(NotFound)`.
- `RejoinRoom`:
  - Reconnected: one `MemberReconnected` delivery that excludes the
    rejoiner, who is subscribed afterwards.
  - Took over: no deliveries.
  - Wrong token: `Room(WrongToken)`, with nothing subscribed or published.
- `ExpireMember`:
  - With the clock advanced by `RECONNECT_GRACE` minus 1: `NotDue`, no
    deliveries.
  - At `RECONNECT_GRACE`: `Removed`, one `MemberLeft`.
  - The last member expiring deletes the room (`rooms.is_empty()`).

### 5. `app::testing` and `bin-server` (server)

- `SequentialIds`: add a `tokens: AtomicU64` field. `reconnect_token()`
  returns `token-1`, `token-2`, and so on, built with
  `ReconnectToken::parse(&format!("token-{n}"))`. A counter string always
  parses; use `#[expect(clippy::expect_used, reason = "token-<n> is always
  a valid token")]` on the method. Extend its doctest with
  `ids.reconnect_token().as_str() == "token-1"`.
- `bin-server/src/ids.rs`: `reconnect_token()` returns 32 characters drawn
  with `rand::rng().random_range` from a local
  `const TOKEN_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";`
  (about 190 bits), then `ReconnectToken::parse`. Use the same `#[expect]`
  pattern with a reason. Add a unit test: 100 tokens all parse, have 32
  chars, and are pairwise distinct (collect into a `HashSet`).

### 6. `adapter-ws-server` (server): compile only, no behavior change

- `connection.rs`:
  - Add `static NEXT_LINK: AtomicU64 = AtomicU64::new(0);`.
  - At the top of `run`, add
    `let link = LinkId(NEXT_LINK.fetch_add(1, Ordering::Relaxed) + 1);`.
  - Thread `link` through `handle_message` into `create`/`join`, which pass
    it to `execute(request, link, tx)`.
  - Ignore the returned `token` for now. Destructure with `..` or leave the
    field unused; do not log it.
  - The rest of the state machine, and `LeaveRoom` on close, stay as they
    are.
- `mapping.rs`: `event_message` returns `Option<ServerMessage>`. The four
  existing variants are `Some(...)`. `MemberDisconnected` and
  `MemberReconnected` return `None`, with the comment
  `// not on the wire until protocol v2 (plan 016); nothing publishes it yet`.
- `events.rs`: `Broadcaster::publish` starts with
  `let Some(message) = event_message(event) else { return };`. Update any
  unit test there that calls `event_message`.
- `room.members().iter().map(...)` in `mapping.rs` becomes
  `room.members().map(...)`.

### 7. Run the checks

`bash scripts/check.sh`. Test counts go up. On this machine it is Windows
and Git Bash, so use long timeouts (about 3 minutes).

### 8. `docs/architecture.md`

- **Domain model:**
  - **Ids:** add `LinkId(u64)` (one connection's hold on a seat; the
    adapter mints them) and `ReconnectToken` (opaque, visible ASCII, at
    most 64 characters, `Debug` redacted, minted by `IdGenerator`).
  - **Room:** members are now seats (member, token, link), and presence is
    `Connected | Disconnected { since }`.
  - Add `disconnect`/`rejoin`/`expire` with their outcomes, plus
    `RECONNECT_GRACE`, presence bumping the revision, and the auto-pause's
    second revision.
  - Update the `create`/`admit` signatures in the text.
- **Behaviors table, Server/Rooms row:** add `DisconnectMember` [done],
  `RejoinRoom` [done], `ExpireMember` [done] (wired in plan 016).
- **Ports:** `IdGenerator` gains `reconnect_token()`. The `RoomEvent` list
  gains `MemberDisconnected { member, revision }` and
  `MemberReconnected { member, revision }`.
- **Crate layout, `app` row:** add the three use cases.
- **Decisions,** after the reconnecting bullet, add one bullet, "**Seats are
  held by links** (plan 015)". It covers:
  - Why `LinkId` exists: the took-over case, and a stale disconnect being
    a no-op.
  - Link ids come from the caller, like `now`.
  - The token is fixed for the membership and compared with `==`.
  - A took-over rejoin publishes nothing.
  - Until plan 016, `event_message` drops the two new events (nothing
    publishes them yet).
- **Roadmap item 7:** mark plan 015 [done].

## Acceptance checks

- `bash scripts/check.sh` passes all four steps.
- `cargo test -p domain room` includes the boundary cases: expiry at
  119 999 ms after the drop is `NotDue`, and at 120 000 ms it is `Removed`.
- `cargo test -p domain --doc ids` covers the `ReconnectToken` `Debug`
  redaction.
- `cargo test -p app` includes the delivery and subscriber assertions from
  step 4.
- `git diff --stat` touches only the files in "Files to touch". In
  particular, nothing in `protocol`, `adapter-ws-client`, `bin-client`,
  `bin-e2e`, or the `adapter-ws-server/tests/` directory.
- `cargo test -p adapter-ws-server` passes unchanged. The wire behavior is
  the same.

## Out of scope

- Every protocol change: `rejoin_room`, `leave_room`, the token in replies,
  presence in snapshots and broadcasts, and the version bump. All of that is
  plan 016.
- Calling `DisconnectMember`/`RejoinRoom`/`ExpireMember` from the adapter,
  timers, and the idle timeout (plan 016).
- `RoomView` presence and anything client-side (plans 016 and 017).
- Rotating tokens, constant-time token comparison, and configurable grace.
- Open questions 4, 7 and 10.

## Risks / notes for the implementer

- **`members()` becoming an iterator** breaks a few call sites. Fix them as
  step 2.3 says. Do not keep a parallel `Vec<Member>` to avoid the change.
- **The `subscriber` move in `RejoinRoom`:** the closure is `FnOnce`, so
  moving `subscriber` into one `match` arm is fine. If the borrow checker
  complains about `room` borrowed while publishing, read `room.revision()`
  into a local first, as `JoinRoom` does.
- **`#[expect(clippy::expect_used, reason = ...)]` is allowed only** on the
  two `reconnect_token` impls (step 5). No `#[allow]` anywhere.
- **Do not add `Debug` via derive** to `ReconnectToken`, or anything that
  prints the token string. `Seat` derives `Debug`, which uses the redacted
  impl. That is intended.
- **Revision arithmetic in tests:** read the revision before the action and
  assert `Revision(before.0 + 1)` or `+ 2`. Don't hard-code absolute
  revisions where setup changes them.
- **If an existing test in `app` or `adapter-ws-server` fails because the
  domain changed behavior** (rather than a signature), stop and report it.
  This plan should change no existing behavior.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 183k
  tokens, 41 tool uses, about 19 minutes.
- **Verification (Opus):** read the domain methods, the three new use
  cases, the adapter and id-generator diffs, and the architecture.md
  changes against the plan.
  - Everything matches: the link check makes a stale disconnect a no-op;
    the auto-pause gives a second revision; the expiry boundary is `>=`
    grace; publish happens before subscribe on a reconnect; a took-over
    rejoin is silent.
  - The only `#[expect]`s are the two the plan allowed. There is no
    `#[allow]`.
  - Nothing outside "Files to touch" changed.
- **Deviations, accepted:**
  - `#[must_use]` was dropped on `Room::members()` (`double_must_use` on
    the `impl Iterator` return).
  - `post_chat` looks up the seat directly (a disjoint borrow with
    `chat`).
  - Doctests in the other use cases write `domain::ids::LinkId` in full.
  - `ExpireMember` reads the clock just before `update` rather than inside
    it. This is harmless with a monotonic clock, so it was not sent back.
- **Checks (re-run here):** `scripts/check.sh` passes 4/4, with 358 tests
  (up from 323).
