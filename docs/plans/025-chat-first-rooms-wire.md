# Plan 025: Rooms start without media (wire and server), `add_media`

## Context / why

Roadmap item 8, second bullet. The user decided on 2026-12-13 that a room
starts without media and that the host shares a file later. See Decisions in
`docs/architecture.md`, "A room starts without media; the host shares a file
later". This plan does the wire and server part, and does just enough on the
client to keep both clients working:
- `create_room` carries only a name.
- A new host-only `add_media` request is answered with `accepted`, then a
  `media_added` broadcast.
- A new `AddMedia` use case on the server.

**Decided while planning (do not re-decide):**
- **No media at creation, in every layer** (user decision, 2026-12-13).
  - The `media` field leaves `ClientMessage::CreateRoom`,
    `CreateRoomRequest` and `SessionGateway::create_room`.
  - The `media` parameter leaves `domain::room::Room::create`.
    `Room::create` has nothing left to fail on, so it becomes infallible
    and returns `Room`.
  - `CreateRoomError::Room` goes away.
- **The client keeps working.** `ClientSession::create` keeps its signature
  and still opens the host's file first. It now sends `create_room(name)`,
  then `add_media(item)`, then `select_media(Some(local))`. The terminal
  client and the window need no change. The session without a player is the
  next plan.
