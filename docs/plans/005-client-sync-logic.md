# Plan 005: Client sync logic (pure domain)

## Context / why

The server side is complete (plans 001–004). The client is next. Its hard
parts are pure decisions, so they go into `domain` first, test-first,
before any adapter exists (CLAUDE.md working agreement; architecture.md,
Sync semantics):

1. **Drift correction:** given the room's playback state, the clock offset,
   the local time, and what the player reports, what (if anything) to tell
   the player.
2. **Echo suppression:** commands sent to the player make it emit pause,
   resume, and seek events of its own. Those must not go back to the server
   as intents, or two clients ping-pong forever.
3. **Client room view:** the client's copy of the room, built from a
   snapshot and advanced by broadcasts in revision order.

Users and constraints (architecture.md, Users and deployment): two people,
round trips of about 150–300 ms to New Zealand, and the player is mpv. None
of that leaks into `domain`. The player appears only as an abstract
`PlayerStatus`, `PlayerCommand`, and `PlayerEvent`.

Design decisions (the verifier records them in architecture.md):

- **A `Correction` is "seek, then set pause", each optional:** `{ seek:
  Option<Millis>, pause: Option<bool> }`, not a single-action enum. The
  room playing while the player is paused and behind needs both.
- **The drift tolerance while playing is `PLAYING_TOLERANCE` (300 ms) plus
  the clock offset's uncertainty.** We can't tell drift apart from clock
  error smaller than that uncertainty, and over the NZ link it is about
  75–150 ms, giving 375–450 ms in practice. While paused, positions don't
  depend on clocks, so the tolerance is a flat `PAUSED_TOLERANCE` (100 ms,
  about two frames, because an exact seek lands on a frame boundary). A
  drift exactly at the tolerance is *not* corrected; one millisecond more
  is.
- **No correction while the player is seeking** (`PlayerStatus.seeking`):
  its position is meaningless until the seek completes.
- **Echoes are matched against expected commands within `ECHO_WINDOW`
  (3,000 ms of local time).** A seek echo matches if it lands within
  `SEEK_ECHO_TOLERANCE` (250 ms) of the commanded position. A matched
  expectation is used up, and expired ones are dropped.
- **The room view relies on contiguous revisions.** Every server revision
  bump that clients can observe is broadcast as exactly one event, so an
  update at `revision + 1` applies, one at `revision` or older is stale and
  ignored, and one further ahead is a `Gap` error for the caller to resync
  on. (True today: `admit`, `remove_member`, `select_media`, and `apply`
  each bump once and each publishes. `add_media` also bumps, but isn't
  exposed over the wire yet.)

## Skills to load

`domain-modeling`, `testing-patterns`, `rust-idioms`.

## Files to touch (and nothing else)

All in `domain` (shared, pure):

| Path | Change |
|---|---|
| `crates/domain/src/time.rs` | add `Millis::abs_diff` |
| `crates/domain/src/room.rs` | add `ActiveMedia::new` (nothing else in this file) |
| `crates/domain/src/drift.rs` (new) | `PlayerStatus`, `Correction`, `correction`, tolerances |
| `crates/domain/src/echo.rs` (new) | `PlayerCommand`, `PlayerEvent`, `EchoFilter`, `Origin`, echo constants |
| `crates/domain/src/view.rs` (new) | `RoomView`, `RoomViewParts`, `RoomUpdate`, `Applied`, `ViewError` |
| `crates/domain/src/lib.rs` | `pub mod drift; pub mod echo; pub mod view;` |

No new port, protocol message, dependency edge, or external crate.

Do NOT modify: `PlaybackState`, `Room`'s existing methods, `clock.rs`,
anything outside `crates/domain/`, `CLAUDE.md`, `docs/architecture.md`, or
`.claude/`.

## Steps

Run `cargo test -p domain` and `cargo clippy -p domain --all-targets` after
each module. Doctests first on each public item: success, each `# Errors`
arm, and "state unchanged on error" for the mutators (`RoomView::apply`).
Table-driven `#[cfg(test)]` cases for thresholds, with the boundary rows
(at, one below, one above) named.

### Step 1: small additions

**`time.rs`:**
```rust
impl Millis {
    /// The distance between two positions, whichever is larger.
    #[must_use] pub const fn abs_diff(self, other: Millis) -> Millis { Millis(self.0.abs_diff(other.0)) }
}
```

