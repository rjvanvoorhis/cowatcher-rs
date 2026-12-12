# 001 — Host a room (server, end to end)

## Context / why

First feature: a person connects to the server over a WebSocket, says hello,
and creates ("hosts") a room. The server answers with the room's join code, the
host's member id, and a snapshot of the room. When that connection closes, the
host leaves the room and the (then empty) room is deleted.

The room model is built in full now, because the user asked for it: a room has
**members, a bounded chat history, a list of available media, and an optional
active media item** that carries a `PlaybackState`. Only creating and leaving
are wired to the network in this plan; the other room operations are pure
`domain` methods, tested, and wired by later features.

Decisions already made with the user (do not revisit):

1. **The creator is the host.** Only the host adds available media and picks
   the active item. Every member may play/pause/seek and chat (those intents are
   a later feature). **If the host leaves, host passes to the longest-present
   remaining member.**
2. **Chat history keeps the last 500 messages**, in memory. Sequence numbers
   keep counting after old messages drop off.
3. **A room has a list of media, not one file.** This replaces
   `docs/architecture.md`'s "room is created with one `MediaFingerprint`". A
   `MediaItem` is identified by its `MediaFingerprint` (opaque string computed
   by clients; no duplicates within a room). `PlaybackState` belongs to the
   active item, and its duration is that item's duration.
4. **Rooms are ephemeral and in memory.** The production room store is
   `app::testing::InMemoryRooms` (pure std, no infrastructure), wired in
   `bin-server`. Same reasoning as an in-process cache.

What exists today: `crates/domain` with `time` (`Millis(pub u64)` with
`saturating_add` and `Display` "`{n}ms`"; `ServerInstant(pub u64)` with
`saturating_since`) and `playback` (`PlaybackState::{paused, playing,
duration, phase, position_at, is_at_end, play, pause, seek}`, `Phase`,
`PlaybackError::{ZeroDuration, PastEnd, AtEnd}`). Read
`crates/domain/src/playback.rs` once for the doc/test style to copy; do not
change it.

Verified facts (from compiling probes against these exact versions; do not
re-derive):

- **axum 0.8.9** with feature `ws`: `axum::extract::ws::{WebSocketUpgrade,
  WebSocket, Message}`. `Message::Text` holds an `axum::extract::ws::Utf8Bytes`:
  read it with `text.as_str()`, build one with `Message::Text(string.into())`.
  `socket.recv().await -> Option<Result<Message, axum::Error>>`,
  `socket.send(msg).await -> Result<(), axum::Error>`. A generic handler works:
  `Router::new().route("/ws", get(ws_handler::<R, I>)).with_state(Arc::new(..))`
  with `async fn ws_handler<R, I>(ws: WebSocketUpgrade, State(state):
  State<Arc<Handlers<R, I>>>) -> Response { ws.on_upgrade(move |socket|
  connection(socket, state)) }`. axum answers pings itself.
- **tokio-tungstenite 0.30** as the test client:
  `tokio_tungstenite::connect_async(format!("ws://{addr}/ws")).await` gives
  `(stream, response)`; with `futures_util::{SinkExt, StreamExt}` (features
  `sink`, `std`), `stream.send(tokio_tungstenite::tungstenite::Message::Text(s.into()))`
  and `stream.next().await`. Its `Message::Text` also holds a `Utf8Bytes`
  (`.as_str()`).
- **rand 0.10**: `let mut rng = rand::rng();` and `rng.random_range(0..n)`
  **requires `use rand::RngExt;`** (not `Rng`; that changed in 0.10).
  `ThreadRng` is not `Send`: use it only inside a sync fn.
- **Async port with a closure method** compiles, is `Send`, and works through
  `&T` and `Arc<T>` forwarding impls (sketch in step 2.2).
- **Clippy pedantic `unused_async`** fires on an `async fn` with no `.await`.
  In-memory port impls therefore return `std::future::ready(..)` from a plain
  `fn` instead of being `async fn`.
- **This cargo warns about unused dependencies and unused workspace
  dependencies.** List only what a crate actually uses. A dev-dependency used
  only in doctests (tokio in `app`) is *not* flagged.

## Files to touch (and nothing else)

| Path | Crate / layer | Side |
|---|---|---|
| `Cargo.toml` (root) | workspace: add `[workspace.dependencies]` entries | — |
| `crates/domain/Cargo.toml` | domain | shared (no change expected; touch only if needed) |
| `crates/domain/src/lib.rs` | domain: register modules | shared |
| `crates/domain/src/ids.rs` (new) | domain: `RoomCode`, `MemberId` | shared |
| `crates/domain/src/member.rs` (new) | domain: `DisplayName`, `Member`, `MemberError` | shared |
| `crates/domain/src/media.rs` (new) | domain: `MediaFingerprint`, `MediaTitle`, `MediaItem`, `MediaError` | shared |
| `crates/domain/src/chat.rs` (new) | domain: `ChatText`, `ChatSeq`, `ChatMessage`, `ChatHistory`, `ChatError` | shared |
| `crates/domain/src/room.rs` (new) | domain: `Room`, `ActiveMedia`, `Revision`, `Departure`, `RoomError` | shared |
| `crates/app/**` (new crate) | app: `server::ports`, `server::create_room`, `server::leave_room`, `testing` | server |
| `crates/protocol/**` (new crate) | protocol: wire DTOs, `PROTOCOL_VERSION` | shared |
| `crates/adapter-ws-server/**` (new crate) | adapter: axum WebSocket, drives `CreateRoom`/`LeaveRoom` | server |
| `crates/bin-server/**` (new crate) | composition root, binary `cowatcher-server` | server |