- **Contiguous revisions** (Decisions, "The client view relies on contiguous
  revisions"): `Room::add_media` always bumps the revision, so `AddMedia`
  always publishes exactly one `RoomEvent::MediaAdded`. On the client this
  becomes `RoomUpdate::MediaAdded`, and `RoomView::apply` appends the item.
  Without that, the next revision would be a `Gap`.
- **The client adapter's media list** (Decisions, "The client adapter
  remembers the room's media list"): `Wire` appends the item of each
  `media_added`. Otherwise a later `playback_changed` for the new item is a
  protocol violation (`MappingError::UnknownActive`).
- **Wire shapes** (protocol v1, no version bump: incompatible changes are
  made in place until the server is first deployed; see the `wire-protocol`
  skill):
  - `create_room { request_id, display_name }`
  - `add_media { request_id, item: { fingerprint, title, duration_ms } }`.
    Host only. Valid only in a room.
  - `media_added { revision, item }`. Like `playback_changed`, it goes to
    every member, the requester included, after the requester's
    `accepted`.
  - The item reuses `MediaItemDto`, nested as `item`, the way
    `member_joined` nests `member`.
- **Error codes for `add_media`:**
  - An item that doesn't map (bad fingerprint or title, zero duration):
    `invalid_request`.
  - `RoomError::DuplicateMedia` and `RoomError::TooManyMedia`:
    `invalid_request`.
  - `NotHost`: `not_host`.
  - Before `hello`: `hello_required`. Ready but not in a room:
    `not_in_room`.
- **`RoomView` rejects a duplicate:** a new
  `ViewError::DuplicateMedia(MediaFingerprint)`. It has no cap check: the
  view trusts the server's limit, as it already does for `MAX_MEMBERS`.

**New, called out per CLAUDE.md:**
- Protocol messages: `ClientMessage::AddMedia` and
  `ServerMessage::MediaAdded`. `ClientMessage::CreateRoom` loses `media`.
- A port method: `SessionGateway::add_media` (client side).
- Port changes: `SessionGateway::create_room` loses `media`, and
  `RoomEvent` gains `MediaAdded`.
- A use case: `app::server::add_media::AddMedia`.
- No new dependency edge and no new external crate.

## Skills to load

`wire-protocol`, `domain-modeling`, `ports-and-adapters`, `testing-patterns`.

## Files to touch (and nothing else)

| Path | Layer | Side |
|---|---|---|
| `crates/domain/src/room.rs` | domain | shared |
| `crates/domain/src/view.rs` | domain | client (the view) |
| `crates/app/src/server/add_media.rs` (new) | app | server |
| `crates/app/src/server/mod.rs` | app | server |
| `crates/app/src/server/ports.rs` | app | server |
| `crates/app/src/server/create_room.rs` | app | server |
| `crates/app/src/server/select_media.rs` | app | server (tests and doctests only) |
| `crates/app/src/server/submit_intent.rs` | app | server (tests and doctests only) |
| `crates/app/src/server/disconnect_member.rs` | app | server (tests only) |
| `crates/app/src/server/{join_room,leave_room,rejoin_room,expire_member,send_chat}.rs` | app | server (drop `media: vec![]` only) |
| `crates/app/src/client/ports.rs` | app | client |
| `crates/app/src/client/session.rs` | app | client (`create` and its doctest) |
| `crates/app/src/testing/client.rs` | app | client fake |
| `crates/protocol/src/lib.rs` | protocol | shared |
| `crates/adapter-ws-server/src/{lib,connection,mapping}.rs` | adapter | server |
| `crates/adapter-ws-server/tests/rooms.rs` | adapter | server |
| `crates/adapter-ws-client/src/{lib,connection,mapping}.rs` | adapter | client |
| `crates/adapter-ws-client/tests/gateway.rs` | adapter | client |
| `crates/bin-server/src/main.rs` | bin | server |
| `crates/bin-e2e/tests/two_clients.rs` | bin | both |
| `docs/architecture.md` | docs | — |

**Do NOT modify:** `adapter-ui-egui` (including its snapshot PNGs),
`adapter-player-mpv`, `adapter-fingerprint`, `bin-client`,
`docs/ui-styleguide.md`, `CLAUDE.md`, any `Cargo.toml`, `Cargo.lock`,
`PROTOCOL_VERSION`, `app::client::session::tests`. Leave
`ClientSession::join` and `handle` alone, and the `Notice` enum too.

## Steps

The workspace doesn't compile between steps 1 and 7. Check each step scoped
to its crate (`cargo test -p domain`, then `-p app`, and so on), and run
`scripts/check.sh` at the end.

### 1. `domain::room`: `Room::create` takes no media

- New signature, with `#[must_use]`:
  `pub fn create(code: RoomCode, host: Member, token: ReconnectToken, link: LinkId) -> Room`.
  The body is the old `Ok(Room { .. })` with `media: Vec::new()`.
- Delete the old checks, and the `use std::collections::HashSet;` they used.
- Doc: "Creates a room with `host` as its only member and host, and no
  media." Delete the whole `# Errors` section.
- Every call in the file: drop the last argument, and the `?` or
  `.unwrap()`. For example, `Room::create(..., LinkId(1), vec![])?;` becomes
  `Room::create(..., LinkId(1));`. The `let mut room =` bindings stay.
- These doctests passed `vec![item]`. Each one now adds
  `room.add_media(MemberId(1), item)?;` on the line after the create (it
  bumps the revision once):
  - In `select_media`'s example: `Revision(1)` becomes `Revision(2)` twice,
    and `Revision(2)` becomes `Revision(3)` twice.
  - In `apply`'s example: `Revision(1)` becomes 2, and `Revision(2)`
    becomes 3.
  - In `apply`'s `# Errors` example and `disconnect`'s example: the
    revisions are relative or absent, so only the add line changes.
    In `apply`'s errors example, put the add before `let before =
    room.clone();`.
- `#[cfg(test)]`:
  - The `room()` helper becomes `let mut room = Room::create(code(),
    member(1, "Ana"), token("t1"), LinkId(1));`, then
    `room.add_media(MemberId(1), item("a")).unwrap();`, then `room`.
    That helper is now at revision 1.
  - `revision_table` uses `room()`. Change `expect(&room, 0, "create")`
    to `expect(&room, 1, "create, then add_media")`, and add 1 to every
    later expected number. The sequence becomes 2, 2, 3, 3, 4, 4, 4, 5, 5,
    5, 5, 6, 6, 6.
  - Delete `media_boundary`: it only tested `create`'s list, and
    `add_media_limit` covers the 100-item cap.
  - In `add_media_limit`, change the create call as above.

### 2. `domain::view`: `RoomUpdate::MediaAdded`

- Add a variant after `MemberReconnected`:
  ```rust
  /// The host added a media item (appended to the room's list).
  MediaAdded {
      /// The new item.
      item: MediaItem,
      /// The revision this produced.
      revision: Revision,
  },
  ```
  Add it to `RoomUpdate::revision`'s or-pattern.
- Add a `ViewError` variant:
  `/// The media item is already in the room.`,
  `#[error("media {0} is already in the room")] DuplicateMedia(MediaFingerprint)`.
- In `apply`, the new arm validates before mutating:
  ```rust
  RoomUpdate::MediaAdded { item, .. } => {
      if self.media.iter().any(|m| m.fingerprint() == item.fingerprint()) {
          return Err(ViewError::DuplicateMedia(item.fingerprint().clone()));
      }
      self.media.push(item);
  }
  ```
- Doctests on `apply`:
  - Add an `# Examples` section before `# Errors`. Start from a view at
    revision 0 with Ana only and no media. Apply
    `MediaAdded { item, revision: Revision(1) }` and get
    `Applied::Applied`. Then assert
    `view.media() == std::slice::from_ref(&item)`. Then apply
    `PlaybackChanged { active: Some(ActiveMedia::new(fp,
    PlaybackState::paused(Millis(0), duration)?)), revision: Revision(2) }`
    and get `Applied::Applied`, with a comment that the item could only
    become active once added.
  - In the existing `# Errors` doctest, after the `Gap` assertion (the
    view is still at revision 1): apply `MediaAdded` at `Revision(2)`.
    Then take `let before = view.clone();`. Then the same item at
    `Revision(3)` must give
    `Err(ViewError::DuplicateMedia(item.fingerprint().clone()))`, and
    `view == before`. Add
    "[`ViewError::DuplicateMedia`] for an item already listed" to the
    errors prose.

### 3. `app::server`: the `RoomEvent`, `AddMedia`, and `CreateRoom`

- In `ports.rs`, add `use domain::media::MediaItem;`. Add a `RoomEvent`
  variant before `PlaybackChanged`:
  `/// The host added \`item\`; the room is now at \`revision\`.`,
  `MediaAdded { item: MediaItem, revision: Revision },`.
- Create `add_media.rs`, modelled line for line on `select_media.rs`:
  - `AddMediaError { Room(#[from] RoomError), Repository(#[from] RepositoryError) }`,
    each `#[error(transparent)]`.
  - `pub struct AddMedia<R, E> { rooms: R, events: E }`, and
    `impl<R: RoomRepository + Sync, E: RoomEvents + Sync>` with
    `pub fn new(rooms: R, events: E) -> Self`.
  - The method:
    ```rust
    pub async fn execute(&self, code: &RoomCode, by: MemberId, item: MediaItem)
        -> Result<Revision, AddMediaError> {
        let outcome = self.rooms.update(code, |room| {
            let result = room.add_media(by, item.clone()).map(|()| {
                self.events.publish(code, &RoomEvent::MediaAdded {
                    item,
                    revision: room.revision(),
                });
                room.revision()
            });
            (result, AfterUpdate::Keep)
        }).await?;
        Ok(outcome?)
    }
    ```
    `add_media` always bumps the revision, so there is no "unchanged" check.
  - Doc: "Adds `item` to the room's media as `by`, who must be the host.
    Returns the room's revision afterwards. Every member is told."
  - `# Examples` doctest:
    1. Create Ana's room (`CreateRoomRequest { host_name }` only).
    2. Bo joins (revision 1).
    3. `AddMedia` with a 90 000 ms item `"a"` returns `Revision(2)`.
    4. The last delivery's `to` is `[MemberId(1), MemberId(2)]`, and its
       `event` is `RoomEvent::MediaAdded { item: item.clone(), revision: Revision(2) }`.
    5. `rooms.get(&code).expect("stored").media()` is
       `std::slice::from_ref(&item)`.
  - `# Errors` doctests:
    - Bo (`MemberId(2)`) gets
      `Err(AddMediaError::Room(RoomError::NotHost(MemberId(2))))`, and the
      delivery count doesn't change.
    - An unknown code `RoomCode::parse("ZZZZZZ")?` gets
      `Err(AddMediaError::Repository(RepositoryError::NotFound(code)))`.
  - No `#[cfg(test)]` module is needed.
- In `mod.rs`, add `pub mod add_media;`, first, keeping alphabetical order.
- In `create_room.rs`:
  - `CreateRoomRequest` keeps only `pub host_name: DisplayName`.
  - Delete `CreateRoomError::Room` and the now-unused `RoomError` and
    `MediaItem` imports.
  - In `execute`, call `let room = Room::create(code.clone(), host.clone(),
    token.clone(), link);`, without `?`.
  - The `# Examples` doctest: drop `media`, the `item`, and the media
    imports.
  - Replace the `# Errors` prose and doctest. The prose:
    "[`CreateRoomError::NoFreeCode`] if every attempt hit a taken code,
    [`CreateRoomError::Repository`] for other storage failures". The
    doctest is the current `no_free_code` test:
    - Insert a room at `K7Q2XM`, made by
      `Room::create(code.clone(), zed, ReconnectToken::parse("zed")?, LinkId(99))`,
      with `rooms.insert(..).await?`. It needs
      `use app::server::ports::RoomRepository;`.
    - `SequentialIds::with_codes(vec![code; 8])`.
    - Expect `Err(CreateRoomError::NoFreeCode { attempts: 8 })`, and
      `rooms.len() == 1`.
    - Then delete the `no_free_code` unit test.
  - Tests:
    - `request(media)` becomes `request()`.
    - Delete `duplicate_media_stores_nothing` and the `item` helper.
    - `existing()` calls the four-argument `Room::create`.
- Other server files: run `grep -rn 'media: vec!\[' crates/app/src/server`.
  - `media: vec![]`: delete the field. Inline in doctests, it becomes
    `CreateRoomRequest { host_name: DisplayName::parse("Ana")? }`.
  - `media: vec![item]` is in `select_media.rs` (the `# Examples`
    doctest and the tests' `setup`), `submit_intent.rs` (the `# Examples`
    doctest and `setup`) and `disconnect_member.rs` (`setup`). Delete the
    field, and right after `let code = created.room.code().clone();` add
    `AddMedia::new(&rooms, &events).execute(&code, created.host, item).await?;`
    (use `.unwrap()` in tests). Add the `AddMedia` import. Then:
    - `select_media.rs` doctest: both `Revision(2)` become `Revision(3)`,
      and `deliveries.len()` is 3, with the comment
      `// the add, the join, then the selection`.
    - `select_media.rs` tests: in `reselecting_active_item_is_silent`, 1
      becomes 2. In `clearing_publishes_none`, the length 2 becomes 3, and
      `deliveries[1]` becomes `deliveries[2]`.
    - `submit_intent.rs` doctest: both `Revision(3)` become `Revision(4)`.
    - The `submit_intent.rs` and `disconnect_member.rs` tests compare
      revisions relative to `before`, so nothing else changes.
    - `setup` in those files already has `created.host` in scope.

### 4. `app::client`: the port, the fake, and `ClientSession::create`

- `ports.rs` `SessionGateway`:
  - `create_room(&self, name: DisplayName)`. Doc: "Creates a room (no
    media) and returns the snapshot."
  - A new method after `send_intent`:
    ```rust
    /// Queues adding a media item to the room (host only).
    fn add_media(&self, item: MediaItem) -> impl Future<Output = Result<(), GatewayError>> + Send;
    ```
  - Update both forwarding impls, `&P` and `Arc<P>`.