**`room.rs`:**
```rust
impl ActiveMedia {
    /// An active item as a client learns it from the server. `Room` never
    /// accepts one from outside, so its own invariant is unaffected.
    #[must_use] pub fn new(fingerprint: MediaFingerprint, playback: PlaybackState) -> Self;
}
```

### Step 2: `drift.rs`

```rust
/// Seek tolerance while playing, on top of the clock offset's uncertainty.
pub const PLAYING_TOLERANCE: Millis = Millis(300);
/// Seek tolerance while paused (positions don't depend on clocks then).
pub const PAUSED_TOLERANCE: Millis = Millis(100);

/// What the local player reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerStatus { pub position: Millis, pub paused: bool, pub seeking: bool }

/// What to tell the player: seek first (if any), then set pause (if any).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correction { pub seek: Option<Millis>, pub pause: Option<bool> }

impl Correction {
    pub const NONE: Correction = Correction { seek: None, pause: None };
    #[must_use] pub fn is_none(&self) -> bool;
    /// The commands in the order to send them: the seek, then pause/resume.
    pub fn commands(&self) -> impl Iterator<Item = PlayerCommand>; // PlayerCommand from echo.rs
}

/// What to do so the player matches the room's state.
#[must_use]
pub fn correction(target: &PlaybackState, offset: &ClockOffset, now: LocalInstant, player: PlayerStatus) -> Correction {
    if player.seeking { return Correction::NONE; }
    let expected = target.position_at(offset.to_server(now));
    let room_paused = matches!(target.phase(), Phase::Paused { .. });
    let tolerance = if room_paused {
        PAUSED_TOLERANCE
    } else {
        PLAYING_TOLERANCE.saturating_add(offset.uncertainty())
    };
    Correction {
        seek: (player.position.abs_diff(expected) > tolerance).then_some(expected),
        pause: (player.paused != room_paused).then_some(room_paused),
    }
}
```

All clock conversion goes through `ClockOffset::to_server`. Never add a
`LocalInstant` to a `ServerInstant` by hand.

Doctest: room playing `{ from: 0, since: ServerInstant(50_000) }` with
duration 5_400_000 (`PlaybackState::playing`), offset
from the sample `(1_000, 50_120, 1_200)` (offset 49_020, uncertainty 100),
`now = LocalInstant(10_980)`. Server time is then 60_000 and the expected
position is 10_000. The player is playing at 10_000, so the result is
`Correction::NONE`.

`#[cfg(test)]` table: build each row from a target, a player status, and
an expected `Correction`. Use the same offset as the doctest unless the row
says otherwise. Expected position is 10_000.

| Row | Room | Player | Expect |
|---|---|---|---|
| in sync, playing | playing | playing @ 10_000 | NONE |
| playing, drift at tolerance (400) | playing | playing @ 10_400 | NONE |
| playing, drift one over (401) | playing | playing @ 10_401 | seek 10_000 |
| playing, drift behind, one over | playing | playing @ 9_599 | seek 10_000 |
| zero uncertainty uses 300 | playing, offset from a zero-rtt sample | playing @ expected + 301 | seek |
| paused, at tolerance (100) | paused @ 10_000 | paused @ 10_100 | NONE |
| paused, one over | paused @ 10_000 | paused @ 10_101 | seek 10_000 |
| room paused, player playing, in place | paused @ 10_000 | playing @ 10_050 | pause: Some(true) only |
| room playing, player paused and behind | playing | paused @ 2_000 | seek 10_000 and pause: Some(false) |
| seeking suppresses everything | playing | seeking, paused @ 0 | NONE |
| clamped at end | playing `{ from: 0, since: 49_000 }`, duration 10_000 (unclamped would be 11_000) | playing @ 10_000 | NONE (expected clamps to 10_000) |

Plus a test that `commands()` yields `Seek` before `Pause`/`Resume`, and
nothing for `NONE`.

### Step 3: `echo.rs`

```rust
/// How long a command's echo is waited for, in local time.
pub const ECHO_WINDOW: Millis = Millis(3_000);
/// How far a seek echo may land from the commanded position.
pub const SEEK_ECHO_TOLERANCE: Millis = Millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerCommand { Seek(Millis), Pause, Resume }

/// Something the player reports happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerEvent { Paused, Resumed, Seeked { to: Millis } }

impl PlayerEvent {
    /// The intent a genuine user action asks the room for.
    #[must_use] pub fn intent(self) -> PlaybackIntent; // Paused->Pause, Resumed->Play, Seeked{to}->Seek(to)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin { Echo, User }

/// Remembers commands sent to the player and recognizes their echoes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EchoFilter { expected: Vec<(PlayerCommand, LocalInstant)> }

impl EchoFilter {
    #[must_use] pub fn new() -> Self;
    /// Records that `command` was sent at `at`.
    pub fn expect(&mut self, command: PlayerCommand, at: LocalInstant);
    /// Whether `event`, seen at `at`, is the echo of an expected command.
    /// A matching expectation is used up.
    pub fn classify(&mut self, event: PlayerEvent, at: LocalInstant) -> Origin;
    /// How many expectations are still pending (for tests and diagnostics).
    #[must_use] pub fn pending(&self) -> usize;
}
```