**New ports** (all in `app::server::ports`): `RoomRepository`, `IdGenerator`.
No others: no `Clock`/`ServerClock` (nothing in this feature reads the time),
no `RoomEvents` (nothing is broadcast yet; a room only ever has its host).

**New protocol messages:** client `hello`, `create_room`; server `welcome`,
`room_created`, `error`. Exactly as specified in step 3.

**New dependency edges:** `app -> domain`; `adapter-ws-server -> app, domain,
protocol`; `bin-server -> app, domain, adapter-ws-server`. External crates:
`domain` none new; `app` `thiserror` (+ dev `tokio`); `protocol` `serde`
(+ dev `serde_json`). Nothing else.

**Do NOT modify:** `crates/domain/src/playback.rs`, `crates/domain/src/time.rs`,
`scripts/check-deps.py`, `CLAUDE.md`, `docs/architecture.md` (the verifier
updates docs), anything under `.claude/`.

## Steps

General rules for every step: doctests first on each public item (success, and
each error in an `# Errors` section, asserting the exact variant); `#[must_use]`
on pure getters/constructors; error enums derive `Debug, Clone, PartialEq, Eq,
thiserror::Error`; no `unwrap`/`expect` outside tests except where this plan
says so; run `cargo test -p <crate>` and `cargo clippy -p <crate>
--all-targets` after each crate.

### Step 1 — domain (shared). One module at a time, in this order.

All text validation: **trim first**, then check. Lengths count `chars()`, not
bytes. Store the trimmed value.

**1.1 `ids.rs`**

```rust
pub struct RoomCode(String);            // private; canonical uppercase, 6 chars
impl RoomCode {
    pub const ALPHABET: &'static str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"; // 32 chars; no I, O, 0, 1
    pub const LEN: usize = 6;
    pub fn parse(input: &str) -> Result<RoomCode, RoomCodeError>;
    pub fn from_alphabet_indices(indices: [usize; RoomCode::LEN]) -> RoomCode; // each index % 32; infallible
    pub fn as_str(&self) -> &str;
}
impl Display for RoomCode   // the code itself, e.g. "K7Q2XM"
pub enum RoomCodeError {
    #[error("{0:?} is not allowed in a room code")] InvalidChar(char),
    #[error("a room code has 6 characters, found {found}")] WrongLength { found: usize },
}
#[derive(.., Copy, Hash, PartialOrd, Ord)] pub struct MemberId(pub u64);
impl Display for MemberId   // the number
```

`parse`: drop every `'-'` and every whitespace char, ASCII-uppercase the rest;
then check characters (first char not in `ALPHABET` -> `InvalidChar(c)`, the
uppercased char), then length (`WrongLength { found }` = remaining char count).
So `"k7q-2xm"` -> `"K7Q2XM"`; `"!!"` -> `InvalidChar('!')`; `"K7Q2X"` ->
`WrongLength { found: 5 }`; `"K7Q2X0"` -> `InvalidChar('0')`.
`RoomCode` derives `Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord`.

**1.2 `member.rs`**

```rust
pub struct DisplayName(String);   // private
impl DisplayName { pub const MAX_CHARS: usize = 32; pub fn parse(input: &str) -> Result<Self, MemberError>; pub fn as_str(&self) -> &str; }
impl Display for DisplayName
#[derive(Debug, Clone, PartialEq, Eq)] pub struct Member { pub id: MemberId, pub name: DisplayName }  // plain data
pub enum MemberError {
    #[error("display name is empty")] EmptyName,
    #[error("display name contains a control character")] NameControlChar,
    #[error("display name has {len} characters; the maximum is {max}")] NameTooLong { len: usize, max: usize },
}
```
Check order after trim: empty, control char (`char::is_control`), length.

**1.3 `media.rs`**

```rust
pub struct MediaFingerprint(String); // MAX_CHARS = 128; every char is_ascii_graphic()
pub struct MediaTitle(String);       // MAX_CHARS = 200; no control chars
pub struct MediaItem { fingerprint: MediaFingerprint, title: MediaTitle, duration: Millis } // private
impl MediaItem {
    pub fn new(fingerprint: MediaFingerprint, title: MediaTitle, duration: Millis) -> Result<Self, MediaError>;
    pub fn fingerprint(&self) -> &MediaFingerprint; pub fn title(&self) -> &MediaTitle; pub fn duration(&self) -> Millis;
}
pub enum MediaError {
    #[error("media fingerprint is empty")] EmptyFingerprint,
    #[error("media fingerprint contains {0:?}; only visible ASCII is allowed")] FingerprintInvalidChar(char),
    #[error("media fingerprint has {len} characters; the maximum is {max}")] FingerprintTooLong { len: usize, max: usize },
    #[error("media title is empty")] EmptyTitle,
    #[error("media title contains a control character")] TitleControlChar,
    #[error("media title has {len} characters; the maximum is {max}")] TitleTooLong { len: usize, max: usize },
    #[error("media duration must be greater than zero")] ZeroDuration,
}
```
Both newtypes: `parse(&str)`, `as_str()`, `Display`; derive `Debug, Clone,
PartialEq, Eq, Hash`. Check order after trim: empty, char rule, length.
`MediaItem` derives `Debug, Clone, PartialEq, Eq`.

