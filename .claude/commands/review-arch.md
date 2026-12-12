---
description: Review the current changes (or a given path/ref) against the architecture rules
argument-hint: [path or git ref, default: uncommitted changes]
allowed-tools: Bash(git diff:*), Bash(git status:*), Bash(git log:*), Bash(python3 -I scripts/check-deps.py), Bash(cargo clippy:*), Read, Grep, Glob
---

Review `$ARGUMENTS` (if empty, the uncommitted diff: `git diff` and `git status`)
against `CLAUDE.md`, `docs/architecture.md`, and the skills `domain-modeling`,
`ports-and-adapters`, `wire-protocol`, and `rust-idioms`.

Run `python3 -I scripts/check-deps.py` and `cargo clippy --workspace
--all-targets --quiet --message-format short` first: between them they catch
forbidden dependency edges and external crates, clock reads, I/O, env and
threads in `domain`/`app`, and unwrap/expect outside tests. Report what they
find, and in the steps below don't hunt by hand for what they already cover;
do flag any new `#[allow]`/`#[expect]` that switches one of them off. Then
check, in order:

1. **Dependency direction:** new `Cargo.toml` edges, new external crates in
   `domain`/`app`/`protocol`, adapter-to-adapter use, one `bin-*` depending on
   another, wiring outside `bin-*`.
2. **Layer purity:** I/O, async, serde, clock reads, or id/random generation in
   `domain`; infrastructure types in `app`; domain types in `protocol`;
   business rules (echo detection, drift thresholds, intent ordering) living in
   an adapter or use case instead of a pure `domain` function.
3. **Sides:** a server use case using a client port or the reverse; client-only
   state leaking into the server's model.
4. **Time:** `Instant::now`/`SystemTime::now` outside a `Clock` adapter; server
   and client instants mixed without a `ClockOffset`; `f64` seconds outside the
   player adapter; magic-number thresholds; sleeps in tests.
5. **Invariants:** public fields on types with invariants, constructors that
   don't validate, mutation methods that can leave bad state, `Default` that
   yields an invalid value, status strings or nullable-field state machines.
6. **Protocol:** any change to `protocol` updated both WebSocket adapters, has
   round-trip tests and fixed JSON fixtures, and bumped `PROTOCOL_VERSION` if
   incompatible. Inbound data is parsed into domain types, and bad input gets
   an error reply rather than a panic.
7. **Ports:** ports for things that don't vary, `dyn` where generics suffice (or
   the reverse), get-then-save where an atomic update is needed, missing
   fakes/tests.
8. **Idioms:** `unwrap`/`expect`/panicking index in non-test code, stringly
   errors, needless clones, unbounded channels without a reason, a `Mutex`
   guard held across `.await` (see `rust-idioms`).
9. **Tests:** is each new public behavior covered by a doctest on the item
   (success, each error in `# Errors`, and "state unchanged on error" for
   mutators)? Are thresholds tested at their boundaries? See
   `testing-patterns`.
10. **Docs:** does `docs/architecture.md` need a Decisions/Open-questions update?

Report findings grouped by severity (must fix / should fix / nit), each with
`file:line` and a concrete suggestion. If there are no findings in a category,
say so in a few words. Do not edit files unless asked.