Both `expect` and `classify` first drop expectations where
`at.saturating_since(sent) > ECHO_WINDOW` (exactly at the window is kept).
`classify` then removes the *first* matching expectation and returns
`Echo`, or returns `User`:
- `Paused` matches `Pause`; `Resumed` matches `Resume`.
- `Seeked { to }` matches `Seek(target)` when `to.abs_diff(target) <=
  SEEK_ECHO_TOLERANCE`.

Doctest: expect `Seek(60_000)` at 1_000, then `Seeked { to: 60_040 }` at
1_300 is `Echo` and `pending() == 0`. A later identical event is `User`.

`#[cfg(test)]` table:

| Row | Expected | Event | Expect |
|---|---|---|---|
| pause echo | Pause @ 0 | Paused @ 100 | Echo |
| resume echo | Resume @ 0 | Resumed @ 100 | Echo |
| kind mismatch | Pause @ 0 | Resumed @ 100 | User; still pending |
| user with nothing expected | (none) | Paused @ 100 | User |
| at window | Pause @ 0 | Paused @ 3_000 | Echo |
| one past window | Pause @ 0 | Paused @ 3_001 | User; pending 0 (expired) |
| seek within tolerance | Seek(60_000) | Seeked 60_250 | Echo |
| seek one over | Seek(60_000) | Seeked 60_251 | User |
| seek below, at tolerance | Seek(60_000) | Seeked 59_750 | Echo |
| two seeks, consumes first match | Seek(10_000), Seek(20_000) | Seeked 20_000 | Echo; Seek(10_000) still pending |

And `PlayerEvent::intent` for each variant.

### Step 4: `view.rs`

```rust
/// What a client builds its view from (mapped from the server's snapshot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomViewParts {
    pub code: RoomCode, pub me: MemberId, pub host: MemberId, pub revision: Revision,
    pub members: Vec<Member>, pub media: Vec<MediaItem>, pub active: Option<ActiveMedia>,
}

/// A change the server broadcast, carrying the revision it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomUpdate {
    MemberJoined { member: Member, revision: Revision },
    MemberLeft { member: MemberId, host: MemberId, revision: Revision },
    PlaybackChanged { active: Option<ActiveMedia>, revision: Revision },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied { Applied, Stale }

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ViewError {
    #[error("member {0} is not in the room")] NotAMember(MemberId),
    #[error("member {0} is already in the room")] AlreadyMember(MemberId),
    #[error("media {0} is not in the room")] UnknownMedia(MediaFingerprint),
    #[error("expected revision {expected}, got {got}")] Gap { expected: Revision, got: Revision },
}

/// The client's copy of a room. Fields private; read through accessors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomView { /* the same fields as RoomViewParts */ }

impl RoomView {
    /// Checks: `me` and `host` are members (`NotAMember`), and an active
    /// item's fingerprint is one of `media` (`UnknownMedia`).
    pub fn new(parts: RoomViewParts) -> Result<RoomView, ViewError>;
    /// Applies `update` if it is the next revision; `Stale` (unchanged) if it
    /// is not newer; `Gap` if revisions were skipped. On error, unchanged.
    pub fn apply(&mut self, update: RoomUpdate) -> Result<Applied, ViewError>;
    // accessors: code, me, host, revision, members, media, active, is_host (me == host)
}
```

`apply` rules, in order:
1. If `revision <= self.revision`, return `Ok(Stale)` and change nothing.
2. If `revision != self.revision + 1`, return `Err(Gap { expected:
   self.revision + 1, got })`.
3. Validate, then mutate. Everything is checked before any field changes:
   - `MemberJoined`: `AlreadyMember` if present, else push it (join order).
   - `MemberLeft`: `NotAMember` if absent, else remove it. Then
     `NotAMember(host)` if the new host isn't a remaining member (check
     this before removing anything), else set the host.
   - `PlaybackChanged`: `UnknownMedia` if `Some(active)` names an
     unlisted fingerprint, else replace `active`.