- `testing/client.rs`:
  - `GatewayCall::CreateRoom { name: DisplayName }`, with no `media`.
  - A new `GatewayCall::AddMedia(MediaItem)`, recorded by `add_media`
    like `select_media`.
- `session.rs` `create`:
  ```rust
  let duration = player.load(&request.file).await?;
  let local = fingerprinter.fingerprint(&request.file).await?;
  let item = MediaItem::new(local.clone(), request.title, duration)?;
  let parts = gateway.create_room(request.name).await?;
  let view = RoomView::new(parts)?;
  let last_ping = clock.now();
  let mut session = Self::build(gateway, player, clock, view, local, last_ping);
  session.gateway.add_media(item).await?;
  session.pending.sent();
  session.gateway.select_media(Some(session.local.clone())).await?;
  session.pending.sent();
  session.ping_burst().await?;
  Ok(session)
  ```
  - Doc: "Creates a room, adds the local file as its item and selects it,
    then starts the clock pings."
  - In the doctest, the fake's reply has `media: vec![]`. The expected
    calls are `CreateRoom { name: ana.name }`, `AddMedia(item)`,
    `SelectMedia(Some(film))`, then the pings.
  - `on_update` needs no change: a `MediaAdded` leaves the active item as
    it was, so it returns `None`.