**1.4 `chat.rs`**

```rust
pub struct ChatText(String);  // MAX_CHARS = 2000; trimmed, non-empty; newlines allowed (no control-char rule)
#[derive(.., Copy, Hash, PartialOrd, Ord)] pub struct ChatSeq(pub u64);  // Display: the number
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage { pub seq: ChatSeq, pub author: MemberId, pub author_name: DisplayName, pub text: ChatText, pub sent_at: ServerInstant }
pub const CHAT_HISTORY_CAPACITY: NonZeroUsize = /* 500 */;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHistory { capacity: NonZeroUsize, messages: VecDeque<ChatMessage>, next_seq: ChatSeq }
impl ChatHistory {
    pub fn new(capacity: NonZeroUsize) -> Self;                  // empty; next_seq = ChatSeq(1)
    pub fn push(&mut self, author: &Member, text: ChatText, at: ServerInstant) -> ChatMessage; // returns a clone of the stored message
    pub fn messages(&self) -> impl Iterator<Item = &ChatMessage> + '_;  // oldest first
    pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool; pub fn capacity(&self) -> NonZeroUsize;
}
pub enum ChatError {
    #[error("chat message is empty")] EmptyText,
    #[error("chat message has {len} characters; the maximum is {max}")] TextTooLong { len: usize, max: usize },
}
```
`push` copies the author's current name into `author_name` (history must
survive the author leaving), assigns `next_seq`, increments it, pushes to the
back, and pops the front while `len > capacity`. Sequence numbers never reset
or repeat. For the constant: `NonZeroUsize::new(500).unwrap()` is allowed here
(const-evaluated; comment it as such) — or any other panic-free const form.

**1.5 `room.rs`**

```rust
pub const MAX_MEMBERS: usize = 16;
pub const MAX_MEDIA_ITEMS: usize = 100;
#[derive(.., Copy, Hash, PartialOrd, Ord)] pub struct Revision(pub u64);  // Display: the number

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMedia { fingerprint: MediaFingerprint, playback: PlaybackState }  // private; accessors fingerprint(), playback()

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Departure {
    Left,                         // a non-host member left
    HostPassed { to: MemberId },  // the host left; `to` is now host
    LastMember,                   // the only member asked to leave: room NOT changed; the caller closes the room
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    code: RoomCode,
    host: MemberId,
    members: Vec<Member>,          // join order; never empty
    media: Vec<MediaItem>,         // order added; fingerprints unique; len <= MAX_MEDIA_ITEMS
    active: Option<ActiveMedia>,   // fingerprint always one of `media`
    chat: ChatHistory,
    revision: Revision,
}

pub enum RoomError {
    #[error("member {0} is not in the room")] NotAMember(MemberId),
    #[error("member {0} is not the host")] NotHost(MemberId),
    #[error("member {0} is already in the room")] AlreadyMember(MemberId),
    #[error("the room is full ({max} members)")] RoomFull { max: usize },
    #[error("media {0} is already in the room")] DuplicateMedia(MediaFingerprint),
    #[error("a room holds at most {max} media items")] TooManyMedia { max: usize },
    #[error("media {0} is not in the room")] UnknownMedia(MediaFingerprint),
    #[error(transparent)] Playback(#[from] PlaybackError),
}
```

Methods (every mutator leaves the room completely unchanged on error, revision
included — test that):

| Method | Errors (checked in this order) | Effect | Revision |
|---|---|---|---|
| `create(code, host: Member, media: Vec<MediaItem>) -> Result<Room, RoomError>` | `TooManyMedia` if `media.len() > MAX_MEDIA_ITEMS`; `DuplicateMedia(fp)` for the first repeated fingerprint | members = [host], host = host.id, active None, chat = `ChatHistory::new(CHAT_HISTORY_CAPACITY)` | starts at `Revision(0)` |
| `admit(&mut self, member: Member) -> Result<(), RoomError>` | `AlreadyMember(id)`; `RoomFull { max }` if already `MAX_MEMBERS` | append to members | +1 |
| `remove_member(&mut self, id) -> Result<Departure, RoomError>` | `NotAMember(id)` | only member -> `LastMember`, **no change**; else remove; if it was the host, host = first remaining member (longest present) -> `HostPassed { to }`; else `Left` | +1 (0 for `LastMember`) |
| `add_media(&mut self, by: MemberId, item: MediaItem) -> Result<(), RoomError>` | `NotAMember(by)`; `NotHost(by)`; `DuplicateMedia`; `TooManyMedia` | append | +1 |
| `select_media(&mut self, by: MemberId, fingerprint: Option<&MediaFingerprint>) -> Result<(), RoomError>` | `NotAMember(by)`; `NotHost(by)`; `UnknownMedia(fp.clone())` | `Some(fp)` equal to the current active -> no change; `Some(fp)` otherwise -> active = that item, `PlaybackState::paused(Millis(0), item.duration())?`; `None` -> clear (no change if already none) | +1 only if something changed |
| `post_chat(&mut self, by: MemberId, text: ChatText, at: ServerInstant) -> Result<ChatMessage, RoomError>` | `NotAMember(by)` | `chat.push(member, text, at)` | 0 (chat has its own seq) |