4. Set `self.revision = revision` and return `Ok(Applied)`.

Doctest: build from parts (Ana, the host, as `me`), apply
`MemberJoined(Bo, rev 1)`, and get `Applied` with two members. Applying the
same update again is `Stale`.

`# Errors` doctests: `new` with `me` not a member gives `NotAMember`;
`apply` with rev 3 on a rev-1 view gives `Gap { expected: Revision(2),
got: Revision(3) }`, with the view unchanged.

`#[cfg(test)]`:
- `MemberLeft` passes the host.
- `MemberLeft` for an unknown member: error, unchanged.
- `MemberLeft` naming a non-member host: error, unchanged.
- `PlaybackChanged` with an unknown fingerprint: error, unchanged.
- `PlaybackChanged(None)` clears.
- `new` with an active item not in `media`: `UnknownMedia`.

## Acceptance checks

1. `scripts/check.sh`: all four steps pass.
2. `cargo test -p domain`: the new doctests and the three tables pass, with
   every named boundary row present.
3. `git status --short`: only files in `crates/domain/` (3 modified, 3 new).
4. `grep -n 'ServerInstant(' crates/domain/src/drift.rs`: only in tests and
   doctests, never in `correction`'s body (conversions go through
   `ClockOffset`).

## Out of scope

- Anything in `app`, `protocol`, the adapters, or a `bin-*` crate. This
  includes mapping `protocol` DTOs into `RoomViewParts`/`RoomUpdate` (the
  future `adapter-ws-client` does that).
- Playback-rate nudging; how often drift is checked; how many clock samples
  to keep; chat in the view (chat isn't on the wire yet).
- Resyncing after a `Gap` (a later client use case).

## Risks / notes for the implementer

- **The boundary semantics are the contract:** at the tolerance means no
  seek, and one over means a seek. Exactly `ECHO_WINDOW` old still counts.
  The tables pin these; don't "fix" them to `>=`.
- **`ClockOffset` construction in tests:** build it from a `TimeSample`
  through `ClockOffset::from_sample`. There is no other public constructor,
  and none should be added.
- **`Correction::commands` returns an iterator:** `self.seek.map(Seek)
  .into_iter().chain(self.pause.map(|p| if p { Pause } else { Resume }))`
  works; `Correction` is `Copy`, so take `self` by value or copy the fields.
- **`RoomView::apply` must not mutate before validating.** The
  `MemberLeft` host check is where this goes wrong: check the new host
  against the members *minus the leaver*, before removing anyone.
- **Use `Revision(self.revision.0 + 1)`** with `checked_add` or
  `saturating_add`. A `u64` revision won't overflow, but pedantic clippy
  and the no-panics rule want the arithmetic explicit.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip (no
  follow-ups). About 83k tokens, 12 tool uses, 1 min 45 s.
- **Verification:**
  - **Diff:** compared against `ff548c9`. Only `crates/domain/src` changed
    (3 modified, 3 new). No new `#[allow]`/`#[expect]`.
  - **`room.rs` and `time.rs`:** contain only `ActiveMedia::new` and
    `Millis::abs_diff`.
  - **`correction`:** matches the sketch. The clock converts only through
    `ClockOffset::to_server`; acceptance check 4's grep found
    `ServerInstant(` only in doctests and tests.
  - **`EchoFilter`:** `retain(<= ECHO_WINDOW)` keeps a command exactly at
    the window, and the first match is used up.
  - **`RoomView::apply`:** validates before changing anything, in every arm.
  - **Tables:** every named boundary row in the plan is present in the
    drift and echo tables.
- **Checks, re-run by the verifier:** `scripts/check.sh` all pass, 198 tests
  (up from 173). Acceptance checks 1–4 pass.
- **Deviations, all accepted:**
  1. The drift table was split into three tests: clippy
     `too_many_lines` (124/100) fired, and the plan forbids `#[allow]`.
  2. `MemberLeft` naming the leaver as the new host is rejected. This
     follows from the plan's "check the new host against the members minus
     the leaver" and closes a real hole.
  3. An extra doctest on `ActiveMedia::new`.
- **Notes for next time:** the cheapest run so far (83k tokens, 12 tool
  uses). Pure domain plans with exact tables carry over almost mechanically.
  Even test functions hit `too_many_lines`: a plan with a big table should
  say to group rows into several test functions.