### 5. `protocol`

- `ClientMessage::CreateRoom { request_id: u64, display_name: String }`.
- Before `SelectMedia`:
  ```rust
  /// Host only: add an item to the room's media. Answered with `accepted`,
  /// then `media_added` goes to every member.
  AddMedia { request_id: u64, item: MediaItemDto },
  ```
- In `ServerMessage`, before `PlaybackChanged`:
  ```rust
  /// Broadcast: the host added a media item. Goes to every member, the
  /// requester included, after its `accepted`.
  MediaAdded { revision: u64, item: MediaItemDto },
  ```
- Tests. These are exact fixtures, through `assert_wire`:
  - `create_room`: `{"type":"create_room","request_id":7,"display_name":"Ana"}`.
  - New `add_media`:
    `{"type":"add_media","request_id":8,"item":{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}}`.
  - New `media_added`:
    `{"type":"media_added","revision":1,"item":{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}}`.
  - Use the existing `item()` helper.

### 6. `adapter-ws-server`

- `mapping.rs`: in `event_message`, map
  `RoomEvent::MediaAdded { item, revision }` to
  `ServerMessage::MediaAdded { revision: revision.0, item: media_to_dto(item) }`.
- `lib.rs`: add `pub add_media: AddMedia<R, Arc<Broadcaster>>,` to
  `Handlers`, before `select_media`, with its import.