Accessors: `code() -> &RoomCode`, `host() -> MemberId`, `members() -> &[Member]`,
`member(id) -> Option<&Member>`, `is_member(id) -> bool`, `media() -> &[MediaItem]`,
`active() -> Option<&ActiveMedia>`, `chat() -> &ChatHistory`,
`revision() -> Revision`.

`PlaybackState::paused` cannot fail for a `MediaItem` (duration > 0); the `?`
plus `RoomError::Playback` keeps it panic-free. Do not `expect` it.

**1.6 `lib.rs`**: `pub mod chat; pub mod ids; pub mod media; pub mod member;
pub mod playback; pub mod room; pub mod time;` (alphabetical).

**1.7 domain `#[cfg(test)]` tables** (in addition to doctests):
- Length boundaries at max and max+1 for `DisplayName` (32), `MediaTitle`
  (200), `MediaFingerprint` (128), `ChatText` (2000); and that a multi-byte
  name of exactly 32 `'é'` is accepted (chars, not bytes).
- `RoomCode::parse` table: `"K7Q2XM"` ok, `"k7q-2xm"` -> `"K7Q2XM"`,
  `" K7Q 2XM "` -> `"K7Q2XM"`, `"!!"`, `"K7Q2X"`, `"K7Q2XMM"`, `"K7Q2X0"`,
  `"K7Q2XI"`; and `from_alphabet_indices([0, 1, 2, 3, 4, 31])` -> `"ABCDE9"`,
  `[32, 33, 0, 0, 0, 0]` -> `"ABAAAA"`.
- `ChatHistory` with capacity 500: push 501 -> `len() == 500`, first message
  seq 2, last seq 501; push one more -> first seq 3.
- `Room` boundaries: create with 100 media ok / 101 `TooManyMedia`; admit up to
  16 members ok / 17th `RoomFull { max: 16 }`.
- Host handover: host A, admit B then C; remove A -> `HostPassed { to: B }`,
  `host() == B`; remove C -> `Left`; remove B -> `LastMember` and B is still a
  member.
- Revision table: one row per row of the methods table above, including the
  "0" cases and an error case per mutator.

### Step 2 — app (server). New crate `crates/app`.

`Cargo.toml`: package `app`, workspace package fields, `[lints] workspace = true`;
`[dependencies] domain.workspace = true`, `thiserror.workspace = true`;
`[dev-dependencies] tokio = { workspace = true, features = ["rt", "macros"] }`.

Layout: `src/lib.rs` (`pub mod server; pub mod testing;` plus a crate doc
comment), `src/server/mod.rs` (`pub mod create_room; pub mod leave_room; pub
mod ports;`), `src/server/ports.rs`, `src/server/create_room.rs`,
`src/server/leave_room.rs`, `src/testing.rs`.

**2.1 `ports.rs`**

```rust
pub trait IdGenerator {
    fn room_code(&self) -> RoomCode;
    fn member_id(&self) -> MemberId;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterUpdate { Keep, Delete }

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RepositoryError {
    #[error("room code {0} is already taken")] CodeTaken(RoomCode),
    #[error("no room with code {0}")] NotFound(RoomCode),
}

pub trait RoomRepository {
    /// Stores a new room under its code. `CodeTaken` if one exists.
    fn insert(&self, room: Room) -> impl Future<Output = Result<(), RepositoryError>> + Send;
    /// Runs `f` on the stored room atomically (no other update interleaves),
    /// then keeps or deletes the room as `f` says. `NotFound` if absent.
    fn update<T, F>(&self, code: &RoomCode, f: F) -> impl Future<Output = Result<T, RepositoryError>> + Send
    where T: Send, F: FnOnce(&mut Room) -> (T, AfterUpdate) + Send;
}
```

**2.2 Forwarding impls** — both traits get `impl<P: Trait + Sync> Trait for &P`
and `impl<P: Trait + Send + Sync> Trait for Arc<P>`, each method delegating
with `(**self).method(..)`. Verified shape for `update`:

```rust
impl<P: RoomRepository + Send + Sync> RoomRepository for Arc<P> {
    fn insert(&self, room: Room) -> impl Future<Output = Result<(), RepositoryError>> + Send { (**self).insert(room) }
    fn update<T, F>(&self, code: &RoomCode, f: F) -> impl Future<Output = Result<T, RepositoryError>> + Send
    where T: Send, F: FnOnce(&mut Room) -> (T, AfterUpdate) + Send { (**self).update(code, f) }
}
```

**2.3 `create_room.rs`**

```rust
pub const MAX_CODE_ATTEMPTS: usize = 8;
#[derive(Debug, Clone, PartialEq, Eq)] pub struct CreateRoomRequest { pub host_name: DisplayName, pub media: Vec<MediaItem> }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct CreatedRoom { pub host: MemberId, pub room: Room }
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CreateRoomError {
    #[error(transparent)] Room(#[from] RoomError),
    #[error("no free room code after {attempts} attempts")] NoFreeCode { attempts: usize },
    #[error(transparent)] Repository(#[from] RepositoryError),
}
pub struct CreateRoom<R, I> { rooms: R, ids: I }
impl<R: RoomRepository + Sync, I: IdGenerator + Sync> CreateRoom<R, I> {
    pub fn new(rooms: R, ids: I) -> Self;
    pub async fn execute(&self, request: CreateRoomRequest) -> Result<CreatedRoom, CreateRoomError>;
}
```
`execute`: mint the host's `MemberId` once; then up to `MAX_CODE_ATTEMPTS`
times: mint a code, `Room::create(code, host.clone(), request.media.clone())?`
(a `RoomError` returns immediately, nothing stored), `insert(room.clone())`;
`Ok` -> return `CreatedRoom`; `Err(CodeTaken(_))` -> next attempt; any other
error -> return it. After the loop, `NoFreeCode { attempts: MAX_CODE_ATTEMPTS }`.

