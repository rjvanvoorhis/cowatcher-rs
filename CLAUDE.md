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

The full model (use cases, domain types, ports, sync semantics, wire
protocol, decisions, open questions) is in `docs/architecture.md`. It is not
loaded automatically, to keep every session's context small: read the
sections a task touches before designing or changing behavior, and always
before writing a plan.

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

What is built and what comes next: the Crate layout and Roadmap sections
of `docs/architecture.md`. Start with fewer crates and split when
dependencies diverge.

## Setup

The toolchain is pinned in `rust-toolchain.toml` (rustup picks it up
automatically); edition 2024 needs 1.85+. Building also needs a C linker
(`sudo apt install build-essential` on Ubuntu), and running the client needs
`mpv`. Building the Windows client on Linux cross-compiles it and needs
`mingw-w64` (`sudo apt install mingw-w64`). On Windows, building needs the
Visual Studio Build Tools with the "Desktop development with C++" workload
(the MSVC linker and Windows SDK), and the scripts run in Git Bash with
Python 3 on `PATH`. rustup installs the targets and `llvm-tools` from
`rust-toolchain.toml`.

## Commands

```
scripts/check.sh      # fmt, clippy (-D warnings), test, dependency direction
scripts/check.sh -v   # same, with the output of passing steps
scripts/check-windows.sh   # Windows client for this host (MinGW on Linux, MSVC on Windows): clippy, release build, runtime DLLs
scripts/build-server.sh    # deployable server: static Linux musl binary via rust-lld (Linux or Windows); prints path and sha256
```

Deployment (container, Tailscale Funnel, reverse proxy, passphrase) lives in
the separate infra repo; this repo provides the binary and
`deploy/cowatcher-server.service`, the reference systemd unit.

`check.sh` prints one line per passing step and the full output only of a
failing one; prefer it over running the four commands by hand, and while
iterating, scope to one crate (`cargo test -p domain`, `cargo clippy -p
domain --all-targets`).

Lints do part of the architecture review mechanically: `unwrap_used` and
`expect_used` warn outside tests (a documented invariant gets an
`#[expect(..., reason = "...")]`), and `crates/domain/clippy.toml` and
`crates/app/clippy.toml` ban clock reads, file and socket I/O, environment
reads, and threads in those crates. Clippy reads only the nearest
`clippy.toml`, so those two files repeat the workspace `clippy.toml`.

Slash commands: `/check` (runs `check.sh` and fixes failures), `/review-arch` (review a diff
against these rules), `/new-use-case`, `/new-domain-type`, `/write-plan` and
`/implement-plan` (model-routing workflow: a strong-model session authors a
plan in `docs/plans/`, the `plan-implementer` agent, a cheaper model,
executes it, and the strong model verifies and fills in the plan's routing
log). Use this workflow for features over ~150 lines or spanning several
files; for small edits or debugging an unknown cause, work directly.

**Before changing anything in `adapter-ui-egui`, read `docs/ui-styleguide.md`.**
It is the window's visual contract: tokens, glyphs, components, and the
status vocabulary that maps a condition (connection, presence, file match)
to a fixed tone, glyph, and label. `theme.rs` is the only place colors and
sizes may appear, and the `styleguide` example draws every token and
component, so anything added to the theme or widgets belongs there too.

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