- `connection.rs`:
  - `Decision::Create` drops `media`. A new variant is
    `Decision::Add { request_id: u64, code: RoomCode, member: MemberId, item: &'a MediaItemDto }`.
  - `decide_awaiting_hello`: add `ClientMessage::AddMedia { request_id, .. }`
    to the `HelloRequired` or-pattern.
  - `decide_ready`: add it to the `NotInRoom` or-pattern. The
    `CreateRoom` arm stops reading `media`.
  - `decide_in_room`: map `AddMedia { request_id, item }` to
    `Decision::Add { .. }`, like `SelectMedia`.
  - `parse_create(display_name: &str) -> Result<CreateRoomRequest, String>`
    only parses the name. `create(..)` loses its `media` parameter.
    Delete the `Err(CreateRoomError::Room(e))` arm.
  - A new handler, next to `select`:
    ```rust
    async fn add<R, I, C>(handlers: &Handlers<R, I, C>, request_id: u64, code: &RoomCode,
        member: MemberId, item: &MediaItemDto) -> ServerMessage
    where R: RoomRepository + Send + Sync, C: ServerClock + Send + Sync {
        let item = match media_from_dto(item) {
            Ok(item) => item,
            Err(e) => return error(Some(request_id), ErrorCode::InvalidRequest, e.to_string()),
        };
        let outcome = handlers.add_media.execute(code, member, item).await
            .map_err(RoomOutcomeError::from);
        playback_reply(request_id, outcome)
    }
    ```
  - Add `impl From<AddMediaError> for RoomOutcomeError`, like the others.
  - In `playback_reply`, extend the `InvalidRequest` arm's pattern to
    `RoomError::UnknownMedia(_) | RoomError::Playback(_) | RoomError::DuplicateMedia(_) | RoomError::TooManyMedia { .. }`.
  - In `handle_message`, `Decision::Add` is handled like `Decision::Select`:
    `Step::reply(reply, state.clone())`.
- `tests/rooms.rs`:
  - `start_with` adds `add_media: AddMedia::new(rooms.clone(), events.clone())`.
  - `create(request_id, name)` loses its `media` parameter. Update every
    caller.
  - New helpers:
    `add(request_id, item: MediaItemDto) -> ClientMessage::AddMedia` and
    `added(revision, item) -> ServerMessage::MediaAdded`.
  - `hello_then_create_room`: `create(1, "  Ana  ")`, and the snapshot's
    `media: vec![]`.
  - `invalid_requests`: keep only case 10, the blank name.
  - `room_with_item` becomes:
    1. `let mut ana = host(addr, "Ana").await;`
    2. `send(&mut ana, &add(2, item("sha256:abc", 5_400_000))).await;`
    3. Assert `accepted(2, 1)`, then `added(1, item("sha256:abc", 5_400_000))`.
    4. Then the existing join and the drain of Ana's `member_joined`.

    The room is now at revision 2: fix its doc comment.
  - Add 1 to every revision in tests that use `room_with_item`, and only
    there:
    - `host_selects_media`: `accepted(4, 3)`, `changed(3, ..)` ×2.
    - `member_plays_pauses_seeks`: 3→4, 4→5, 5→6 throughout.
    - `noop_is_accepted_without_broadcast`: `accepted(5, 3)`,
      `accepted(6, 4)`, `changed(4, ..)`.
    - `clear_selection`: `revision: 4`, `accepted(5, 4)`.
    - `playback_errors`: `accepted(4, 3)`, `accepted(6, 4)`.
    - `chat_is_accepted_then_broadcast_to_everyone`: `accepted(5, 2)`,
      `accepted(6, 2)`.
    - `a_drop_while_playing_pauses_the_room`: `accepted(4, 3)`,
      `accepted(5, 4)`, `disconnected(5, 2)`, `changed(6, paused(5_000))`.

    `time_ping_in_room_follows_clock`, `chat_is_in_a_later_snapshot` and
    `invalid_chat_is_refused_without_broadcast` have no revisions.
  - New tests:
    - `host_adds_media_and_everyone_hears`:
      1. `ana_and_bo(addr)` (revision 1).
      2. Ana sends `add(3, item("sha256:abc", 5_400_000))`.
      3. Ana gets `accepted(3, 2)`, then `added(2, ..)`. Bo gets
         `added(2, ..)`.
      4. Then `joiner(addr, "Cy")`'s `RoomJoined` snapshot has
         `media == vec![item("sha256:abc", 5_400_000)]`.
    - `add_media_errors`, with `ana_and_bo`:
      - Bo's `add` gets `NotHost`.
      - Ana's `add` with `item("a", 0)` gets `InvalidRequest`, and so does
        one with fingerprint `""`.
      - Ana adds `item("a", 1)`. Drain her `accepted` and `added`.
      - Ana adds `item("a", 5)` again: `InvalidRequest`, a duplicate.
    - `add_media_requires_hello_and_a_room`:
      - Right after `connect`, `add` gets `HelloRequired`.
      - On a `ready` client, it gets `NotInRoom`.
    - `malformed_add_media`: on a `ready` client,
      `send_text(r#"{"type":"add_media","request_id":1}"#)` gets an error
      with request id `None` and `MalformedMessage`.