**2.4 `leave_room.rs`**

```rust
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeaveRoomError { #[error(transparent)] Room(#[from] RoomError), #[error(transparent)] Repository(#[from] RepositoryError) }
pub struct LeaveRoom<R> { rooms: R }
impl<R: RoomRepository + Sync> LeaveRoom<R> {
    pub fn new(rooms: R) -> Self;
    /// `Departure::LastMember` means the room was closed (deleted).
    pub async fn execute(&self, code: &RoomCode, member: MemberId) -> Result<Departure, LeaveRoomError>;
}
```
Body: one `update` whose closure maps `Ok(Departure::LastMember)` to
`(Ok(LastMember), AfterUpdate::Delete)` and anything else to `(result, Keep)`;
then `Ok(outcome?)` after `?` on the repository error.

**2.5 `testing.rs`** (public; also used in production by `bin-server`)

- `InMemoryRooms`: `#[derive(Default)]`, `Mutex<HashMap<RoomCode, Room>>`.
  `new()`, `len()`, `is_empty()`, `get(&RoomCode) -> Option<Room>` (clone).
  Implements `RoomRepository` with plain `fn`s returning
  `std::future::ready(result)` (not `async fn`: see `unused_async` above). Lock
  with `.lock().unwrap_or_else(std::sync::PoisonError::into_inner)`. `update`
  runs the closure while holding the lock, then removes the entry if
  `AfterUpdate::Delete`.
- `SequentialIds`: `#[derive(Default)]`; member ids from an `AtomicU64`
  starting at 1 (`fetch_add(1, Ordering::Relaxed) + 1`); room codes first from a
  `Mutex<VecDeque<RoomCode>>` given to `with_codes(impl IntoIterator<Item =
  RoomCode>)`, then from an `AtomicU64` counter `n` starting at 0, encoded as 6
  base-32 digits, most significant first, via `RoomCode::from_alphabet_indices`
  (so 0 -> `"AAAAAA"`, 1 -> `"AAAAAB"`, 32 -> `"AAAABA"`). For the
  `u64 -> usize` digit, use `usize::try_from(n % 32).unwrap_or_default()` (always
  fits) to satisfy pedantic cast lints.

**2.6 app tests**
- Doctest on `CreateRoom::execute` (happy path: host "Ana", one media item;
  room code `"AAAAAA"`, host `MemberId(1)`, room stored) and on
  `LeaveRoom::execute` (create, then leave -> `LastMember`, store empty). Async
  doctest shape:
  ```rust
  /// # #[tokio::main(flavor = "current_thread")]
  /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
  /// ...
  /// # Ok(()) }
  ```
- `#[cfg(test)]` with `#[tokio::test]`: code collision retries (pre-insert a
  room `"AAAAAA"`; `SequentialIds::new()` -> created room gets `"AAAAAB"`);
  `NoFreeCode { attempts: 8 }` (pre-insert `"K7Q2XM"`, `with_codes` that code 8
  times); duplicate media -> `Room(DuplicateMedia(..))` and nothing stored;
  leave unknown room -> `Repository(NotFound(..))`; leave as non-member ->
  `Room(NotAMember(..))` and room kept; host leaves with another member present
  (admit via `rooms.update(.., |r| (r.admit(m), AfterUpdate::Keep))`) ->
  `HostPassed`, room kept.

### Step 3 — protocol (shared). New crate `crates/protocol`.

`Cargo.toml`: package `protocol`, workspace fields, lints;
`[dependencies] serde.workspace = true`; `[dev-dependencies] serde_json.workspace = true`.
Everything in `src/lib.rs`. All types derive `Debug, Clone, PartialEq, Eq,
Serialize, Deserialize`. Field order below **is** the wire order; keep it.

```rust
pub const PROTOCOL_VERSION: u32 = 1;

#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello { protocol_version: u32 },
    CreateRoom { request_id: u64, display_name: String, media: Vec<MediaItemDto> },
}

#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Welcome { protocol_version: u32 },
    RoomCreated { request_id: u64, member_id: u64, room: RoomSnapshot },
    Error { request_id: Option<u64>, code: ErrorCode, message: String },
}

#[serde(rename_all = "snake_case")]
pub enum ErrorCode { UnsupportedVersion, HelloRequired, MalformedMessage, InvalidRequest, AlreadyInRoom, Internal }

pub struct MediaItemDto { pub fingerprint: String, pub title: String, pub duration_ms: u64 }
pub struct MemberDto { pub id: u64, pub display_name: String }
pub struct RoomSnapshot {
    pub code: String, pub host: u64, pub revision: u64,
    pub members: Vec<MemberDto>, pub media: Vec<MediaItemDto>,
    pub active: Option<ActiveMediaDto>, pub chat: Vec<ChatMessageDto>,
}
pub struct ActiveMediaDto { pub fingerprint: String, pub playback: PlaybackDto }
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PlaybackDto { Paused { at_ms: u64 }, Playing { from_ms: u64, since_server_ms: u64 } }
pub struct ChatMessageDto { pub seq: u64, pub author: u64, pub author_name: String, pub text: String, pub sent_at_server_ms: u64 }
```

