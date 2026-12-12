# Plan 004: Time sync

## Context / why

A `Playing` state is an anchor `{ from, since: ServerInstant }` (plan 003).
To compute the current position, a client must know the server's clock,
which differs from its own. architecture.md, Sync semantics ("Clock offset")
says each client estimates `server - local` from NTP-style pings, keeping the
lowest-round-trip samples. This plan builds both ends that don't need the
client to exist yet:

- **Server:** answer a ping with the server clock (`ServerTime`, and the
  `time_ping` / `time_pong` messages).
- **Domain (shared):** `LocalInstant`, `TimeSample`, and `ClockOffset` with
  its pure estimate. The client's `EstimateClockOffset` use case will call
  these once `app::client` and a `SessionGateway` port exist.

Decisions made here (the verifier records them in architecture.md):
1. **The pong echoes the client's send time** (`client_sent_ms`), so a
   client needs no per-ping bookkeeping beyond `request_id`. The server
   stamps once: processing is instant at this scale, so NTP's separate
   receive and transmit stamps would carry the same value.
2. **Pings are allowed from `Ready` on**, not only in a room, so a client
   can estimate its offset before joining. Before `hello` they get
   `hello_required`, like every other request.
3. **`ClockOffset::estimate` uses the single sample with the lowest round
   trip** (Cristian's algorithm). On a tie it uses the later sample in the
   slice. The offset is the server stamp minus the midpoint of send and
   receive, and the uncertainty is half the round trip, rounded up. Averaging
   several samples adds nothing until there is measured jitter to smooth.
4. **The offset is a signed `i64` of milliseconds**, because the server's
   process-relative clock is usually far *behind* a client's monotonic
   clock. Conversions saturate at 0 and `u64::MAX` instead of failing.
5. **`ServerTime` is a use case over `ServerClock`**, even though it is one
   line, so the adapter never reads a clock directly. The clock instance must
   be shared with `SubmitIntent`; see Risks.

## Skills to load

`domain-modeling`, `ports-and-adapters`, `testing-patterns`,
`wire-protocol`, `rust-idioms`.

## Files to touch (and nothing else)

| Path | Crate / layer | Side |
|---|---|---|
| `crates/domain/src/time.rs` | domain | shared: new type `LocalInstant` |
| `crates/domain/src/clock.rs` (new) | domain | shared: `TimeSample`, `ClockOffset`, `ClockError` |
| `crates/domain/src/lib.rs` | domain | `pub mod clock;` |
| `crates/app/src/server/server_time.rs` (new) | app | server: use case `ServerTime` |
| `crates/app/src/server/mod.rs` | app | server: `pub mod server_time;` |
| `crates/protocol/src/lib.rs` | protocol | messages `time_ping`, `time_pong` |
| `crates/adapter-ws-server/src/connection.rs` | adapter | server |
| `crates/adapter-ws-server/src/lib.rs` | adapter | server: `Handlers` gains `server_time` |
| `crates/adapter-ws-server/tests/rooms.rs` | adapter | tests |
| `crates/bin-server/src/main.rs` | bin | wiring with a shared clock |

No new port (`ServerClock` exists), no new error code, no new dependency
edge, and no new external crate.

Do NOT modify: `Millis`, `ServerInstant`, `playback.rs`, `room.rs`,
`ports.rs`, `testing.rs`, `events.rs`, `mapping.rs`,
`bin-server/src/clock.rs`, any `Cargo.toml`, `scripts/`, the `clippy.toml`
files, `CLAUDE.md`, `docs/architecture.md`, `.claude/`, and
`PROTOCOL_VERSION`.

## Steps

After each crate, run `cargo test -p <crate>` and `cargo clippy -p <crate>
--all-targets`.

### Step 1: domain (shared)

**1.1 `time.rs`:** add `LocalInstant` beside `ServerInstant`, with the same
derives, a doc comment ("a reading of this client's monotonic clock, in
ms"), and

```rust
impl LocalInstant {
    /// Time elapsed from `earlier` to `self`; zero if `earlier` is later.
    #[must_use]
    pub const fn saturating_since(self, earlier: LocalInstant) -> Millis;
}
```

Add a doctest, plus a `compile_fail` doctest proving the two clocks don't
mix: `let _ = LocalInstant(1) == ServerInstant(1);`.

**1.2 `clock.rs` (new module `domain::clock`):**

```rust
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ClockError {
    #[error("reply received at {}ms, before the ping was sent at {}ms", .received.0, .sent.0)]
    ReceivedBeforeSent { sent: LocalInstant, received: LocalInstant },
}

/// One ping/pong: local send time, the server's stamp, local receive time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSample { sent: LocalInstant, server: ServerInstant, received: LocalInstant }
impl TimeSample {
    /// `ReceivedBeforeSent` if `received < sent`.
    pub fn new(sent: LocalInstant, server: ServerInstant, received: LocalInstant)
        -> Result<Self, ClockError>;
    #[must_use] pub fn round_trip(&self) -> Millis;   // received - sent
}

/// Estimated `server - local` offset, and how far off it may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockOffset { offset_ms: i64, uncertainty: Millis }
impl ClockOffset {
    #[must_use] pub fn from_sample(sample: &TimeSample) -> ClockOffset;
    /// The lowest-round-trip sample's offset; on a tie the later one; `None` if empty.
    #[must_use] pub fn estimate(samples: &[TimeSample]) -> Option<ClockOffset>;
    #[must_use] pub fn offset_ms(&self) -> i64;
    #[must_use] pub fn uncertainty(&self) -> Millis;
    /// Saturates at 0 and u64::MAX.
    #[must_use] pub fn to_server(&self, local: LocalInstant) -> ServerInstant;
    #[must_use] pub fn to_local(&self, server: ServerInstant) -> LocalInstant;
}
```

The math, done in `i128` so no step can overflow:

```
rtt         = received - sent                    (u64; >= 0 by construction)
midpoint    = sent + rtt / 2                      (floor; never overflows)
offset_ms   = clamp_i64(server - midpoint)        (i128 subtraction)
uncertainty = Millis(rtt - rtt / 2)               (half, rounded up)
to_server   = clamp_u64(local + offset_ms)        (i128)
to_local    = clamp_u64(server - offset_ms)       (i128)
```

Write two private helpers, `fn clamp_i64(x: i128) -> i64` and `fn
clamp_u64(x: i128) -> u64`. Use `x.clamp(min, max)` and then `try_from`,
with a fallback that can't happen after the clamp and a comment saying so.
Don't use `as` casts; pedantic flags truncating ones.

`estimate`: `samples.iter().rev().min_by_key(|s| s.round_trip())
.map(ClockOffset::from_sample)`. `min_by_key` returns the *first* of equal
minimums, and iterating in reverse makes that the later sample, which is
the tie rule.

Doctests (exact values, use these):
- `TimeSample::new(LocalInstant(1_000), ServerInstant(50_120),
  LocalInstant(1_200))`: round trip `Millis(200)`, `offset_ms() == 49_020`,
  `uncertainty() == Millis(100)`,
  `to_server(LocalInstant(1_100)) == ServerInstant(50_120)`, and
  `to_local(ServerInstant(50_120)) == LocalInstant(1_100)`.
- `# Errors` on `TimeSample::new`: sent 1_200, received 1_000 gives
  `ReceivedBeforeSent`.
- `estimate`: `&[]` gives `None`.
- `compile_fail`: building `ClockOffset { .. }` directly, since its fields
  are private.

`#[cfg(test)]` table (one named row each):

| Case | Sample(s) as (sent, server, received) | Expect |
|---|---|---|
| odd round trip | (1_000, 5_000, 1_201) | offset 3_900 (midpoint 1_100), uncertainty 101 |
| zero round trip | (7, 100, 7) | offset 93, uncertainty 0 |
| server behind | (10_000, 500, 10_000) | offset -9_500; `to_server(LocalInstant(0)) == ServerInstant(0)` (saturates) |
| picks lowest rtt | rtt 300, 80, 120 | the 80 sample's offset |
| tie: later wins | two samples with rtt 50, offsets 10 then 20 | offset 20 |
| huge values | (0, `u64::MAX`, 0) | offset `i64::MAX` (clamped); `to_server(LocalInstant(u64::MAX)) == ServerInstant(u64::MAX)` |

**1.3 `lib.rs`:** `pub mod clock;`.

### Step 2: app, server side (`server_time.rs`)

```rust
/// Answers time-sync pings with the server clock.
pub struct ServerTime<C> { clock: C }
impl<C: ServerClock> ServerTime<C> {
    pub fn new(clock: C) -> Self;
    /// The server's current time.
    #[must_use] pub fn execute(&self) -> ServerInstant { self.clock.now() }
}
```

It is sync: no await, no repository. Doctest with `ManualClock`: set it to
50_000 and expect `ServerInstant(50_000)`; advance it by 5 and expect
50_005. There is no `# Errors` section, because it can't fail.

### Step 3: protocol

```rust
// ClientMessage
TimePing { request_id: u64, client_sent_ms: u64 },
// ServerMessage
TimePong { request_id: u64, client_sent_ms: u64, server_ms: u64 },
```

Fixtures:
- `{"type":"time_ping","request_id":9,"client_sent_ms":1000}`
- `{"type":"time_pong","request_id":9,"client_sent_ms":1000,"server_ms":50120}`

### Step 4: adapter-ws-server

**4.1 Split `decide` by state first.** It is 91 lines, and clippy's
`too_many_lines` limit is 100. Make `decide` a three-arm dispatch:

```rust
fn decide<'a>(state: &ConnState, message: &'a ClientMessage) -> Decision<'a> {
    match state {
        ConnState::AwaitingHello => decide_awaiting_hello(message),
        ConnState::Ready => decide_ready(message),
        ConnState::InRoom { code, member } => decide_in_room(code, *member, message),
    }
}
```

Each `decide_*` function matches on `message` alone and lists every
`ClientMessage` variant: no `_` arm, so adding a message stays a compile
error in all three. Move today's arms over unchanged in behaviour.
`decide_awaiting_hello` builds its "stay" state as
`ConnState::AwaitingHello`, and `decide_ready` as `ConnState::Ready`. Keep
the existing tests green before adding the ping.

**4.2 Ping handling:**
- `decide_awaiting_hello`: `TimePing { request_id, .. }` joins the
  `hello_required` or-pattern.
- `decide_ready` and `decide_in_room`: `TimePing { request_id,
  client_sent_ms }` gives `Decision::Ping { request_id: *request_id,
  client_sent_ms: *client_sent_ms }`.
- `handle_message`: `Decision::Ping { request_id, client_sent_ms }` gives
  `Step::reply(ServerMessage::TimePong { request_id, client_sent_ms,
  server_ms: handlers.server_time.execute().0 }, state.clone())`.

**4.3 `lib.rs`:** add `pub server_time: ServerTime<C>` to `Handlers`. The
`C` type parameter already exists, so no new bounds are needed.

**4.4 `tests/rooms.rs`:** in `start_with_clock`, build `ServerTime` with the
same `Arc<ManualClock>` as `SubmitIntent`. New tests:
1. `time_ping_before_hello`: gives `hello_required` with the `request_id`.
2. `time_ping_when_ready`: after `hello`, `time_ping { 9, 1000 }` gives
   `TimePong { request_id: 9, client_sent_ms: 1000, server_ms: 50_000 }`.
3. `time_ping_in_room_follows_clock`: in a room, advance the clock by 120
   and ping. `server_ms` is 50_120 and nothing else arrives first, because a
   ping is never broadcast.

### Step 5: bin-server (`main.rs`)

Make the clock shared: `let clock = Arc::new(MonotonicClock::new());`. Pass
`clock.clone()` to `SubmitIntent::new` and `clock` to `ServerTime::new`,
and adjust the `Handlers` construction.

## Acceptance checks

1. `scripts/check.sh`: all four steps pass.
2. `cargo test -p domain`: the `clock.rs` doctests (including both
   `compile_fail` ones) and the six table rows pass.
3. `cargo test -p app`: the `ServerTime` doctest passes.
4. `cargo test -p protocol`: both fixtures pass.
5. `cargo test -p adapter-ws-server --test rooms`: 22 existing and 3 new
   tests pass.
6. `git status --short`: only the files above.

## Out of scope

- The client side: `EstimateClockOffset`, `SessionGateway`, ping
  scheduling, how many samples to keep, and re-estimation intervals. Those
  come with `app::client`.
- Drift correction (`Correction`), rate nudging, and chat.
- Changing `ServerClock`, `MonotonicClock`, or the existing playback code.

## Risks / notes for the implementer

- **Share one clock instance.** `ServerTime` and `SubmitIntent` must read the
  same `MonotonicClock`, which is why it is wrapped in `Arc` and why `C`
  becomes `Arc<MonotonicClock>` in `bin-server`. Two `MonotonicClock::new()`
  calls would start microseconds apart and give the pong and the `Playing`
  anchors different origins. That is a silent, permanent offset error no
  test would catch.
- **Signed arithmetic:** don't compute `server - midpoint` in `u64` or
  `i64`. The `i128` route is what keeps the table's "huge values" row from
  panicking or wrapping.
- **The `decide` split is behaviour-preserving.** If an existing
  integration test changes outcome after step 4.1, an arm moved to the
  wrong state. Fix the move; don't change the test.
- **thiserror field access:** `.received.0` in the `#[error(...)]` format
  arguments is valid thiserror syntax. If it doesn't compile, add a
  `Display` impl for `LocalInstant` (`"{}ms"`, like `Millis`) and use
  `{received}`/`{sent}`. That is the one permitted change outside the
  plan's sketches.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip (no
  follow-ups). About 85k tokens, 17 tool uses, 1 min 40 s.
- **Verification:**
  - **Diff:** compared against `8c22dbe`. Only files in "Files to touch"
    changed (8 modified, 2 new). No new `#[allow]`/`#[expect]`. The git
    stash is empty: the implementer stashed temporarily to test step 4.1 on
    its own, and restored everything.
  - **Clock math:** matches the plan. `midpoint` and the conversions are in
    `i128`, and both clamp helpers carry their invariant comments. `estimate`
    uses `rev().min_by_key`. All six table rows are present.
  - **`decide`:** now a three-arm state dispatch, and no `decide_*` has a
    `_` arm.
  - **Clock sharing:** `bin-server` shares one `Arc<MonotonicClock>` between
    `SubmitIntent` and `ServerTime`, and the tests share one
    `Arc<ManualClock>`.
- **Checks, re-run by the verifier:** `scripts/check.sh` all pass, 173 tests
  (up from 156). `adapter-ws-server --test rooms` run 3 times: 25/25 each
  time. Acceptance checks 1–6 pass.
- **Deviations:** one, accepted. To show a ping isn't broadcast, the
  in-room test also pings from Bo and asserts Bo's next message is its own
  pong (the plan didn't fix the exact assertion).
- **Notes for next time:** this was the cheapest run so far (85k tokens).
  Naming the `decide` split up front (the plan-003 lesson) worked: the split
  went in first and was checked against the existing tests before the
  feature was added. Exact doctest values and a boundary table left no room
  to improvise.
