---
name: wire-protocol
description: Use when adding, changing, or removing a message in the `protocol` crate of Cowatcher, or when changing how `adapter-ws-server`/`adapter-ws-client` encode, decode, or map messages. Covers message shape, versioning, compatibility, mapping to domain types, and the tests a protocol change needs.
---

# Changing the wire protocol

`protocol` is the contract between the server and every client. A client built
last week must either work with today's server or be told clearly that it is
too old. Treat every change as a change to both programs.

## Shape

- Two top-level enums: `ClientMessage` (client -> server) and `ServerMessage`
  (server -> client), each `#[serde(tag = "type", rename_all = "snake_case")]`.
  Struct variants only, so fields have names on the wire.
- Fields are wire primitives: integers in milliseconds (`position_ms`,
  `server_time_ms`), strings, small structs. No `f64` for time, no domain types,
  no `Duration` (its serde shape is not obvious).
- Requests the client needs an answer to carry a client-chosen `request_id`;
  the reply echoes it. Broadcasts (state changes, chat) carry none.
- Errors are a `ServerMessage::Error { request_id, code, message }` with `code`
  a closed `snake_case` enum, so the client can react without parsing English.
- `PROTOCOL_VERSION: u32` lives in `protocol`. The client sends it in its first
  message (`hello`); the server answers with its own and refuses an
  incompatible client with a specific error before anything else.

## Compatibility rules

**Until the server is first deployed, the protocol stays at v1** (see
Decisions in `docs/architecture.md`): there are no users, so make
incompatible changes in place and don't bump `PROTOCOL_VERSION`. The rules
below apply from the first deployment on.

- **Additive is compatible:** a new optional field (`#[serde(default)]`) or a
  new message the other side may ignore. No version bump.
- **Everything else is incompatible:** renaming or removing a field or variant,
  changing a field's type or units, making an optional field required. Bump
  `PROTOCOL_VERSION` and say so in the summary.
- Decide unknown-message behavior once per side: the server rejects an unknown
  client message with an error reply; the client logs and ignores an unknown
  server message.
- Never reuse a removed variant's name for a different meaning.

## Mapping

- `protocol` has no logic beyond (de)serialization helpers. Validation happens
  when an adapter maps a DTO into domain types with their constructors
  (`RoomCode::parse`, `ChatText::new`). A DTO that fails to map becomes an
  `Error` reply, never a panic or a silently dropped message.
- Each WebSocket adapter owns its own `From`/`TryFrom` mappings; the two sides
  don't share mapping code (they can't: adapters don't depend on each other).

## A protocol change is one change

In the same diff:
1. The `protocol` types (and `PROTOCOL_VERSION` if incompatible).
2. `adapter-ws-server`'s mapping and handling.
3. `adapter-ws-client`'s mapping and handling.
4. Tests (below).
5. A line in `docs/architecture.md` if the change reflects a design decision.

## Tests

- In `protocol`: a round-trip test for every message variant, and a **fixed
  JSON fixture** per variant asserting the exact wire text. A round trip alone
  won't catch a rename; the fixture will.
- In each WebSocket adapter's `tests/`: the new message over a real socket on
  `127.0.0.1:0`, including the malformed-input error path.
- A version-mismatch test: a `hello` with another version gets the refusal.