Tests (`#[cfg(test)]` in `lib.rs`): for each fixture, assert
`serde_json::to_string(&value)? == FIXTURE` **and**
`serde_json::from_str::<T>(FIXTURE)? == value`:

| Value | Exact JSON |
|---|---|
| `ClientMessage::Hello { protocol_version: 1 }` | `{"type":"hello","protocol_version":1}` |
| `ClientMessage::CreateRoom { request_id: 7, display_name: "Ana", media: [ { "sha256:abc", "Movie", 5400000 } ] }` | `{"type":"create_room","request_id":7,"display_name":"Ana","media":[{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}]}` |
| `ServerMessage::Welcome { protocol_version: 1 }` | `{"type":"welcome","protocol_version":1}` |
| `ServerMessage::RoomCreated { request_id: 7, member_id: 1, room: { code "K7Q2XM", host 1, revision 0, members [ {1, "Ana"} ], media [ same item ], active Some({ "sha256:abc", Playing { from_ms: 1000, since_server_ms: 50000 } }), chat [ { seq 1, author 1, "Ana", "hi", sent_at_server_ms 49000 } ] } }` | `{"type":"room_created","request_id":7,"member_id":1,"room":{"code":"K7Q2XM","host":1,"revision":0,"members":[{"id":1,"display_name":"Ana"}],"media":[{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}],"active":{"fingerprint":"sha256:abc","playback":{"state":"playing","from_ms":1000,"since_server_ms":50000}},"chat":[{"seq":1,"author":1,"author_name":"Ana","text":"hi","sent_at_server_ms":49000}]}}` |
| `ActiveMediaDto { "sha256:abc", Paused { at_ms: 0 } }` | `{"fingerprint":"sha256:abc","playback":{"state":"paused","at_ms":0}}` |
| `ServerMessage::Error { request_id: None, code: HelloRequired, message: "send hello first" }` | `{"type":"error","request_id":null,"code":"hello_required","message":"send hello first"}` |

Plus: `{"type":"nope"}` fails to parse as `ClientMessage`;
`{"type":"hello"}` (missing field) fails. A doc comment on
`PROTOCOL_VERSION` points to the `wire-protocol` skill's compatibility rules.

### Step 4 — adapter-ws-server (server). New crate `crates/adapter-ws-server`.

`Cargo.toml` `[dependencies]`: `app`, `domain`, `protocol` (workspace),
`axum = { workspace = true, features = ["ws"] }`, `serde_json.workspace = true`,
`tracing.workspace = true`. `[dev-dependencies]`: `tokio = { workspace = true,
features = ["rt-multi-thread", "macros", "net", "time"] }`,
`tokio-tungstenite.workspace = true`, `futures-util = { workspace = true,
features = ["sink", "std"] }`. If cargo reports any of these unused, remove it.

Layout: `src/lib.rs` (public API), `src/connection.rs` (per-connection loop and
state machine), `src/mapping.rs` (DTO <-> domain).

**Public API**

```rust
pub struct Handlers<R, I> { pub create_room: CreateRoom<R, I>, pub leave_room: LeaveRoom<R> }
pub fn router<R, I>(handlers: Handlers<R, I>) -> axum::Router
where R: RoomRepository + Send + Sync + 'static, I: IdGenerator + Send + Sync + 'static;
```
One route: `GET /ws` (WebSocket upgrade), state `Arc<Handlers<R, I>>`.

**`mapping.rs`**: `media_from_dto(&MediaItemDto) -> Result<MediaItem,
MediaError>`; `snapshot(&Room) -> RoomSnapshot` (members in join order, media
in order, `active` via `Phase` -> `PlaybackDto`, chat oldest first, ids/seq/
revision/instants as their inner `u64`).

**`connection.rs`** — state per connection:

```rust
enum ConnState { AwaitingHello, Ready, InRoom { code: RoomCode, member: MemberId } }
```

Loop: `while let Some(Ok(frame)) = socket.recv().await`. Each inbound frame
produces **exactly one** reply, except as noted:

| State | Inbound | Reply | Next state |
|---|---|---|---|
| any | `Message::Close(_)` | none | end loop |
| any | `Ping`/`Pong` | none (axum handles) | same |
| any | `Binary` | `Error { None, MalformedMessage, "binary frames are not supported" }` | same |
| any | text that isn't a valid `ClientMessage` | `Error { None, MalformedMessage, <serde_json error Display> }` | same |
| `AwaitingHello` | `Hello { v }`, `v == PROTOCOL_VERSION` | `Welcome { PROTOCOL_VERSION }` | `Ready` |
| `AwaitingHello` | `Hello { v }`, other `v` | `Error { None, UnsupportedVersion, "server speaks protocol 1, client sent {v}" }`, then send `Message::Close(None)` | end loop |
| `AwaitingHello` | `CreateRoom { request_id, .. }` | `Error { Some(request_id), HelloRequired, "send hello first" }` | same |
| `Ready`/`InRoom` | `Hello` | `Error { None, InvalidRequest, "hello already received" }` | same |
| `Ready` | `CreateRoom` that fails mapping (`DisplayName::parse`, any `media_from_dto`) | `Error { Some(id), InvalidRequest, <error Display> }` | same |
| `Ready` | `CreateRoom` -> `Err(CreateRoomError::Room(e))` | `Error { Some(id), InvalidRequest, e.to_string() }` | same |
| `Ready` | `CreateRoom` -> `Err(NoFreeCode | Repository)` | `Error { Some(id), Internal, "could not create room" }`, and `tracing::error!` the real error | same |
| `Ready` | `CreateRoom` -> `Ok(created)` | `RoomCreated { request_id, member_id: created.host.0, room: snapshot(&created.room) }` | `InRoom { code, member: created.host }` |
| `InRoom` | `CreateRoom { request_id, .. }` | `Error { Some(request_id), AlreadyInRoom, "leave the current room first" }` | same |

