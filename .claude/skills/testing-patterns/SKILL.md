---
name: testing-patterns
description: Use when writing or changing tests in Cowatcher. Doctests are the primary unit-test style so examples live next to the implementation; covers what goes in doctests, table-driven sync tests, fakes (manual clock, fake player, fake gateway), adapter integration tests, and the two-clients-one-server scenario test.
---

# Testing patterns

**Preference: doctests first.** A test case should sit directly above the code
it exercises, double as documentation, and be impossible to drift out of date.
Write the example in the item's `///` comment; `cargo test` runs it.

## What goes where

| Kind of test | Where | Notes |
|---|---|---|
| Behavior of a public fn/type/method in `domain` or `app` | **Doctest** on that item | Default. One example per distinct behavior, including the error path. |
| Invariant a caller must not be able to break | Doctest with `compile_fail` | e.g. private field, adding a `ServerInstant` to a `LocalInstant`. |
| Sync math across many inputs (drift thresholds, echo windows, offset estimation) | Table-driven `#[cfg(test)]` | One row per case, named; include each threshold's boundary: at, one below, one above. |
| Private helpers, `pub(crate)` items | `#[cfg(test)] mod tests` in the same file | Doctests only see the public API. |
| Use cases with fakes | Doctest for the happy path; `#[cfg(test)]` for the error matrix | Fakes live in `app::testing`. |
| Wire format | `protocol` tests | Round-trip every message, plus fixed JSON fixtures so a rename is caught. See `wire-protocol`. |
| Adapters against real infrastructure | `tests/` integration tests | Real WebSocket on `127.0.0.1:0`; real mpv only when installed (skip with a printed reason otherwise). |
| Whole system | `bin-*` (or a dedicated test crate) `tests/` | In-process server + two clients with fake players and a shared manual clock: one pauses, the other's fake player ends paused at the same position. |

## Writing a good doctest

- Put it under a short summary, in an `# Examples` section. Cover success, then
  each documented failure in the `# Errors` section.
- Assert the exact value or error variant, never just `is_ok()`:
  ```rust
  /// # Examples
  /// ```
  /// use domain::room::{RoomCode, RoomCodeError};
  ///
  /// assert_eq!(RoomCode::parse("k7q-2xm")?.as_str(), "K7Q2XM");
  /// assert!(matches!(RoomCode::parse("!!"), Err(RoomCodeError::InvalidChar('!'))));
  /// # Ok::<(), RoomCodeError>(())
  /// ```
  ```
- Hide boilerplate with a leading `# `, but keep the line that demonstrates the
  behavior visible.
- Use `?` in examples (end with `# Ok::<(), E>(())`), not `unwrap()`.
- Show *state unchanged on error* for mutators: a rejected intent leaves the
  room's state and revision untouched.
- **Deterministic inputs only:** fixed instants (`ServerInstant(10_000)`), fixed
  positions, fixed ids. No real clock, randomness, sleeps, or network.
- Keep each example short enough to read in one glance.

## Time in tests

- Never `sleep` to test timing. Use `app::testing::ManualClock` (one per clock
  kind), advance it explicitly, and assert on the computed result.
- For clock-offset tests, give the two sides' manual clocks a deliberate,
  known skew and assert the estimate recovers it within its stated uncertainty.
- Async use-case tests run on `#[tokio::test]` (dev-dependency) with fakes; if a
  real timer is unavoidable in an adapter test, use `tokio::time::pause()`.

## Fakes and mocks

- Hand-written in-memory fakes implementing the port traits, not `mockall`.
  Expected set: `ManualClock`, `SequentialIds`, `InMemoryRooms`,
  `RecordingRoomEvents` (records what each member was sent), `FakeGateway`,
  `FakePlayer` (records commands, holds a position you can set, emits events
  you script), `FixedFingerprinter`.
- Fakes are small and public in `app::testing`, used by doctests, unit tests,
  and the scenario test.
- Reach for `mockall` only when asserting call patterns is the point.

## Doctest limits to remember

- Each doctest compiles as a separate crate against the *public* API.
- They compile slower than unit tests. Group related assertions into one
  example instead of many tiny ones.
- Mark non-runnable illustrations `no_run` (compiles only) or `ignore` (last
  resort; explain why in prose).

## Running

```
cargo test --workspace            # unit tests + doctests
cargo test --doc -p domain        # only doctests for one crate
cargo test -p domain playback     # filter by path
```
