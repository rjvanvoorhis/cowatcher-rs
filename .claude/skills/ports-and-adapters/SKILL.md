---
name: ports-and-adapters
description: Use when adding a use case, a port trait, an adapter crate, or wiring in `bin-server`/`bin-client` in Cowatcher. Covers where traits live, server vs client sides, generics vs dyn, async traits, driving vs driven adapters, fakes for tests, error mapping, and dependency rules.
---

# Ports and adapters

```
bin-server ─┐
            ├─►  adapter-*  ──►  app  ──►  domain
bin-client ─┘        └──►  protocol
```

## Which side?

- `app::server` holds server use cases and server-only ports (`RoomRepository`,
  `RoomEvents`). `app::client` holds client use cases and client-only ports
  (`SessionGateway`, `MediaPlayer`, `MediaFingerprinter`). Ports both sides use
  (clock, ids) sit at the `app` root.
- A server use case never references a client port, and vice versa. If both
  sides need the same logic, it is probably a pure function in `domain`.
- Each adapter crate serves one side; name it so it's obvious
  (`adapter-ws-server`, `adapter-ws-client`, `adapter-player-mpv`).

## Adding a port (trait in `app`)

1. Define the trait in `app` (in the right side's module), expressed in domain
   types and a port-level error enum (`thiserror`). Ports describe what the
   application needs, not what a technology offers (`MediaPlayer::seek`, not
   `send_ipc_command`).
2. Only create a port for something that varies or must be faked: clock, ids,
   room storage, delivering events to members, the server connection, the media
   player, fingerprinting. Don't wrap `serde`, `tracing`, or std.
3. Large data crosses by handle: a media file is a path; only its
   `MediaFingerprint` crosses further.
4. Methods take `&self` and return owned domain values.
5. Atomic updates: expose a closure-based method (`RoomRepository::update(code,
   |room| ...)`) rather than get-then-save, so two members' intents can't
   interleave between a read and a write.

## Driving vs driven

- **Driven** (the app calls out): implements a port. `adapter-player-mpv`
  implements `MediaPlayer`; `adapter-ws-client` implements `SessionGateway`.
- **Driving** (the outside calls in): constructs and calls use cases.
  `adapter-ws-server` turns inbound socket messages into `SubmitIntent`/
  `SendChat` calls. The client's event loop turns UI input, inbound server
  events, player events, and timer ticks into client use-case calls.
- One adapter may be both (the WebSocket server drives use cases *and*
  implements `RoomEvents` to push to sockets). That's fine; it still depends
  only on `app`/`domain`/`protocol`.
- Events from a driven adapter (player reports "paused", server pushes a new
  state) arrive as **inputs to the driving loop**, which then calls a use case.
  Don't give a port a callback that calls back into a use case.

## Generics vs `dyn`

- **Default: generics / `impl Trait`** in use cases. Zero-cost, trivially faked.
  ```rust
  pub struct SubmitIntent<R: RoomRepository, E: RoomEvents, C: ServerClock> { rooms: R, events: E, clock: C }
  ```
- **`dyn` only where selection is at runtime** (e.g. a player backend chosen
  by a flag). Native `async fn` in traits is not dyn-compatible; use
  `#[async_trait]` only on traits that must be `dyn`.
- Port methods are declared
  `fn name(&self, ...) -> impl Future<Output = Result<...>> + Send`;
  implementations write plain `async fn`. Each port gets a forwarding
  `impl<T: Port + Sync> Port for &T` so callers can share one adapter or fake
  across several use cases.

## Writing a use case (`app`)

- A struct holding its ports (or a function taking `&impl Port`); one public
  method per use case. No base `UseCase<I, O>` trait.
- Keep decisions in `domain` pure functions; the use case only reads the clock,
  fetches, calls, persists, notifies. If a use case has an interesting `if`
  (is this an echo? should we seek?), it belongs in `domain`.
- Errors: a use-case error enum wrapping port errors and domain errors via
  `#[from]`; `?` does the layering.

## Writing an adapter (`adapter-*`)

- Depends on `app`, `domain`, and (for the network adapters) `protocol` only.
  Never another adapter. Needs another adapter's capability? Add or reuse a port
  in `app`.
- Owns the mapping between `protocol` DTOs and domain types. Parse inbound
  wire data into domain types with their validating constructors; a malformed
  message is an error reply, never a panic.
- Maps technology errors into the port's error enum.
- The player adapter owns unit conversion (mpv speaks seconds as `f64`; the
  port speaks `Millis`).
- Name the crate `adapter-<name>` (the dependency check requires it) and wire it
  only in a `bin-*`.

## Testing

- Use cases: hand-written in-memory fakes in a public `app::testing` module,
  including a `ManualClock` you advance by hand and a `FakePlayer` that records
  commands and can emit events. Happy path as a doctest; error matrix in
  `#[cfg(test)]`. See `testing-patterns`.
- Adapters: integration tests against the real thing (a real WebSocket on
  `127.0.0.1:0`, a real mpv when available), in the adapter's `tests/`.

## Checklist

- [ ] Dependency check passes (`python3 -I scripts/check-deps.py`)
- [ ] No infrastructure crate in `app`'s `Cargo.toml` (tokio only as a
      dev-dependency)
- [ ] Use case is on the right side, and uses only that side's ports
- [ ] Wiring only in `bin-*`
- [ ] New port/edge/external crate/protocol message called out in the summary
- [ ] `docs/architecture.md` updated if a port or use case was added
