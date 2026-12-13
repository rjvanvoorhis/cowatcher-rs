# Plan 012: chat

## Context / why

Chat is the last part of roadmap item 5 (architecture.md, Roadmap). Most of
the model already exists and **must not be rebuilt**:
- `domain::chat` has `ChatText` (trimmed, 1–2,000 chars), `ChatSeq`,
  `ChatMessage { seq, author, author_name, text, sent_at }` (pub fields),
  `ChatHistory`, and `CHAT_HISTORY_CAPACITY` (500).
- `Room::post_chat(by, text, at) -> Result<ChatMessage, RoomError>` exists.
  Its only error is `NotAMember`, and it never bumps the revision.
- `protocol::RoomSnapshot.chat: Vec<ChatMessageDto>` exists, and
  `adapter-ws-server`'s `snapshot()` already fills it. The client adapter
  ignores it today (`view_parts`: "`RoomView` has none yet").

What's missing: a way to send a message, a broadcast, and the client side.

**Settled with the user:** the command-line client chats in the
terminal. Each line typed on stdin is sent as one message, and every
incoming message is printed to stdout. Drawing chat over the video with
mpv's `show-text` is **not** in this plan; it gets its own follow-up.

**Settled here (the design; the verifier records it in architecture.md):**
- **Wire (additive, so `PROTOCOL_VERSION` stays 1):**
  - client → server: `send_chat { request_id, text }`.
  - server → client: `chat_posted { message: ChatMessageDto }`. It's a
    broadcast with no `request_id` and no `revision`, sent to **every**
    member, the sender included (as with `playback_changed`). The sender's
    own copy carries the server's `seq` and time.
  - The reply to `send_chat` is the existing `accepted { request_id,
    revision }`, with the room's **current** revision (chat doesn't change
    it). As always, the reply comes before the broadcast. Errors: blank or
    too-long text is `invalid_request` (the `ChatError` message), not in a
    room is `not_in_room`, and before `hello` it's `hello_required`. **No
    new `ErrorCode`.**
- **Server:** a new use case, `app::server::send_chat::SendChat`, shaped
  like `SubmitIntent`. It reads the clock and publishes inside the
  `update` closure. `RoomEvent` gets a `ChatPosted { message }` variant.
- **Client domain:** `RoomView` keeps the chat: `RoomViewParts.chat`, plus
  `RoomView::receive_chat` and `RoomView::chat()`. Chat has no revision,
  so it bypasses `apply` and is ordered by `ChatSeq`: a message whose seq
  is ≤ the last kept one is `Applied::Stale`. Otherwise it's appended, and
  only the last 500 are kept. There are no gap errors (a skipped seq is
  harmless for chat).
- **Client port change (called out):** `SessionGateway::send_chat(text:
  ChatText)`. `ServerEvent::Chat(ChatMessage)`, `ClientInput::Chat(ChatText)`,
  and `Notice::Chat(ChatMessage)` are new variants. No new port.
- **A sent chat counts in `PendingRequests`** like every other request.
  Replies are matched by count, not by id, so leaving one out would let
  its `accepted` settle someone else's request. The cost is that drift
  correction waits about one round trip after a chat is sent, which is
  harmless.
- **No new dependency edge, no new crate dependency.**

