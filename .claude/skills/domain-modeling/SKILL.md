---
name: domain-modeling
description: Use when adding or changing anything in the `domain` crate of Cowatcher (rooms, members, playback state, clock offsets, drift corrections, chat, newtypes, pure sync logic, domain errors). Covers invariants, constructors, time types, error types, and test style.
---

# Domain modeling in `domain`

`domain` is pure and shared by server and client: no I/O, no async, no serde, no
framework syntax, no clock reads, no id or random generation. Its only external
crate is `thiserror`. If you think you need another, stop and ask.

## Procedure

1. **Name the rule first.** Write the invariant or behavior as a failing
   **doctest** on the item that owns it (see skill `testing-patterns`), then add
   the types it needs. Fall back to `#[cfg(test)] mod tests` only for private
   logic, large scenarios, or table-driven sync cases.
2. **Choose the shape:**
   - Value with a constraint -> newtype with a private field and a
     `parse`/`new` returning `Result` (`RoomCode`, `DisplayName`, `ChatText`).
   - Thing with identity -> struct with private fields, a validating
     constructor, and narrow mutation methods (`Room`).
   - Thing that is one of several shapes, or has a lifecycle -> enum whose
     variants carry only the data valid in that state
     (`PlaybackState::Paused { at } | Playing { from, since }`,
     `Correction`). Never a status string plus nullable fields, never
     `is_playing: bool` beside a position that only means something sometimes.
   - Plain bag of data with no invariants -> public fields are fine.
3. **Constructors enforce every invariant**, so an invalid value cannot exist.
   Mutation methods must preserve invariants and leave state unchanged on error
   (test that: a rejected intent must not bump the room's `Revision`).
4. **Errors:** one `thiserror` enum per module or type, with data in variants
   (`NotAMember { member }`, `SeekPastEnd { requested, duration }`), derived
   `Debug, Clone, PartialEq, Eq` so tests can `assert_eq!` on them. Don't return
   `String` errors. Don't use `anyhow`.
5. **Return all problems when validating a request with several independent
   checks** (`Result<_, Vec<Problem>>`), so callers can show a complete report.
6. **Derive deliberately.** Ids and small values: `Debug, Clone, Copy (if
   cheap), PartialEq, Eq, Hash, PartialOrd, Ord`. Add `Ord` when a type is a
   `BTreeMap` key. Do not derive `Default` if the default would be an invalid
   value.
7. **Ids and randomness:** `RoomCode` and `MemberId` are minted by an
   `IdGenerator` port in `app` and passed in. `domain` only parses and compares
   them.

## Time (the part this project gets wrong if anywhere)

- **Integer milliseconds everywhere.** Media positions are `Millis(u64)`. No
  `f64` seconds in `domain`; convert at the player adapter.
- **One newtype per clock.** `ServerInstant` and `LocalInstant` are different
  types. Arithmetic between them only exists through `ClockOffset`, so mixing
  clocks is a compile error, not a sync bug.
- **"Now" is a parameter.** Every function that depends on the current time
  takes it as an argument (`position_at(now: ServerInstant)`). `domain` never
  reads a clock.
- **Derive, don't store.** A playing state stores its anchor (`from`, `since`);
  the current position is computed. Don't add a "current position" field that
  must be kept up to date.
- **Saturate, don't panic.** Subtracting instants or positions uses
  `saturating_sub`/`checked_sub` with a documented meaning; positions clamp to
  the media's duration.
- **Thresholds are named constants** (`SEEK_THRESHOLD`, `ECHO_WINDOW`) with a
  doc comment saying why that value, and tests at, just below, and just above
  each one.

## Don'ts

- No `Serialize`/`Deserialize` derives. Wire shapes live in `protocol`, mapped
  by adapters.
- No `Arc`, `Mutex`, `async`, channels, or traits that do I/O. Behavior behind a
  port belongs in `app`.
- No knowledge of which side it runs on. If a type is only meaningful on the
  client (e.g. echo classification), it can still live in `domain`; it just
  must not do I/O.
- No `unwrap`/`expect` outside tests unless guarding a documented invariant
  (and then prefer restructuring so the type system proves it).
- Don't add a field "just in case". Model what a behavior needs.

## Before finishing

`cargo test -p domain && cargo clippy -p domain --all-targets` must be clean,
and `python3 -I scripts/check-deps.py` must pass. If you made a design decision
that isn't obvious from the code, add it to `docs/architecture.md`.