### 7. `adapter-ws-client`

- `mapping.rs`:
  - `Outgoing::CreateRoom { name }` and a new `Outgoing::AddMedia(MediaItem)`.
  - Extract `fn media_to_dto(item: &MediaItem) -> MediaItemDto` from the
    current `CreateRoom` mapping. `AddMedia(item)` maps to
    `ClientMessage::AddMedia { request_id, item: media_to_dto(&item) }`.
  - Make `media_item` `pub(crate)`.
  - In `client_message_table`, update the `CreateRoom` row (no media), and
    add `(Outgoing::AddMedia(film()), ClientMessage::AddMedia { request_id: 7, item: film_dto() })`.
- `lib.rs`:
  - `create_room(&self, name)` sends `Outgoing::CreateRoom { name }`.
  - `add_media(&self, item)` is `self.request(Outgoing::AddMedia(item), None).await`.
- `connection.rs`, in `Wire::inbound`, next to `MemberReconnected`:
  ```rust
  ServerMessage::MediaAdded { revision, item } => {
      let item = mapping::media_item(&item)?;
      if !self.media.iter().any(|m| m.fingerprint() == item.fingerprint()) {
          self.media.push(item.clone());
      }
      ServerEvent::Update(RoomUpdate::MediaAdded { item, revision: Revision(revision) })
  }
  ```
  The guard keeps the list unique. A duplicate still reaches the view,
  which rejects it with `DuplicateMedia`.
- `tests/gateway.rs`:
  - `create_room_returns_the_snapshot`:
    - Call `gateway.create_room(name("Ana"))`.
    - The expected `ClientMessage::CreateRoom` has no `media`.
    - The server replies with
      `RoomSnapshot { media: vec![], ..snapshot(0, vec![member_dto(1, "Ana")], None) }`.
    - The expected `RoomViewParts` has `media: vec![]`.
  - Add a helper `created()`. It does the same create exchange with that
    empty snapshot and returns `(gateway, events, server)`.
  - New test `an_added_item_can_become_active`:
    1. `created()`, then `gateway.add_media(film())`.
    2. The server receives `ClientMessage::AddMedia { request_id: 2, item: film_dto() }`.
    3. The server sends `Accepted { request_id: 2, revision: 1 }`, then
       `MediaAdded { revision: 1, item: film_dto() }`, then
       `PlaybackChanged { revision: 2, active: Some(film_paused_at_0()) }`.
    4. The events, in order:
       - `Accepted { revision: Revision(1) }`
       - `Update(RoomUpdate::MediaAdded { item: film(), revision: Revision(1) })`
       - `Update(RoomUpdate::PlaybackChanged { active: Some(ActiveMedia::new(film().fingerprint().clone(), PlaybackState::paused(Millis(0), Millis(5_400_000)).unwrap())), revision: Revision(2) })`

    The last one proves the list was extended: without that, it is a
    violation.
  - `violations_disconnect`: add case 4, `MediaAdded { revision: 3, item:
    MediaItemDto { fingerprint: "x".into(), title: "X".into(), duration_ms: 0 } }`,
    with `for case in 0..5`. Match arms: `3 => bad_chat`, then
    `_ => bad_media`.

### 8. `bin-server` and `bin-e2e`

- `bin-server/src/main.rs`: add
  `add_media: AddMedia::new(rooms.clone(), events.clone()),` before
  `select_media`, with its import.
