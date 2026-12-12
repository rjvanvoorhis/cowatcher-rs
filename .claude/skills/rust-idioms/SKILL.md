---
name: rust-idioms
description: Use when writing or reviewing Rust in Cowatcher to keep it idiomatic rather than a transliteration of Python/C#. Covers ownership, API shape, iterators, errors, async and tasks, naming, and clippy pedantic expectations.
---

# Idiomatic Rust in this project

The author knows TypeScript, C#, and Python well, and Rust somewhat. Prefer
Rust's native answer to a pattern over importing the OOP one, and briefly say
*why* when you diverge from what a C#/Python port would do.

## Translating habits

| From C#/Python | In this project |
|---|---|
| Interface + DI container | Trait + generics; construct by hand in `bin-*` |
| Exceptions | `Result<T, E>` with `thiserror` enums; `?` to propagate |
| Nullable / `None` checks scattered | `Option` handled at the boundary; enums for states |
| Class hierarchy / base `UseCase` | Plain structs and functions; enums for closed sets |
| DTO validators | Parse into newtypes once ("parse, don't validate") |
| Event emitter / callbacks into the app | Channels into one event loop that calls use cases |
| Mutable shared state | Ownership + messages; `Arc<Mutex<..>>` only when truly shared |
| Mocking framework | Hand-written fakes of port traits |
| Stringly-typed status/kind | `enum` with data per variant |
| `DateTime.Now` / `time.time()` | A `Clock` port returning integer-ms newtypes |

## Ownership and API shape

- Take the most general borrowed form: `&str` not `&String`, `&[T]` not `&Vec<T>`.
  Take `impl Into<String>` only when you will store it.
- Return owned values from constructors and repositories; return iterators or
  slices from accessors (`fn members(&self) -> impl Iterator<Item = &Member> + '_`).
- Private fields + accessors for types with invariants. Expose `&` access; add
  narrow `&mut self` methods that preserve invariants.
- Avoid `.clone()` to quiet the borrow checker; restructure first. Clone small
  values freely, large ones deliberately.
- Prefer `Copy` for small id/value/time types.

## Errors

- Library crates (`domain`, `app`, `protocol`, `adapter-*`): `thiserror`.
  `bin-*`: `anyhow`.
- Errors carry data, derive `PartialEq` so tests can compare them, and say what
  went wrong in `#[error("...")]`.
- Use `#[from]` for layering; map at crate boundaries, don't leak
  `tungstenite::Error` through a port.
- No `unwrap`/`expect`/indexing panics in non-test code unless a documented
  invariant makes it impossible; prefer `get`, `ok_or`, `let ... else`.
  A network peer sending garbage must never panic the server.

## Iterators and control flow

- Prefer iterator adapters when it reads clearly; use a plain `for` when it
  reads better.
- `let ... else`, `matches!`, `Option::is_some_and`, `is_none_or` for flat code.
- Exhaustive `match` on enums, no wildcard arm when the enum is ours: adding a
  variant (a new intent, a new protocol message) should break the build where it
  matters.

## Async, tasks, and channels

- Use cases are runtime-agnostic `async fn`; the runtime (`tokio`) belongs in
  `bin-*`/adapters.
- One task per connection on the server; one event loop on the client that
  `select!`s over UI input, server events, player events, and a timer.
- Bounded channels (`tokio::sync::mpsc::channel(n)`) by default; say why when
  unbounded. Decide what happens when a slow member's queue is full (drop the
  connection rather than stall the room).
- Never hold a `std::sync::Mutex` guard across `.await`.
- Cancellation: dropping a task's handle or a `CancellationToken`; shut down
  cleanly on Ctrl+C in both binaries.
- Timers: `tokio::time::interval` in adapters/bin, with
  `MissedTickBehavior::Delay` for drift checks. Tests use the `ManualClock`
  fake, not real sleeps.

## Naming and docs

- Types `UpperCamel`, functions/modules `snake_case`, consts `SCREAMING_SNAKE`.
- Constructors: `new` (infallible), `parse`/`try_new` (fallible), `from_*`
  (conversion). Getters have no `get_` prefix. Boolean queries read as
  predicates (`is_member`).
- Doc comments on public items; `# Errors` section on fallible public fns
  (clippy pedantic requires it); `#[must_use]` on pure getters/constructors.

## Clippy and formatting

`clippy::pedantic` is a warning set. Keep it clean; fix the cause. A targeted
`#[allow(clippy::...)]` needs a one-line reason (the usual honest one here is a
`cast_precision_loss` in the ms <-> f64 seconds conversion at the player
adapter). `module_name_repetitions` is allowed workspace-wide. Run
`cargo fmt --all` before finishing.

## When unsure

Say what the idiomatic option is, what the more "ported" option would be, and
the tradeoff, then pick the idiomatic one unless the user says otherwise.