Verified facts (don't re-derive):
- tokio 1.54.1's `Stdin` docs say a pending read can't be cancelled and
  can hold up runtime shutdown. They recommend a dedicated thread for
  interactive input. So `bin-client` reads stdin on a `std::thread` that
  `blocking_send`s into a `tokio::sync::mpsc` channel. The thread is never
  joined: when `main` returns, the process exits around it, so Ctrl-C
  doesn't wait for Enter. (`blocking_send` panics only inside an async
  context, and a plain `std::thread` isn't one.)
- mpv is started with `--no-terminal` (`adapter-player-mpv/src/lib.rs`),
  so it doesn't compete for the terminal's stdin.
- Inside `tokio::select!`, a branch handler runs in the enclosing function,
  so `continue` and `return` there act on the surrounding `loop` (the
  current loop already `return`s from a handler).
- The server sends a reply before it drains the member's event queue
  (architecture.md, Decisions: "Playback requests get `accepted` plus…").
  So a sender sees `accepted`, then `chat_posted`.

## Skills to load

`domain-modeling, ports-and-adapters, wire-protocol, testing-patterns, rust-idioms`

## Files to touch (and nothing else)

- `crates/domain/src/view.rs` (domain, client-facing): chat in
  `RoomViewParts`/`RoomView`, `receive_chat`, `chat()`, and the `Applied`
  doc wording.
- `crates/protocol/src/lib.rs` (shared): `ClientMessage::SendChat`,
  `ServerMessage::ChatPosted`, and fixtures.
- `crates/app/src/server/ports.rs` (server): `RoomEvent::ChatPosted`.
- `crates/app/src/server/send_chat.rs` (server, **new**): `SendChat`,
  `SendChatError`.
- `crates/app/src/server/mod.rs` (server): `pub mod send_chat;`.
- `crates/app/src/client/ports.rs` (client): `ServerEvent::Chat`, and
  `SessionGateway::send_chat` with both forwarding impls.
- `crates/app/src/client/session.rs` (client): `ClientInput::Chat`,
  `Notice::Chat`, handling, and `chat: vec![]` in the three doctest
  `RoomViewParts` literals.
- `crates/app/src/client/session/tests.rs` (client): `chat: vec![]` in
  `parts()`, and tests `t`, `u`.
- `crates/app/src/testing/client.rs` (client): `GatewayCall::Chat` and
  `FakeGateway::send_chat`.
- `crates/adapter-ws-server/src/lib.rs`, `src/mapping.rs`,
  `src/connection.rs`, `tests/rooms.rs` (server).
- `crates/adapter-ws-client/src/lib.rs`, `src/mapping.rs`,
  `src/connection.rs`, `tests/gateway.rs` (client).
- `crates/bin-server/src/main.rs` (server): wire `SendChat`.
- `crates/bin-client/src/main.rs`, `src/event_loop.rs` (client).
- `crates/bin-e2e/tests/two_clients.rs` (both).

Must NOT be modified: `domain/src/chat.rs` and `domain/src/room.rs`
(they're done), any `Cargo.toml` (`bin-client`'s tokio already has `sync`),
`adapter-ws-server/src/events.rs`, `adapter-player-mpv`,
`adapter-fingerprint`, `PROTOCOL_VERSION`, `ErrorCode`, `RejectReason`, and
`docs/` (the verifier updates architecture.md).

## Steps

### 1. `domain` — `view.rs`

- Import `crate::chat::{CHAT_HISTORY_CAPACITY, ChatMessage}`.
- `RoomViewParts` gets a last field,
  `/// Chat messages, oldest first.` `pub chat: Vec<ChatMessage>`.
- `RoomView` gets `chat: Vec<ChatMessage>`. In `new`, take
  `parts.chat`, then `trim_chat`. Don't validate the order: a snapshot
  comes from `ChatHistory`, which is ordered.
- Helper:

```rust
/// Keeps only the newest `CHAT_HISTORY_CAPACITY` messages.
fn trim_chat(chat: &mut Vec<ChatMessage>) {
    let excess = chat.len().saturating_sub(CHAT_HISTORY_CAPACITY.get());
    chat.drain(..excess);
}
```

- Methods:

```rust
/// Adds a chat message the server broadcast. Chat has no revision: a
/// message whose seq is not after the last kept one is `Stale` (unchanged).
/// Keeps the newest `CHAT_HISTORY_CAPACITY` messages. Never touches the
/// revision.
pub fn receive_chat(&mut self, message: ChatMessage) -> Applied {
    if self.chat.last().is_some_and(|last| message.seq <= last.seq) {
        return Applied::Stale;
    }
    self.chat.push(message);
    trim_chat(&mut self.chat);
    Applied::Applied
}

/// Chat messages, oldest first.
#[must_use]
pub fn chat(&self) -> &[ChatMessage] { &self.chat }
```

  Add `#[must_use]` to `receive_chat` if clippy asks for it. The doctest
  for `receive_chat` covers seq 1 → `Applied`, the same seq 1 again →
  `Stale` (and `chat().len() == 1`), and `revision()` unchanged.
- `Applied`'s variant docs become "The update changed the view." and "The
  update was not newer than the view; nothing changed."
- Add `chat: vec![]` to every `RoomViewParts` literal in this file (the
  doctests and `tests::parts`).
- `#[cfg(test)]`: `chat_is_capped`. A view built with 501 messages (seq
  1..=501) keeps 500, and the first is seq 2. `receive_chat` of seq 502
  keeps 500, with the first at seq 3 and the last at 502. Build the
  messages with a small helper (author `MemberId(1)`, name "Ana", text
  "x", `ServerInstant(0)`).

### 2. `protocol` (shared)

In `ClientMessage`, after `TimePing`:

```rust
/// A chat message; the server trims and checks it.
SendChat { request_id: u64, text: String },
```

In `ServerMessage`, after `PlaybackChanged`:

```rust
/// A chat message, broadcast to every member (the sender included).
ChatPosted { message: ChatMessageDto },
```

Fixture tests (`assert_wire`):
- `send_chat`: `SendChat { request_id: 10, text: "hi\nthere".into() }` ↔
  `r#"{"type":"send_chat","request_id":10,"text":"hi\nthere"}"#` (in the
  raw string, `\n` is the two-character JSON escape).
- `chat_posted`: `ChatPosted { message: ChatMessageDto { seq: 1, author: 1,
  author_name: "Ana".into(), text: "hi".into(), sent_at_server_ms: 49_000 } }`
  ↔ `r#"{"type":"chat_posted","message":{"seq":1,"author":1,"author_name":"Ana","text":"hi","sent_at_server_ms":49000}}"#`.

### 3. `app` (server)

`ports.rs`: add to `RoomEvent`:

```rust
/// A member posted a chat message (no revision: chat doesn't bump it).
ChatPosted { message: ChatMessage },
```

`send_chat.rs` (new), modeled on `submit_intent.rs` (same bounds, same
`new(rooms, clock, events)`):

```rust
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendChatError {
    #[error(transparent)] Room(#[from] RoomError),
    #[error(transparent)] Repository(#[from] RepositoryError),
}

/// Posts `text` from `by`, stamped with the server clock (read inside the
/// update), and tells every member, the sender included. Returns the room's
/// revision, which chat leaves unchanged (for the `accepted` reply).
pub async fn execute(&self, code: &RoomCode, by: MemberId, text: ChatText)
    -> Result<Revision, SendChatError>
{
    let outcome = self.rooms.update(code, |room| {
        let result = room.post_chat(by, text, self.clock.now()).map(|message| {
            self.events.publish(code, &RoomEvent::ChatPosted { message });
            room.revision()
        });
        (result, AfterUpdate::Keep)
    }).await?;
    Ok(outcome?)
}
```

Doctests, built like `SubmitIntent`'s: create (Ana) and join (Bo) with
`ManualClock::new(ServerInstant(50_000))`. Bo's chat "hi" returns
`Revision(1)`, and the last delivery goes to `[MemberId(1), MemberId(2)]`
with `ChatPosted { message }`, where `message.seq == ChatSeq(1)`,
`author == MemberId(2)`, `author_name` is "Bo", and `sent_at ==
ServerInstant(50_000)`. `# Errors`: `MemberId(9)` gets
`Err(SendChatError::Room(RoomError::NotAMember(MemberId(9))))` and nothing
is delivered (compare the delivery count before and after). `#[cfg(test)]`:
an unknown room gets `Repository(NotFound)`.

`mod.rs`: `pub mod send_chat;` (alphabetical, after `select_media`).

### 4. `app` (client)

`ports.rs`:
- `ServerEvent::Chat(ChatMessage)`, documented as "A chat message broadcast
  (any member's, this client's own included)."
- On `SessionGateway`, after `select_media`:

```rust
/// Queues a chat message. Its reply is `Accepted` (with the unchanged
/// room revision) or `Rejected`, like any request.
fn send_chat(&self, text: ChatText) -> impl Future<Output = Result<(), GatewayError>> + Send;
```

  Add the forwarding impls for `&P` and `Arc<P>`.

`testing/client.rs`: `GatewayCall::Chat(ChatText)` (after `SelectMedia`),
and `send_chat` records it: `ready(self.record(GatewayCall::Chat(text)))`.

`session.rs`:
- `ClientInput::Chat(ChatText)`, documented as "The user typed a chat
  message."
- `Notice::Chat(ChatMessage)`, documented as "A chat message arrived
  (this client's own come back this way too)."
- In `handle`, before `Tick`:

```rust
ClientInput::Server(ServerEvent::Chat(message)) => {
    match self.view.receive_chat(message.clone()) {
        Applied::Applied => Some(Notice::Chat(message)),
        Applied::Stale => None,
    }
}
ClientInput::Chat(text) => {
    self.gateway.send_chat(text).await?;
    self.pending.sent(); // its accepted/error is counted like any reply
    None
}
```

  `correct()` still runs after both. That's intended, so don't special-case
  it.
- Add `chat: vec![]` to the three `RoomViewParts` doctest literals.

`session/tests.rs`: add `chat: vec![]` to `parts()`. New tests (the
letters continue the table):
- `t_chat_is_sent_and_holds_correction_until_accepted`: start from
  `synced()`, then `player.set_status(status(0, false))`. Handle
  `ClientInput::Chat(ChatText::parse("hi")?)`: the notice is `None`,
  `gateway.calls() == [GatewayCall::Chat(..)]`, and `player.commands()`
  is empty. Then `Accepted { revision: Revision(4) }` →
  `player.commands() == [PlayerCommand::Pause]` (mirrors test `h`).
- `u_incoming_chat_is_a_notice_once`: start from `synced()`. A
  `ChatMessage { seq: ChatSeq(1), author: MemberId(1), author_name: Ana,
  text: "hi", sent_at: ServerInstant(50_000) }` as
  `ServerEvent::Chat` → `Some(Notice::Chat(msg))`,
  `view().chat() == [msg]`, and `view().revision() == Revision(4)`.
  The same input again → `None`, and the chat length is still 1.

### 5. `adapter-ws-server` (server)

`lib.rs`: add `pub send_chat: SendChat<R, C, Arc<Broadcaster>>,` to
`Handlers`, after `submit_intent`.

`mapping.rs`: pull the snapshot's inline closure out into
`fn chat_to_dto(m: &ChatMessage) -> ChatMessageDto` and use it in
`snapshot`. In `event_message`:
`RoomEvent::ChatPosted { message } => ServerMessage::ChatPosted { message: chat_to_dto(message) }`.

`connection.rs`:
- `Decision::Chat { request_id: u64, code: RoomCode, member: MemberId, text: &'a str }`.
- `decide_awaiting_hello`: add `| ClientMessage::SendChat { request_id, .. }`
  to the `HelloRequired` group. In `decide_ready`, add it to the
  `NotInRoom` group. In `decide_in_room`,
  `ClientMessage::SendChat { request_id, text } => Decision::Chat { request_id: *request_id, code: code.clone(), member, text: text.as_str() }`.
- `impl From<SendChatError> for RoomOutcomeError`, the same as the other two.
- New fn, mirroring `select`:

```rust
async fn chat<R, I, C>(handlers: &Handlers<R, I, C>, request_id: u64,
    code: &RoomCode, member: MemberId, text: &str) -> ServerMessage
where R: RoomRepository + Send + Sync, C: ServerClock + Send + Sync,
{
    let text = match ChatText::parse(text) {
        Ok(text) => text,
        Err(e) => return error(Some(request_id), ErrorCode::InvalidRequest, e.to_string()),
    };
    let outcome = handlers.send_chat.execute(code, member, text).await
        .map_err(RoomOutcomeError::from);
    playback_reply(request_id, outcome)
}
```

  `playback_reply` already maps `Ok(revision)` to `accepted`, and
  everything else (here only `NotAMember` or a repository error, which
  can't happen for a connection in a room) to `internal`. Don't rename
  it, and don't add arms.
- `handle_message`: `Decision::Chat { .. }` → `Step::reply(chat(..).await, state.clone())`.

`tests/rooms.rs`: in `start_with`, `submit_intent` gets `events.clone()`,
and a new field after it is
`send_chat: SendChat::new(rooms.clone(), clock.clone(), events),`. Add a
helper `fn chat(request_id: u64, text: &str) -> ClientMessage` and
`fn posted(seq: u64, author: u64, name: &str, text: &str, at: u64) -> ServerMessage`.
New tests:
1. `chat_is_accepted_then_broadcast_to_everyone`: use
   `start_with_clock`, then `room_with_item` (revision 1), then
   `clock.set(ServerInstant(51_000))`. Bo sends `chat(5, "  hi Ana ")`.
   Bo gets `accepted(5, 1)` and then `posted(1, 2, "Bo", "hi Ana", 51_000)`,
   and Ana gets the same `posted`. Then Ana sends `chat(6, "hello")`, and
   both see `posted(2, 1, "Ana", "hello", 51_000)` (Ana after
   `accepted(6, 1)`).
2. `chat_is_in_a_later_snapshot`: after one chat (drain the replies),
   `joiner(addr, "Cy")` → the `RoomJoined` snapshot's `chat` is exactly
   that one `ChatMessageDto`.
3. `invalid_chat_is_refused_without_broadcast`: Bo sends `chat(5, " \n ")`
   → `expect_error(.., Some(5), &ErrorCode::InvalidRequest)`, and
   `chat(6, &"a".repeat(2001))` → the same with `Some(6)`. Then Ana sends
   `chat(7, "ok")`. Bo's next message is `posted(1, 1, "Ana", "ok", 50_000)`,
   which shows that nothing was broadcast for the invalid ones and that
   seq 1 was not used up.
4. `chat_requires_hello_and_a_room`: before `hello`, `chat(1, "x")` →
   `HelloRequired` with `Some(1)`. After `hello` (use `ready(addr)`), it
   gets `NotInRoom` with `Some(2)`.

### 6. `adapter-ws-client` (client)

`mapping.rs`:
- `Outgoing::Chat(ChatText)` →
  `ClientMessage::SendChat { request_id, text: text.as_str().to_owned() }`.
  Add a row to `client_message_table`.
- `MappingError::Chat(#[from] ChatError)`.
- `pub(crate) fn chat_message(dto: &ChatMessageDto) -> Result<ChatMessage, MappingError>`:
  `seq: ChatSeq(dto.seq)`, `author: MemberId(dto.author)`,
  `author_name: DisplayName::parse(..)?`, `text: ChatText::parse(..)?`,
  `sent_at: ServerInstant(dto.sent_at_server_ms)`.
- `view_parts`: `chat: room.chat.iter().map(chat_message).collect::<Result<Vec<_>, _>>()?`.
  Update the doc comment (chat is mapped now). In `view_parts_maps_snapshot`,
  the expected parts get the matching `ChatMessage` (seq 1, author 1, "Ana",
  "hi", `ServerInstant(49_000)`).
- Unit test `chat_message_with_blank_text_is_an_error`:
  `matches!(chat_message(&dto_with_text("")), Err(MappingError::Chat(_)))`.

`connection.rs`, in `Wire::inbound`:
`ServerMessage::ChatPosted { message } => ServerEvent::Chat(mapping::chat_message(&message)?),`.
An unmappable message is a protocol violation, as everywhere else in this
adapter (Decisions, plan 007). That's intended.

`lib.rs`: `async fn send_chat(&self, text: ChatText) -> Result<(), GatewayError> { self.request(Outgoing::Chat(text), None).await }`.

`tests/gateway.rs`: `snapshot()` already has `chat: vec![]`; the only
literal to fix is the `RoomViewParts` one. New test `chat_goes_out_and_comes_back`: `joined(2)`, then
`gateway.send_chat(ChatText::parse("hi").unwrap())`. The server receives
`ClientMessage::SendChat { request_id: 2, text: "hi".into() }` and sends
`ChatPosted { message: ChatMessageDto { seq: 1, author: 1, author_name: "Ana", text: "hi", sent_at_server_ms: 50_000 } }`.
The next event is `ServerEvent::Chat(ChatMessage { .. })` with the mapped
values. In `violations_disconnect`, change the loop to `for case in 0..4` and the
match arms to `0` (bad JSON), `1` (unknown active item), `2` (welcome),
and `_` (a `ChatPosted` whose `text` is `""`). Every case still expects
`Disconnected`.

### 7. `bin-server` (server)

In `Handlers { .. }`: `submit_intent: SubmitIntent::new(rooms.clone(), clock.clone(), events.clone()),`,
then `send_chat: SendChat::new(rooms, clock.clone(), events),`, then
`server_time: ServerTime::new(clock)` as before. Struct-literal fields are
evaluated in written order, so the moves must come last.

### 8. `bin-client` (client)

`event_loop.rs`:
- `run` gets a parameter `chat_lines: &mut mpsc::Receiver<String>` after
  `player_events`. Before the loop, `let mut chat_open = true;`. Add a
  branch between player and tick:

```rust
line = chat_lines.recv(), if chat_open => match line {
    Some(line) => match ChatText::parse(&line) {
        Ok(text) => ClientInput::Chat(text),
        Err(ChatError::EmptyText) => continue, // a bare Enter
        Err(e) => {
            tracing::warn!("not sent: {e}");
            continue;
        }
    },
    None => {
        chat_open = false; // stdin closed: keep watching without chat
        continue;
    }
},
```

  Update the `biased` comment to read "shutdown, server, player, chat,
  tick".
- `pub fn print_chat(message: &ChatMessage)`:
  `println!("{}: {}", message.author_name, message.text.as_str());`.
  `report` gets the arm `Notice::Chat(message) => print_chat(message)`.
- Tests: the four existing calls get a chat receiver. Make one with
  `let (_chat_tx, mut chat_rx) = mpsc::channel(8);` and pass `&mut chat_rx`.
  Add `chat: vec![]` to `joined()`'s `RoomViewParts`. New tests:
  1. `typed_lines_are_sent_as_chat`: send `"hi"`, `"   "`, and
     `"a".repeat(2001)` into the chat channel, then run with tick `HOUR`
     and shutdown `tokio::time::sleep(100 ms)` → `Ok(Interrupted)`.
     Exactly one `GatewayCall::Chat` is recorded, and it equals
     `GatewayCall::Chat(ChatText::parse("hi").unwrap())`.
  2. `stdin_closing_keeps_the_session`: drop the chat sender, then run
     with shutdown `sleep(50 ms)` → `Ok(Ending::Interrupted)` (not
     `PlayerClosed` and not an error).

`main.rs`:

```rust
/// How many typed lines may wait for the loop.
const CHAT_BUFFER: usize = 16;

/// Lines typed on stdin, read on a dedicated thread: tokio's stdin can't
/// cancel a pending read, which would hold up shutdown until Enter. The
/// thread is never joined; the process exits around it. The channel ends
/// at EOF or on a read error (invalid UTF-8).
fn stdin_lines() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel(CHAT_BUFFER);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    rx
}
```

In `watch`, after the "in the room with" log: print the history with
`for message in session.view().chat() { event_loop::print_chat(message); }`,
and change the playback hint log to also say
`"type a line and press Enter to chat"`. Then
`let mut chat_lines = stdin_lines();` and pass `&mut chat_lines` to
`event_loop::run`. Update the module doc's last sentence: "Playback is
controlled in the mpv window; chat is typed here."

### 9. `bin-e2e` (both)

- `start_with_clock`: the same `Handlers` change as `tests/rooms.rs`.
- Helper `async fn next(client: &mut Client) -> ServerEvent` (5 s
  timeout, like `pump`, but without handling the event).
- New step `bo_chats(ana, bo)`, run between `bo_pauses` and `both_leave`
  in `two_clients_stay_in_step`:

```rust
let text = ChatText::parse("hi Ana").unwrap();
assert_eq!(bo.session.handle(ClientInput::Chat(text.clone())).await.unwrap(), None);
let message = ChatMessage { seq: ChatSeq(1), author: MemberId(2),
    author_name: name("Bo"), text, sent_at: ServerInstant(60_000) };
assert_eq!(pump(bo, 1).await, vec![ServerEvent::Accepted { revision: Revision(4) }]);
for client in [&mut *bo, &mut *ana] {
    let event = next(client).await;
    assert_eq!(event, ServerEvent::Chat(message.clone()));
    let notice = client.session.handle(ClientInput::Server(event)).await.unwrap();
    assert_eq!(notice, Some(Notice::Chat(message.clone())));
    assert_eq!(client.session.view().chat(), [message.clone()]);
    assert_eq!(client.player.take_commands(), Vec::<PlayerCommand>::new());
}
```

  `pump` asserts `Ok(None)`, so it can't take the chat event. That's why
  the step uses `next`. Don't loosen `pump`. Server time 60,000 comes
  from `bo_pauses` advancing it by 10 s. The revision stays 4, so
  `both_leave`'s `Revision(5)` is still right.

## Acceptance checks

Beyond `scripts/check.sh` passing:
- `cargo test -p protocol`: `send_chat` and `chat_posted` fixtures pass.
- `cargo test -p domain`: the `receive_chat` doctest and `chat_is_capped`
  pass.
- `cargo test -p app`: the `SendChat` doctests (success and `NotAMember`),
  the unknown-room test, and session tests `t` and `u` pass.
- `cargo test -p adapter-ws-server`: the four new tests pass.
- `cargo test -p adapter-ws-client`: `chat_goes_out_and_comes_back`, the
  new violation case, the updated `view_parts_maps_snapshot`, and the
  blank-text mapping test pass.
- `cargo test -p bin-client`: the two new event-loop tests pass.
- `cargo test -p bin-e2e`: `two_clients_stay_in_step` (with `bo_chats`)
  passes.
- `git diff --stat` touches only the files listed above. `grep -rn
  PROTOCOL_VERSION crates/protocol/src/lib.rs` still shows `= 1`.
- Manual (the verifier, needs mpv): start `cargo run -p bin-server`, then
  two clients on one file, each with `--mpv-arg=--ao=null`. Lines typed
  in either terminal print as `Name: text` in both, and Ctrl-C exits
  promptly without pressing Enter.

## Out of scope

- Chat over the video (mpv `show-text`, a `MediaPlayer` port method). That
  is a follow-up the user chose to split off.
- The egui UI, typing indicators, editing or deleting messages, and rate
  limiting or flood protection.
- `add_media` on the wire, reconnecting (Open question 6), and resync.
- Any change to `domain::chat`, `Room`, `ErrorCode`, or `PROTOCOL_VERSION`.
- Docs (the verifier updates architecture.md: the Wire protocol, the
  Behaviors table, the Ports, and the decisions above).

## Risks / notes for the implementer

- **New enum variants break exhaustive matches.** These are known and
  listed: `ClientMessage` (the three `decide_*` fns), `ServerMessage`
  (`Wire::inbound`), `RoomEvent` (`event_message`), `ServerEvent` and
  `ClientInput` (`ClientSession::handle`), `Notice` (`report`), and
  `Outgoing` (`client_message`). If `cargo check --workspace --tests`
  names another, it's a plan gap: stop and report it rather than
  improvising.
- **Every `RoomViewParts { .. }` literal needs `chat`** (13 sites: 5 in
  `view.rs`, 3 doctests in `session.rs`, 1 in `session/tests.rs`, 1 in
  `event_loop.rs`, 1 in `gateway.rs`, and 2 in ws-client `mapping.rs`,
  one built from the snapshot and one in a test). Doctests only fail
  under `cargo test --doc`, so run the full suite.
- **Field order in the `Handlers` literals:** a value moved into an
  earlier field can't be used by a later one. Clone in all but the last
  use.
- **`continue` inside the `select!` branch** is correct: it skips
  `handle` for that iteration. Don't restructure the loop around it.
- **Don't treat a closed chat channel as the end of the session.** Running
  the client with stdin redirected from `/dev/null` must keep working.
- If the e2e step sees `Rejected` instead of `Accepted`, check that
  `decide_in_room` routes `SendChat` to `Decision::Chat`, not to the
  `NotInRoom` group, before suspecting the session.
- If clippy pedantic flags something in the sketches (for example
  `must_use_candidate`, or `needless_pass_by_value` on `chat_message`),
  apply its suggestion as long as the behavior doesn't change, and list it
  as a deviation.

## Routing log
- **Implementer:** `plan-implementer` agent, one round-trip (no
  follow-up needed). About 147k tokens, 38 tool uses, about 212 s.
- **Deviations:** two clippy-driven rewrites that keep the behavior the
  same. In `event_loop.rs`, the chat branch's `match line { Some/None }`
  became `if let … else` (`single_match_else`). In `bin-e2e`,
  `[message.clone()]` became `std::slice::from_ref(&message)` (redundant
  clone). There was no scope creep, no new `#[allow]`/`#[expect]`, and
  nothing changed outside "Files to touch". The plan's exhaustive-match
  list was complete this time (the lesson from plan 011 paid off).
- **Verification (re-run by the verifier):** `scripts/check.sh` passed
  (fmt, clippy, 319 tests passed with 1 ignored, deps), and
  `PROTOCOL_VERSION` is still 1. The verifier read every hunk against its
  step. The manual check was headless (`--vo=null --ao=null`, a 30 s
  ffmpeg test clip): a passphrase-protected server, Ana creating, and Bo
  joining. Lines fed to each client's stdin printed as `Name: text` in
  both terminals, and a blank line was not sent. With the stdin reader
  blocked on an open FIFO, Ctrl-C exited 0 in about 30 ms, and no mpv
  was left running.
- **Not run:** a hand test with visible mpv windows, and a test over the
  NZ link.
- **Docs:** architecture.md records the chat decisions (wire shape,
  `accepted` reply, pending counting, `RoomView` chat ordering, the stdin
  thread). The status line, Roadmap, Behaviors, Domain model (RoomView),
  Ports, Crate layout, and Wire protocol sections are updated.