- `bin-e2e/tests/two_clients.rs`:
  - The same `Handlers` field in `start_with_clock`.
  - `host_creates`:
    - `pump(&mut ana, 9)`. That is 2 accepted, `media_added`,
      `playback_changed`, and 5 pongs. Pongs may interleave, which is why
      the test counts by filter.
    - Count exactly one of each:
      - `Accepted { revision: Revision(1) }`
      - `Update(RoomUpdate::MediaAdded { item: MediaItem::new(film(), MediaTitle::parse("Film").unwrap(), DURATION).unwrap(), revision: Revision(1) })`
      - `Accepted { revision: Revision(2) }`
      - `playback_changed(2, film_paused(0))`
    - And the pong count stays at 5.
    - `ana.session.view().revision()` is `Revision(2)`.
    - Import `MediaItem`.
  - Add 1 to every later revision:
    - `guest_joins_with`: `Revision(3)` for Bo's view and `MemberJoined`.
    - `ana_plays`: 4.
    - `bo_pauses`: 5.
    - `bo_chats`: `Accepted` 5.
    - `both_leave`: `MemberLeft` 6.
    - `a_dropped_guest_rejoins`: `MemberDisconnected` 5,
      `playback_changed(6, ..)`, Bo's view after rejoin 7,
      `MemberReconnected` 7, and both final views 7.

### 9. `docs/architecture.md`

- **Roadmap intro:** replace the first paragraph with this:
  > Plans 001–025 are done: the full server side, the client's pure sync
  > logic, the client `app` layer, the client WebSocket, mpv, and
  > fingerprint adapters, a command-line client, a server passphrase,
  > chat, reconnecting, a first window, the window's server settings
  > (plan 021), its restyle per `docs/ui-styleguide.md` (plans 022–024:
  > theme and widgets, the setup screen, and the room screen with emoji
  > and markdown in chat), and rooms that start without media on the wire
  > and server (plan 025). Next, in order (each a `/write-plan` ->
  > `/implement-plan` round):
- **Item 8, second bullet:** replace it with this:
  > The wire and server **[done] (plan 025)**: `create_room` carries only
  > a name; `add_media` (host only) is answered with `accepted` and
  > broadcast as `media_added`; the server's `AddMedia` use case. No
  > version bump, since the server is not deployed yet. Until the next
  > bullet, `ClientSession::create` opens the host's file first, then
  > sends `create_room`, `add_media`, and `select_media`.
- **Item 8, third bullet:** start it with "The client **[next]**:".
- **Behaviors:** `AddMedia` [done] (host only; plan 025).
- **Domain model:**
  - Room: `create(code, host, token, link)`: the host is the only member,
    with no media and nothing active.
  - RoomView paragraph: append "`MediaAdded` appends an item; one already
    listed is `DuplicateMedia`."
- **Ports:**
  - Add `MediaAdded { item, revision }` to the `RoomEvent` list, before
    `PlaybackChanged`.
  - `SessionGateway`: `create_room(name)`, and add `add_media(item)` to
    the list of queued requests.
- **Crate layout:** the `app` row gains `AddMedia`. The `protocol` row
  says "media (add and select)".
- **Wire protocol:**
  - `create_room { request_id, display_name }`.
  - Add `add_media { request_id, item: { fingerprint, title, duration_ms } }`
    (host only) to the in-room list.
  - `accepted` covers adding media.
  - The broadcast sentence: "`media_added { revision, item }` likewise
    goes to every member, the requester included, after its `accepted`."
  - The `invalid_request` sentence also lists an item that doesn't parse
    (zero duration included), a fingerprint already in the room, and more
    than 100 items.
- **Decisions:**
  - "contiguous revisions": replace its last sentence with "`add_media`
    publishes `media_added` for this reason (plan 025)."
  - "remembers the room's media list": replace "Revisit when … its list."
    with "Since plan 025 it appends the item of each `media_added`."
  - "A room starts without media": add a sub-bullet. "Plan 025 did the
    wire and server: `create_room` and `Room::create` take no media.
    `ClientSession::create` sends `create_room`, `add_media`, and
    `select_media` in a row until the client step."

## Acceptance checks

- `scripts/check.sh` passes (fmt, clippy `-D warnings`, test, deps).
- `cargo test -p protocol`: the `create_room`, `add_media` and
  `media_added` fixtures pass.
- `cargo test -p domain --doc`: `Room::create` (infallible),
  `RoomView::apply` (`MediaAdded` example, `DuplicateMedia` error).
- `cargo test -p app --doc add_media`: the example plus both error
  doctests.