Write replies with `serde_json::to_string` (serializing these types cannot
fail; map the `Err` to ending the loop rather than `expect`). A failed `send`
ends the loop. **After the loop**, if the state is `InRoom`, call
`leave_room.execute(&code, member)`; `tracing::info!` on
`Departure::LastMember` ("room {code} closed"), `tracing::warn!` on error.

Keep the decision logic (`fn` from `(state, ClientMessage)` to reply + next
state) separate from socket I/O where practical, so it reads as the table
above; but don't build extra abstraction around it.

**Integration tests** `tests/create_room.rs`: a helper that builds
`Arc<InMemoryRooms>` + `SequentialIds::new()`, calls `router`, binds
`tokio::net::TcpListener` on `127.0.0.1:0`, spawns `axum::serve`, and returns
the address and the `Arc<InMemoryRooms>`. A helper that sends a
`ClientMessage` as JSON text and one that receives the next `ServerMessage`
under a 5 s `tokio::time::timeout`. Tests:
1. hello -> `Welcome { 1 }`; `create_room { request_id: 1, display_name: "  Ana  ", one media item }`
   -> `RoomCreated` equal to the full expected value: code `"AAAAAA"`,
   `member_id` 1, host 1, revision 0, members `[{1, "Ana"}]`, the media item,
   `active: None`, `chat: []`. `rooms.len() == 1`.
2. `create_room` before hello -> `Error` with `request_id: Some(1)`,
   `HelloRequired`; then hello still gets `Welcome`.
3. hello with version 999 -> `Error { None, UnsupportedVersion, .. }`; the next
   read is a Close frame, end of stream, or a connection error (accept any).
4. text `"not json"` -> `Error { None, MalformedMessage, .. }`.
5. invalid requests each -> `InvalidRequest` with the request id, and
   `rooms.is_empty()`: blank display name, duplicate fingerprints, zero duration.
6. second `create_room` on the same connection -> `AlreadyInRoom`.
7. client closes after creating -> `rooms` becomes empty (poll every 10 ms, up
   to 2 s).
8. two connections each create a room -> codes `"AAAAAA"` and `"AAAAAB"`
   (create sequentially, not concurrently), `rooms.len() == 2`.

For error replies assert `request_id` and `code` exactly; don't assert message
text except where the table gives a fixed string.

### Step 5 — bin-server (server). New crate `crates/bin-server`.

`Cargo.toml`: package `bin-server`, workspace fields, lints;
`[[bin]] name = "cowatcher-server"`, `path = "src/main.rs"`.
`[dependencies]`: `app`, `domain`, `adapter-ws-server` (workspace), `axum`
(workspace; for `axum::serve`), `tokio = { workspace = true, features =
["rt-multi-thread", "macros", "net", "signal"] }`, `clap.workspace = true`,
`anyhow.workspace = true`, `tracing.workspace = true`,
`tracing-subscriber.workspace = true`, `rand.workspace = true`.

- `src/ids.rs`: `ServerIds` implementing `IdGenerator`: `room_code` =
  `RoomCode::from_alphabet_indices(std::array::from_fn(|_|
  rng.random_range(0..RoomCode::ALPHABET.len())))` with `let mut rng =
  rand::rng();` and `use rand::RngExt;`; `member_id` from an `AtomicU64`
  starting at 1. `#[derive(Default)]` + `new()`. `#[cfg(test)]`: 100 codes each
  round-trip through `RoomCode::parse(code.as_str())`; member ids are 1, 2, 3.
- `src/main.rs`: `#[derive(clap::Parser)] struct Args { #[arg(long, env =
  "COWATCHER_BIND", default_value = "127.0.0.1:7878")] bind: SocketAddr }`.
  `#[tokio::main] async fn main() -> anyhow::Result<()>`: init
  `tracing_subscriber::fmt()` with `EnvFilter::try_from_default_env()
  .unwrap_or_else(|_| EnvFilter::new("info"))`; parse args; `let rooms =
  Arc::new(InMemoryRooms::new());` build `Handlers { create_room:
  CreateRoom::new(rooms.clone(), ServerIds::new()), leave_room:
  LeaveRoom::new(rooms) }`; bind `TcpListener` (context: "binding {addr}");
  `tracing::info!("listening on ws://{}/ws", listener.local_addr()?)`;
  `axum::serve(listener, router(handlers)).with_graceful_shutdown(async {
  let _ = tokio::signal::ctrl_c().await; }).await?`.

### Step 6 — root `Cargo.toml`

`[workspace.dependencies]` becomes exactly (keep the comment above it):

```toml
thiserror = "2"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1.54", default-features = false }
axum = "0.8.9"
tokio-tungstenite = "0.30"
futures-util = { version = "0.3", default-features = false }
rand = "0.10"
clap = { version = "4.6", features = ["derive", "env"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
anyhow = "1"
domain = { path = "crates/domain" }
app = { path = "crates/app" }
protocol = { path = "crates/protocol" }
adapter-ws-server = { path = "crates/adapter-ws-server" }
```

