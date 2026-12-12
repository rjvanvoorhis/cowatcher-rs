# Cowatcher

Watch a video together while apart. Each participant downloads the same media
file to their own machine; a small server keeps everyone's playback in step
(play, pause, seek) and carries a chat. **Media bytes never pass through the
server.** Only intents, playback state, chat, and timing go over the wire.

Two programs:

- **Server** (`cowatcher-server`): creates rooms, admits members, orders
  playback intents into one authoritative playback state per room, and relays
  chat.
- **Client** (`cowatcher-client`): the user's interface. It creates or joins a
  room, checks the local media file against the room's, drives a local media
  player, shows chat, and keeps the player in step with the room's state.

Naming: the project is **Cowatcher** in prose (one leading capital, never
`CoWatcher`: clippy pedantic's `doc_markdown` treats a mid-word capital as a
code identifier), `cowatcher-rs` as the repository, `cowatcher-*` for binaries,
and `COWATCHER_*` for environment variables.

Architecture is **hexagonal**, expressed as a **Cargo workspace whose crate
dependencies only point inward**. The goal is clean, testable, *idiomatic*
Rust. If a hexagonal convention fights idiomatic Rust, idiomatic Rust wins; say
so and explain the tradeoff.

Full model (use cases, domain types, ports, sync semantics, decisions, open
questions):
@docs/architecture.md

## Crates and dependency direction

```
bin-server ─┐
            ├─►  adapter-*  ──►  app  ──►  domain
bin-client ─┘        │
                     └──►  protocol
```

| Crate | Role | May depend on (workspace) |
|---|---|---|
| `domain` | Rooms, members, playback state, sync math, chat. Shared by server and client. **No I/O, no async, no serde, no clock reads, no framework types.** | nothing |
| `app` | Use cases and port traits, in two modules: `app::server` and `app::client` (plus shared ports such as `Clock`). Orchestration only. | `domain` |
| `protocol` | Wire DTOs (serde) and the protocol version. The one contract server and client adapters share. Data only: no logic, no domain types. | nothing |
| `adapter-*` | One crate per technology (axum WebSocket server, WebSocket client, mpv player, UI, file fingerprinting, ...). Implements ports or drives use cases. | `app`, `domain`, `protocol` (never another adapter) |
| `bin-server`, `bin-client` | Composition roots: construct concrete adapters, wire them, start. | anything except the other `bin-*` |

Why `protocol` exists: the server's WebSocket adapter and the client's
WebSocket adapter must agree on the wire format, but adapters may not depend on
each other. `protocol` is that agreement as a leaf crate. It is still "DTOs at
the edge": `domain` never sees it, and each adapter maps `protocol` types to and
from domain types itself.

Rules, enforced by `scripts/check-deps.py` (run via `/check`):
- Arrows only point inward. `domain` has no workspace dependencies and only
  `thiserror` externally. `protocol` has no workspace dependencies and only
  `serde`, `serde_json`, `thiserror` externally. Adding an external dependency
  to either needs an explicit discussion first.
- Adapters never depend on each other. Shared needs go into a port in `app`
  (or, for wire shapes, into `protocol`).
- Every crate is named `domain`, `app`, `protocol`, `bin-<name>`, or
  `adapter-<name>`.
- Wiring happens only in `bin-*`. No DI container; construct by hand.

Built: `domain` (rooms, members, media, chat, playback), `app` (server side:
`CreateRoom`, `LeaveRoom`, ports, in-memory store), `protocol` (v1),
`adapter-ws-server` (axum WebSocket at `/ws`), `bin-server` (`cowatcher-server
[--bind ADDR]`, also `COWATCHER_BIND`; default `127.0.0.1:7878`). Not built:
anything on the client side. See the crate layout in `docs/architecture.md`.
Start with fewer crates and split when dependencies diverge.

## Setup

The toolchain is pinned in `rust-toolchain.toml` (rustup picks it up
automatically); edition 2024 needs 1.85+. Building also needs a C linker
(`sudo apt install build-essential` on Ubuntu), and running the client needs
`mpv`.

## Commands

```
cargo fmt --all
cargo clippy --workspace --all-targets      # pedantic is on; keep it clean
cargo test --workspace
python3 -I scripts/check-deps.py            # dependency-direction check
```

Slash commands: `/check` (all of the above), `/review-arch` (review a diff
against these rules), `/new-use-case`, `/new-domain-type`, `/write-plan` and
`/implement-plan` (model-routing workflow: a strong-model session authors a
plan in `docs/plans/`, the `plan-implementer` agent, a cheaper model,
executes it, and the strong model verifies and fills in the plan's routing
log). Use this workflow for features over ~150 lines or spanning several
files; for small edits or debugging an unknown cause, work directly.

## Conventions (details in the skills)

- **Parse, don't validate.** Domain types enforce invariants in constructors;
  fields are private; an invalid value is unrepresentable. See skill
  `domain-modeling`.
- **Make illegal states unrepresentable** with enums that carry per-state data
  (`PlaybackState::Paused { at } | Playing { from, since }`, connection state),
  not status strings with nullable fields.
- **Errors:** `thiserror` enums per layer; adapters map into port-level errors
  via `From`; `anyhow` only in `bin-*`. Never `unwrap`/`expect` outside tests
  except for a documented invariant.
- **Generics first, `dyn` where selection is at runtime.** Use cases take
  `impl Port`/generic parameters. See skill `ports-and-adapters`.
- **Ports only for things that vary or must be faked:** clock, ids, room
  storage, event delivery to members, the server connection, the media player,
  media fingerprinting. Do not wrap `serde`/`tracing`.
- **Time is the domain's hardest input.** Every timestamp comes through a
  `Clock` port as integer milliseconds; never `Instant::now()`/`SystemTime::now()`
  inside `domain` or `app`. Server time and client time are different clocks and
  are never compared without an offset estimate. See the Sync semantics section
  of `docs/architecture.md`.
- **The wire protocol is a contract.** Change `protocol` only via the
  `wire-protocol` skill: both sides updated in one change, round-trip tests,
  version bump when incompatible.
- **Tests: doctests first.** Test cases live in the `///` docs of the item they
  exercise (success example plus each error in `# Errors`). Use `#[cfg(test)]`
  only for what doctests can't reach (private logic, big scenarios,
  table-driven sync cases). Use cases are tested against hand-written in-memory
  fakes (including a manual clock); real adapters get integration tests in
  `tests/`. See skill `testing-patterns`.
- **DTOs live at the edge.** No `Serialize`/`Deserialize` or framework
  attributes on domain types.
- **Large data by handle.** Media files are referred to by path; only their
  fingerprint ever leaves the client.
- **Ids and randomness come in through ports.** Room join codes and member ids
  are minted by an `IdGenerator` port, never inside `domain` or a use case.
- Edition 2024, resolver 3. `unsafe` is forbidden workspace-wide.
- See skill `rust-idioms` for ownership, iterator, naming, and API-shape
  guidance.

## Working agreement

- Start from behavior and tests: write the failing test for the rule, then the
  types it needs. Pure logic first, adapters last.
- Keep diffs small and one layer at a time. State which layer you are touching,
  and for `app`/adapters, which side (server or client).
- If a change would add a dependency edge, a new external crate to
  `domain`/`app`/`protocol`, a new port, or a protocol message, call it out in
  the summary.
- Record durable design decisions in `docs/architecture.md` (Decisions
  section); record unresolved ones under Open questions. Don't leave them only
  in chat.
- Leave open questions open: ask rather than guessing when a decision changes a
  crate boundary, a domain invariant, or the wire protocol.