- `cargo test -p adapter-ws-server --test rooms`: these four new tests
  pass, along with the existing ones:
  - `host_adds_media_and_everyone_hears`
  - `add_media_errors`
  - `add_media_requires_hello_and_a_room`
  - `malformed_add_media`
- `cargo test -p adapter-ws-client --test gateway`:
  `an_added_item_can_become_active` passes, and `violations_disconnect`
  runs 5 cases.
- `cargo test -p bin-e2e`: `two_clients_stay_in_step` and
  `a_dropped_guest_rejoins` pass with the shifted revisions.
- `grep -rn 'media: vec!\[' crates/app/src/server` shows no
  `CreateRoomRequest` field.
- `grep -rn 'Room::create(' crates` shows only four-argument calls.

## Out of scope

- The client without a player: sharing from the window, picking your own
  copy, closing and reopening mpv, "Stop sharing". That is the next plan.
- Any `adapter-ui-egui` or `bin-client` change. Don't show media lists in
  the window or add CLI flags.
- A `Notice` for `MediaAdded`.
- Removing media, or renaming items.
- Bumping `PROTOCOL_VERSION`.
- `#[serde(deny_unknown_fields)]` anywhere.

## Risks / notes for the implementer

- **Old clients still parse.** serde ignores unknown fields in an
  internally tagged enum, so an old `create_room` that still sends `media`
  parses and the server drops the list. This is fine. Don't add
  `deny_unknown_fields`.
- **Revision shifts are the main risk.** If a test fails with an
  off-by-one in a revision, it is almost certainly a number the lists in
  steps 1, 3, 6 and 8 cover. Recount against "every create that used to
  carry an item now costs one extra bump." Don't change domain or server
  behavior to make a number fit.
- **`pump` in e2e asserts that every handled event gives `notice ==
  None`.**
  - A `MediaAdded` gives `None`, because `on_update` only reports
    presence changes and a newly active non-local item.
  - If a `MediaMismatch` shows up, the `PlaybackChanged` reached the view
    before `MediaAdded`. Check the order of the `publish` and `add_media`
    calls in `AddMedia`. Don't touch `on_update`.
- **A refused `add_media` in `ClientSession::create`** gives a
  `Rejected` notice, followed by a second one for the `select_media`
  (unknown fingerprint). This is accepted for now: both clients only ever
  add a fresh file to a fresh room.
- **`playback_reply` is used for every room-level request.** Only
  widen its `InvalidRequest` pattern. Don't rename it in this plan.
- **Doctest `?` on `rooms.insert`:** `RepositoryError` implements `Error`
  (thiserror), so `?` into `Box<dyn Error>` works. `insert` is a
  `RoomRepository` trait method: import the trait.
- **`room.add_media` in the `AddMedia` closure:** clone the item for
  `add_media`, then move the original into the event. `add_media` returns
  `Result<(), RoomError>`, which holds no borrow of `room`, so
  `room.revision()` inside `.map` compiles, as in `SelectMedia`.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), one dispatch and no
  follow-ups. About 179k subagent tokens, 53 tool uses, about 6 minutes.
- **Verification (Opus):** read the full diff against the plan's steps.
  Only files in "Files to touch" changed, plus the new `add_media.rs`.
  There are no new `#[allow]` or `#[expect]` attributes. Domain types stay
  out of `protocol`, and both adapters map `MediaItemDto` themselves.
  `AddMedia` publishes inside the `update` closure after `add_media`
  succeeds, so a refused add publishes nothing. `RoomView::apply` checks
  for a duplicate before it mutates.
- **Found in verification and sent back:** nothing.
- **Deviations (accepted):**
  - `Wire::inbound` went over clippy's `too_many_lines` limit (113 of
    100), so the `MediaAdded` arm became a private `Wire::media_added`
    method. The logic is the plan's, and there is no suppression.
  - An extra `assert!(room.media().is_empty())` in `Room::create`'s
    doctest. It is harmless.
- **Plan errors:** the plan didn't foresee the line-limit problem.
  Otherwise it ran as written: every revision shift in the plan's lists
  was correct.
- **Checks (re-run by the verifier):** `scripts/check.sh` passes (fmt,
  clippy, test with 478 passed, 0 failed and 1 ignored, deps). These
  acceptance checks also pass:
  - the four new `rooms` tests;
  - `an_added_item_can_become_active`;
  - `bin-e2e` (3 passed);
  - both greps (no `media: vec![` in `app::server`, and every
    `Room::create` call has four arguments).