(Add entries as each crate needs them if you prefer; the end state must match.)

## Acceptance checks

Beyond the full suite (`cargo fmt --all`, `cargo clippy --workspace
--all-targets` with **zero warnings, including cargo's unused-dependency
warnings**, `cargo test --workspace`, `python3 -I scripts/check-deps.py`):

1. `python3 -I scripts/check-deps.py` prints `checked 5 crate(s):
   adapter-ws-server, app, bin-server, domain, protocol` and `dependency
   direction OK`.
2. `cargo test -p domain` includes every table listed in step 1.7, and every
   public fn/method added in step 1 has at least one doctest (fallible ones also
   one per error variant in `# Errors`, mutators an "unchanged on error" check).
3. `cargo test -p protocol` passes all six fixtures in both directions plus the
   two rejection cases.
4. `cargo test -p adapter-ws-server` runs the eight integration tests over a
   real socket and passes.
5. Manual run: `cargo run -p bin-server -- --bind 127.0.0.1:0` logs a line
   `listening on ws://127.0.0.1:<port>/ws` within a few seconds; stop it with
   Ctrl+C (or kill it) and confirm it exits. Report the logged line.
6. `cargo tree -p domain --edges normal` shows only `thiserror` (and its
   dependencies) besides `domain`; `cargo tree -p app --edges normal` shows
   only `domain` and `thiserror`.

## Out of scope

- Joining a room (`JoinRoom`, a `join_room` message), broadcasting to members
  (`RoomEvents`), chat over the wire, media management over the wire, playback
  intents, time sync, any `Clock` port.
- Anything on the client side (`app::client`, `adapter-ws-client`,
  `bin-client`, player, UI).
- Reconnect tokens, room passwords, TLS, rate limiting.
- `docs/architecture.md` and `CLAUDE.md` updates (the verifier does these).
- Refactoring `playback.rs`/`time.rs`, or the dependency checker.

## Risks / notes for the implementer

- **Unused-dependency warnings** from cargo count as warnings: if one appears,
  the crate doesn't need that dependency; remove it rather than silencing.
- **`Message::Text` is `Utf8Bytes`**, not `String`, in both axum 0.8 and
  tungstenite 0.30. `.as_str()` to read, `.into()` to build.
- **`use rand::RngExt;`** for `random_range` (rand 0.10). If the compiler says
  `random_range` is not found, that import is missing; don't downgrade rand.
- **`Send` futures:** if axum rejects the handler because a future isn't
  `Send`, check for a `std::sync::MutexGuard` or `ThreadRng` held across an
  `.await`. The port design itself is verified `Send`.
- **`Room` must be `Clone`** (stored copies, snapshots); `RoomCode` must be
  `Hash` (HashMap key).
- **`Departure::LastMember` does not mutate the room.** `LeaveRoom` deletes it
  through `AfterUpdate::Delete`. Don't "fix" `remove_member` to empty the room.
- **Selecting the already-active item is a no-op** (playback keeps going);
  don't reset it to 0.
- **Revision does not bump on chat.** Chat has its own `ChatSeq`.
- Clippy pedantic will ask for `# Errors` sections, `#[must_use]`, and backticks
  around identifiers in docs; follow it. A targeted `#[allow]` needs a one-line
  reason.
- If a step contradicts the code you find, stop and report rather than
  improvising.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 2 round-trips: the
  implementation, then one follow-up fix.
- **Verification:**
  - **Diff:** compared against a pre-dispatch snapshot of the tree, since
    nothing was committed. Only files in "Files to touch" changed;
    `playback.rs` and `time.rs` were untouched.
  - **Layer discipline:** dependency edges are exactly as authorized. `cargo
    tree` shows `domain` -> `thiserror` and `app` -> `domain`, `thiserror`.
  - **Purity:** no clock reads, serde, or I/O in `domain`, and no domain types
    in `protocol`.
- **Checks, re-run by the verifier:** `fmt` clean; clippy 0 warnings; 107 tests
  pass (domain 16 unit + 54 doctests + 3 compile_fail; app 7 + 10; protocol 7;
  adapter 8 integration; bin-server 2); check-deps OK. Acceptance checks 1-6
  pass. The manual run logged `listening on ws://127.0.0.1:<port>/ws` and
  exited 0 on SIGINT.
- **Deviations found:**
  1. **`connection.rs`, fixed by the implementer:** `decide` returned
     `Option<Step>`, and `run` had a `Hello => continue` arm that silently
     dropped a message if `decide` ever changed. It is now a total `Decision`
     enum. The agent flagged this itself in its report.
  2. **`room.rs`, fixed by hand:** `remove_member` indexed `members[0]`
     without the invariant comment the skills require; one line added.
  3. **Accepted as reported:** the `const` `unwrap` for
     `CHAT_HISTORY_CAPACITY` (allowed by the plan), a private `require_host`
     helper, `HashSet` duplicate detection, and the protocol rejection cases in
     one test.
- **Notes for next time:** no improvisation or scope creep. The verified-facts
  section (axum `Utf8Bytes`, `rand::RngExt`, `unused_async`,
  unused-dependency warnings) meant no version pitfalls came up. Tables of
  exact check order and revision effects transferred well. Commit (or snapshot)
  before dispatch so the diff is easy to review.
