# Plan 026: The client session without a player

## Context / why

Roadmap item 8, third bullet, first half. Read Decisions in
`docs/architecture.md`, "A room starts without media; the host shares a file
later" (user decisions, 2026-12-13). Plan 025 did the wire and server
(`add_media`, `media_added`). It left `ClientSession::create`/`join` opening
the local file in mpv first, so a session still cannot exist without a
player. This plan makes the player optional in `app` and lets `bin-client`
open mpv when the session asks for one.

**Decided while planning (do not re-decide):**
- **Two plans** (user decision, 2026-12-13). This one covers `app`,
  `bin-client`, `bin-e2e`, and the docs. Plan 027 is the window's item 8
  screens: the file leaves the setup card, and the room gets "Share a
  file", "Pick your copy", "Open player", and "Stop sharing".
  **`adapter-ui-egui` is not touched here.** Until 027, the window still
  picks the file on its setup card. Right after entering the room, the
  controller sends that file as the first input, the same way the
  terminal does.
- **The terminal client leaves when its mpv window closes** (user decision,
  2026-12-13). It has no way to reopen the player. The session still pauses
  the room first. Until 027 the window does the same.
- **No new port, protocol message, dependency edge, or external crate.**
  Opening mpv stays in the composition root. The loop gets a launch
  closure, and the session asks for a player through `wants_player()` and
  receives one through `attach_player(p)`. This is idiomatic Rust rather
  than a `PlayerLauncher` port. A port would have to return mpv's tokio
  event receiver, and `app` has no tokio. It would also make stale events
  from a closed player possible.
- **The fingerprinter moves into the session**, as a fourth type
  parameter: `ClientSession<G, P, C, F>`. Sharing and picking happen
  mid-session, inside `handle`.
- **A file problem never ends the session.** A fingerprint failure, a load
  failure, a zero duration, or mpv failing to start becomes
  `Notice::CannotWatch`, and you stay in the room and can chat.
  `PlayerError::Exited` from any player call now means "the player was
  closed". It is no longer a session error.

**Facts verified in the code (do not rediscover):**
- `adapter-player-mpv`: quit, reap, and socket removal run in the spawned
  `connection::run` task (`connection.rs`, end of `run`). They do not
  depend on anyone draining the event receiver, so the loop may drop a
  player's receiver as soon as the player is gone. Events sent to a closed
  receiver are `try_send` errors, which the adapter ignores.
  `wait_for_player_exit` is still needed only at process end, so the
  runtime doesn't shut down before the task finishes.
- `MpvPlayer::load` can be called again on a running player (`loadfile`
  replaces the file; `tests/player.rs::load_reports_a_missing_file` loads
  twice). Sharing a second file reuses the open player.
- Closing the mpv window makes mpv quit (mpv's default `CLOSE_WIN quit`),
  and the receiver then yields `None` (plan 008 decision). `MpvPlayer::start`
  returns `StartError`, not `PlayerError`.
- `clippy::too_many_arguments` fires at 8 parameters. `event_loop::run`
  already has 7, so its streams go into a struct (step 4).
- The server answers `add_media` for a fingerprint already in the room
  with `invalid_request` (Wire protocol, error codes). Re-sharing a listed
  file must therefore send only `select_media`.
- `adapter-ui-egui` only *constructs* `ClientInput`s. `RoomLog::record`
  matches `Notice` with a `_ => {}` arm, and `RoomScreen::new` takes
  `active_is_local: bool`. New variants compile there unchanged.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `rust-idioms`.

## Files to touch (and nothing else)

- `crates/app/src/client/session.rs` (app, client): the session rework.
- `crates/app/src/client/session/tests.rs` (app, client): fixture and
  scenarios.
- `crates/app/src/testing/client.rs` (app, client fakes):
  `FixedFingerprinter::with`, `FakePlayer::fail_load`.
- `crates/app/src/testing.rs`: only if a re-export changes (none expected).
- `crates/bin-client/src/start.rs`, `event_loop.rs`, `window.rs`, `main.rs`
  (bin, client).
- `crates/bin-e2e/tests/two_clients.rs` (bin, both).
- `docs/architecture.md`: Roadmap, Behaviors, Ports, Decisions (step 7).

**Must NOT be modified:** `domain`, `protocol`, every `adapter-*` crate
(`adapter-ui-egui` included), `bin-server`, `docs/ui-styleguide.md`,
`CLAUDE.md`. No new port trait, no new crate dependency.

## Steps

### 1. Fakes (`app::testing`, client)

- `FixedFingerprinter::with(self, path: impl Into<PathBuf>, fingerprint:
  MediaFingerprint) -> Self` (`#[must_use]`): from then on, `path`
  fingerprints as `fingerprint` and every other path gets the default
  answer. Store the overrides as `Vec<(PathBuf, MediaFingerprint)>` and
  extend the existing doctest with one override.
- `FakePlayer::fail_load(&self)`: from then on, `load` returns
  `Err(PlayerError::Failed("load".to_owned()))` without recording the
  path. Add a `load_fails: bool` to `PlayerState`, like `show_text_fails`.

### 2. Session (`app::client::session`)

Types, replacing `CreateRequest`/`JoinRequest`, which are deleted:

```rust
pub enum ClientInput {
    // existing: Server, Player, PlayerExited, Request, SelectMedia, Chat, Tick
    /// The host shares this file: added to the room if new, then made active.
    Share { file: PathBuf, title: MediaTitle },
    /// The user's own copy of what the room plays (or will play).
    PickCopy(PathBuf),
    /// Reopen the player the user closed.
    OpenPlayer,
}
pub enum Notice {
    // existing variants unchanged, plus:
    /// The user closed the player (the room was paused if it was playing).
    PlayerClosed,
    /// The chosen file can't be watched; the session goes on.
    CannotWatch(WatchError),
}
/// Why a chosen file can't be watched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WatchError {
    #[error(transparent)] Fingerprint(#[from] FingerprintError),
    #[error(transparent)] Player(#[from] PlayerError),
    #[error(transparent)] Media(#[from] MediaError),
}
struct LocalCopy { path: PathBuf, fingerprint: MediaFingerprint }

pub struct ClientSession<G, P, C, F> {
    gateway: G, clock: C, fingerprinter: F,
    player: Option<P>,
    /// The file the user shared or picked.
    copy: Option<LocalCopy>,
    /// What the open player has loaded (`None` without a player).
    loaded: Option<MediaFingerprint>,
    /// A shared file not yet in the room's list: added with the player's duration once loaded.
    pending_share: Option<MediaTitle>,
    /// The user closed the player; not reopened until `OpenPlayer`, a new share or pick, or a new active item.
    dismissed: bool,
    // view, echo, pending, samples, offset, last_ping, online: unchanged
}
```

`SessionError` keeps its variants. `Player` remains for `Failed` from
`status`/`command` (still fatal, as today). The impl bounds gain
`F: MediaFingerprinter + Sync`.

Constructors (no player, no file):
- `create(gateway: G, clock: C, fingerprinter: F, name: DisplayName)`:
  sends `create_room`, then `RoomView::new`, `build`, `ping_burst`. No
  `add_media`/`select_media`.
- `join(gateway, clock, fingerprinter, code: RoomCode, name: DisplayName)`:
  sends `join_room`, then the same.
- `P` cannot be inferred from the arguments. Callers name it, e.g.
  `ClientSession::<_, Arc<FakePlayer>, _, _>::join(...)` or by annotating
  the binding. The doctests do the same.

Accessors (all `#[must_use]`):
- `has_player() -> bool`.
- `wants_player() -> bool` =
  `player.is_none() && !dismissed && copy.is_some() && (active_is_local() || pending_share.is_some())`.
- `active_is_local()`: `copy`'s fingerprint is the active item's (false
  without a copy).
- `local_media() -> Option<&MediaFingerprint>`: the copy's fingerprint.
- `view`, `offset`, `room_position`, `is_online`: unchanged.

`attach_player(&mut self, player: P) -> Result<Option<Notice>, SessionError>`:
sets `player = Some(player)`, `loaded = None`, `echo = EchoFilter::new()`,
then `load_copy()`. If that gave no notice and the session is online, it
runs `correct()`. The whole result goes through the `Exited` filter (below).

`player_failed(&mut self, error: PlayerError) -> Notice` (`#[must_use]`):
sets `dismissed = true` and `pending_share = None`, and returns
`Notice::CannotWatch(error.into())`. The loop calls it when launching
fails. `dismissed` is what stops the loop from relaunching on every
iteration.

`handle` becomes a thin wrapper:

```rust
pub async fn handle(&mut self, input: ClientInput) -> Result<Option<Notice>, SessionError> {
    let result = self.step(input).await;   // today's body, extended below
    self.absorb_exit(result).await
}
/// A player call that found mpv gone means the user closed it.
async fn absorb_exit(&mut self, r: Result<Option<Notice>, SessionError>) -> Result<Option<Notice>, SessionError> {
    match r {
        Err(SessionError::Player(PlayerError::Exited)) if self.player.is_some() => self.player_closed().await,
        other => other,
    }
}
```

`step` changes, arm by arm:
- **Offline guard:** add `ClientInput::Share { .. }` to the arms that give
  `Notice::NotConnected` while offline. `PickCopy` and `OpenPlayer` are
  local and work offline.
- **`PlayerExited`:** if `player.is_none()`, return `Ok(None)` (stale).
  Otherwise `return self.player_closed().await` (no `correct()` after).
- **`Player(event)`:** if `player.is_none()`, return `Ok(None)` before
  classifying. Otherwise as today.
- **`Share { file, title }`:**
  1. If `!view.is_host()`, return `Some(Notice::Rejected(Rejection {
     reason: RejectReason::NotHost, message: "only the host can share a
     file".into() }))` with no gateway or fingerprint call.
  2. Fingerprint `file`. On `Err(e)`, return `Some(CannotWatch(e.into()))`.
  3. Set `copy = Some(LocalCopy { path: file, fingerprint })` and
     `dismissed = false`.
  4. If the fingerprint is already in `view.media()`, set
     `pending_share = None`, send `select_media(Some(fp))`, and call
     `pending.sent()`. Otherwise set `pending_share = Some(title)`.
  5. Then `self.load_copy().await?` gives the notice.
- **`PickCopy(file)`:**
  1. Fingerprint. On error, `CannotWatch`, and the copy is unchanged.
  2. Set `copy`, `dismissed = false`, and `pending_share = None`.
  3. If an active item exists and differs, `close_player()` and give
     `MediaMismatch { active }`. If it matches, `load_copy()` (which loads
     into an open player, or leaves `wants_player()` true). If nothing is
     active, `None`: the player opens later, when a matching item becomes
     active.
- **`OpenPlayer`:** `dismissed = false`, then `None`. The loop does the
  rest.
- **`ConnectionLost`:** pauses only `if let Some(player)`; otherwise as
  today.
- **`Rejoined(parts)`:** record `before` (the active fingerprint, cloned),
  rebuild the view, reset `pending`, go online, and `ping_burst`, as today.
  Then `let changed = self.on_active_change(before).await?;`. The notice
  is `changed` if `Some`, else `MediaMismatch` if an active item exists and
  a copy exists and they differ, else `Rejoined`.
- **`Server(Update(u))`:** `on_update` becomes `async`. Presence notices
  are unchanged. After `view.apply`, the notice is
  `self.on_active_change(before).await?`, which replaces today's
  mismatch-only check.
- **`Server(Chat(m))`:** the overlay is shown only
  `if let Some(player)`, still only for others' messages. The
  `PlayerError` handling is unchanged: `Exited` propagates to
  `absorb_exit`.

Private helpers:

```rust
/// The active item changed from `before`: reopen for a new item, load a matching copy, or close.
async fn on_active_change(&mut self, before: Option<MediaFingerprint>) -> Result<Option<Notice>, SessionError> {
    let after = self.view.active().map(|a| a.fingerprint().clone());
    if after == before { return Ok(None); }
    self.dismissed = false;
    match (&after, &self.copy) {
        (Some(fp), Some(copy)) if copy.fingerprint == *fp => self.load_copy().await,
        (Some(fp), Some(_)) => { self.close_player(); Ok(Some(Notice::MediaMismatch { active: fp.clone() })) }
        _ => { self.close_player(); Ok(None) }   // stopped sharing, or no copy picked yet
    }
}

/// Loads the copy into the open player when it should play and isn't loaded; finishes a pending share.
async fn load_copy(&mut self) -> Result<Option<Notice>, SessionError> {
    if !(self.active_is_local() || self.pending_share.is_some()) { return Ok(None); }
    let (Some(player), Some(copy)) = (self.player.as_ref(), self.copy.as_ref()) else { return Ok(None) };
    if self.loaded.as_ref() == Some(&copy.fingerprint) { return Ok(None); }
    let (path, fingerprint) = (copy.path.clone(), copy.fingerprint.clone());
    let duration = match player.load(&path).await {
        Ok(d) => d,
        Err(PlayerError::Exited) => return Err(PlayerError::Exited.into()), // closed: absorb_exit
        Err(e) => return Ok(Some(self.drop_copy(e.into()))),
    };
    self.loaded = Some(fingerprint.clone());
    self.echo = EchoFilter::new();
    if let Some(title) = self.pending_share.take() {
        let item = match MediaItem::new(fingerprint.clone(), title, duration) {
            Ok(item) => item,
            Err(e) => return Ok(Some(self.drop_copy(e.into()))),
        };
        self.gateway.add_media(item).await?;
        self.pending.sent();
        self.gateway.select_media(Some(fingerprint)).await?;
        self.pending.sent();
    }
    Ok(None)
}

/// The copy can't be played: forget it and close the player (so the loop won't reopen it).
fn drop_copy(&mut self, error: WatchError) -> Notice {
    self.copy = None;
    self.pending_share = None;
    self.close_player();
    Notice::CannotWatch(error)
}

fn close_player(&mut self) { self.player = None; self.loaded = None; } // dropping MpvPlayer quits mpv

async fn player_closed(&mut self) -> Result<Option<Notice>, SessionError> {
    self.close_player();
    self.dismissed = true;
    self.pending_share = None;
    let playing = self.view.active()
        .is_some_and(|a| matches!(a.playback().phase(), Phase::Playing { .. }));
    if self.online && self.active_is_local() && playing {
        self.gateway.send_intent(PlaybackIntent::Pause).await?;
        self.pending.sent();
    }
    Ok(Some(Notice::PlayerClosed))
}
```

The borrow in `load_copy`: `player` borrows `self.player` across the
`load` await. Clone `path`/`fingerprint` before the await, and only touch
other fields (`self.loaded`, `self.echo`, ...) after the `match`. The
error arms call `self.drop_copy` (`&mut self`), so the `player` borrow
must end first. If the borrow checker objects, restructure (for example,
compute `let result = player.load(&path).await;` and then `match result`).
Do not clone `P`.

`correct()`:
- Return `Ok(())` first if `player.is_none()`.
- The "follow" branch now checks `self.loaded.as_ref() == Some(active.fingerprint())`
  instead of `== self.local`.
- The hold-paused branch stays. It covers the host's player holding a
  newly shared file while the room still shows the old item.

Doctests (testing-patterns: success, then each error under `# Errors`):
- `create`: calls are `[CreateRoom, Ping × INITIAL_PINGS]`, `is_host()`,
  and `!wants_player()`. Error: a `FakeGateway` built with
  `Err(GatewayError::Disconnected)` gives
  `Err(SessionError::Gateway(GatewayError::Disconnected))`.
- `join`: as today, minus the player and file. Error: `RoomNotFound`, as
  today.
- `attach_player`: the host flow. `create`, then `handle(Share { file:
  "film.mkv", title: "Film" })` gives `wants_player()`. Then
  `attach_player(player)` makes calls end with `[AddMedia(item with the
  player's duration), SelectMedia(Some(film))]`, `player.loaded() ==
  ["film.mkv"]`, and `!wants_player()`. Second example: a player with
  `fail_load()` gives `Some(Notice::CannotWatch(WatchError::Player(..)))`,
  `!has_player()`, `!wants_player()`, and `local_media() == None`.
- `handle` examples and `room_position`: after `join`, add
  `session.handle(ClientInput::PickCopy("film.mkv".into())).await?;` and
  `session.attach_player(player.clone()).await?;`. Their assertions stay as
  they are.

### 3. Session scenario tests (`session/tests.rs`)

Change the fixture. `Session` gets `FixedFingerprinter` as `F`.
`fixture_with` joins, then sends `PickCopy("film.mkv")`, then
`attach_player(player.clone())`. Each scenario test is one
`#[tokio::test]`, named with the next letters after `ze`.

Existing tests whose expectations change:

| Test | New expectation |
|---|---|
| `l_other_media_...` | Rename to `l_other_media_closes_the_player`. Gives `MediaMismatch`, `!has_player()`, no player commands. A later `Player(Resumed)` sends no intent. `other_playing` gives `None`. |
| `p_disconnect_and_exit_...` | Rename to `p_disconnect_ends_the_session`. `Disconnected` and a disconnected gateway still error. `PlayerExited` is now `Ok(Some(PlayerClosed))` (row `zn`). |
| `q_no_active_item_...` | Rename to `q_stop_sharing_closes_the_player`. `PlaybackChanged { active: None }` gives `None`, `!has_player()`, `!wants_player()`. |
| `r_fingerprint_failure_...` | Rename to `r_fingerprint_failure_is_a_notice`. A fixture whose fingerprinter is `failing("x")` and no attach: `PickCopy` gives `CannotWatch(Fingerprint(..))`, `local_media() == None`, `!wants_player()`. |
| `ue_overlay_exit_...` | Rename to `ue_overlay_exit_closes_the_player`. Gives `Ok(Some(PlayerClosed))` and `!has_player()`. |
| `zb_rejoined_with_another_item_...` | Also `!has_player()`. |

New rows. The "host" fixture is the same parts with `me: MemberId(1)` (a
helper `parts_as(me)` is fine). Rows that start "no copy" use a helper
that only joins (no `PickCopy`, no attach), taking the parts and the
fingerprinter.

| Row | Setup -> input | Expect |
|---|---|---|
| zf | host, no copy; `Share { "new.mkv", "New" }` (fingerprinter `.with("new.mkv", fp("new"))`) | no gateway call yet; `wants_player()` |
| zg | zf, then `attach_player(FakePlayer::new(Millis(7_000)))` | calls `[AddMedia(new, "New", 7_000), SelectMedia(Some(new))]`; loaded `["new.mkv"]`; `!wants_player()` |
| zh | host, `Share { "film.mkv", .. }` (already listed and active) | calls `[SelectMedia(Some(film))]` only, no `AddMedia`; `wants_player()` (film is active and local) |
| zi | host with the player open on film; `Share { "new.mkv", .. }` | the same player loads `new.mkv` at once (`loaded() == ["film.mkv", "new.mkv"]`); calls `[AddMedia, SelectMedia]`; `has_player()`; `!wants_player()`; then `MediaAdded` (rev 5) and `PlaybackChanged(new paused, rev 6)` give `None` and load nothing more |
| zj | guest; `Share { .. }` | `Rejected(NotHost)` notice; no gateway call |
| zk | guest, no copy, active film; `PickCopy("film.mkv")` | `None`; `wants_player()`; after attach, a remote play gives `[Seek(10_000), Resume]` (as `d_`) |
| zl | guest, no copy; `PickCopy("other.mkv")` (fingerprint `other`) | `MediaMismatch { active: film }`; `!wants_player()` |
| zm | guest, parts with `active: None`; `PickCopy("film.mkv")`, then `PlaybackChanged(film paused, rev 5)` | `!wants_player()` before the update, `wants_player()` after |
| zn | synced, room playing (`play(5)`), player open; `PlayerExited` | `Some(PlayerClosed)`; the last call is `Intent(Pause)`; `!has_player()`; `!wants_player()`; then `OpenPlayer` gives `wants_player()` |
| zo | synced, room paused; `PlayerExited` | `PlayerClosed`; no `Intent` call |
| zp | no player (closed); `PlayerExited` again | `Ok(None)`; no call |
| zq | zn's closed state; the active item goes to `other`, then back to `film` | `MediaMismatch`, then `None` with `wants_player()` (a new active item clears the dismissal) |
| zr | `PickCopy` matching; attach a player with `fail_load()` | `CannotWatch(Player(Failed("load")))`; `!has_player()`; `!wants_player()`; `local_media() == None` |
| zs | `PickCopy` matching; `player_failed(PlayerError::Failed("no mpv"))` | `CannotWatch(Player(..))`; `!wants_player()`; `OpenPlayer` gives `wants_player()` |
| zt | host, offline (`lost`); `Share { .. }` | `NotConnected`; no fingerprint call needed, no gateway call |
| zu | host `Share` of a new file; attach `FakePlayer::new(Millis(0))` | `CannotWatch(Media(ZeroDuration))`; no `AddMedia`/`SelectMedia`; `!has_player()` |
| zv | synced; `player.exit()`; `Tick` | `Some(PlayerClosed)` through `absorb_exit`; `!has_player()` |

### 4. Event loop (`bin-client/src/event_loop.rs`)

```rust
#[derive(Debug, Clone, PartialEq, Eq)]   // no longer Copy
pub enum Ending { PlayerClosed, Interrupted, CannotWatch(WatchError) }

/// The loop's streams and how it opens a player.
pub struct Io<'a, L> {
    pub server_events: &'a mut mpsc::Receiver<ServerEvent>,
    /// `Some` exactly while the session has a player; the loop keeps it so.
    pub player_events: &'a mut Option<mpsc::Receiver<PlayerEvent>>,
    pub inputs: &'a mut mpsc::Receiver<ClientInput>,
    pub tick: Duration,
    /// Starts a player when the session wants one.
    pub launch: L,
}

pub async fn run<G, P, C, F, L, Fut>(
    session: &mut ClientSession<G, P, C, F>,
    io: Io<'_, L>,
    shutdown: impl Future<Output = ()>,
    mut after: impl FnMut(&ClientSession<G, P, C, F>, Option<Notice>) -> ControlFlow<Ending>,
) -> Result<Ending, SessionError>
where
    L: FnMut() -> Fut,
    Fut: Future<Output = Result<(P, mpsc::Receiver<PlayerEvent>), PlayerError>>,
    // plus the session's bounds
```

The loop, each iteration:
1. If `session.wants_player()`, call `(launch)().await`.
   - `Ok((player, events))`: set `*player_events = Some(events)`, then
     `session.attach_player(player).await?`.
   - `Err(e)`: `Some(session.player_failed(e))`.

   Pass that notice to `after`; on `Break(ending)`, return `Ok(ending)`.
2. If `!session.has_player()`, set `*player_events = None`. This drops a
   closed player's stream, so no stale `PlayerExited` can reach a later
   player.
3. `select!` as today, except the player branch is
   `event = next_player_event(player_events) => event.map_or(ClientInput::PlayerExited, ClientInput::Player)`,
   with

   ```rust
   async fn next_player_event(rx: &mut Option<mpsc::Receiver<PlayerEvent>>) -> Option<PlayerEvent> {
       match rx { Some(rx) => rx.recv().await, None => std::future::pending().await }
   }
   ```
4. `let notice = session.handle(input).await?;`, then `after`, returning on
   `Break`.

Destructure `io` into locals at the top of `run`, so the `select!`
branches borrow disjoint locals. Delete the old
`Err(SessionError::Player(PlayerError::Exited)) => PlayerClosed` arm: the
session no longer returns it.

Add a shared policy for both front ends (until plan 027, the window uses
it too):

```rust
/// Leave when the player is closed or the file can't be watched (front ends without "Open player").
#[must_use]
pub fn leave_without_player(notice: Option<&Notice>) -> ControlFlow<Ending> {
    match notice {
        Some(Notice::PlayerClosed) => ControlFlow::Break(Ending::PlayerClosed),
        Some(Notice::CannotWatch(e)) => ControlFlow::Break(Ending::CannotWatch(e.clone())),
        _ => ControlFlow::Continue(()),
    }
}
```

Tests in `event_loop.rs`:
- `joined()` returns the session after `join` plus `handle(PickCopy("film.mkv"))`,
  with no attach (the loop does that).
- The test launcher is a closure over an `Arc<AtomicUsize>` counter. It
  returns `Ok((Arc::new(FakePlayer::new(..)), rx))` and keeps or drops the
  sender per test.
- `noop` returns `ControlFlow::Continue(())`.
- Keep every existing test, adapted.
- `player_channel_closing_ends_with_player_closed`: the launcher drops its
  sender, and `after` is `|_, n| leave_without_player(n.as_ref())`. Expect
  `Ok(Ending::PlayerClosed)` and a launch count of 1.
- New `the_loop_opens_the_player_the_session_wants`: the launcher keeps
  its sender (in a `Vec` the test holds). Interrupt after 50 ms. Expect a
  launch count of 1 and the fake player's `loaded() == ["film.mkv"]`.
- New `a_closed_player_stays_closed`: `after` always continues, and the
  launcher drops its sender. Interrupt after 100 ms of 10 ms ticks; the
  launch count is 1.
- New `open_player_reopens_it`: the same, with `ClientInput::OpenPlayer`
  queued on `inputs` before `run`. The `select!` is biased (server, player,
  inputs), so the closed player's `None` is handled before `OpenPlayer`.
  The launch count is 2.
- New `a_failed_launch_is_a_notice_and_not_retried`: the launcher returns
  `Err(PlayerError::Failed("no mpv".into()))`, and `after` records
  notices. Expect one `CannotWatch` and a launch count of 1 after 100 ms
  of ticks.

### 5. Start-up and front ends (`bin-client`)

`start.rs`:
- `pub type Session = ClientSession<WsGateway, MpvPlayer, MonotonicLocalClock, SampledFingerprinter>;`
- `pub enum Mode { Create { name: DisplayName }, Join { code: RoomCode, name: DisplayName } }`.
- `Running { session: Session, server_events, player_events: Option<mpsc::Receiver<PlayerEvent>> }`,
  which starts as `None`.
- `enter(connected, mode)` and `start(server, passphrase, mode)` lose the
  `mpv` parameter. No mpv is started, so the failure path's
  `wait_for_player_exit` goes too.
- `pub fn file_input(join: bool, file: PathBuf) -> anyhow::Result<ClientInput>`:
  joining gives `PickCopy(file)`; creating gives
  `Share { title: title_for(&file)?, file }`.
- `pub async fn launch_mpv(mpv: &MpvConfig) -> Result<(MpvPlayer, mpsc::Receiver<PlayerEvent>), PlayerError>`:
  `MpvPlayer::start(mpv).await.map_err(|e| PlayerError::Failed(e.to_string()))`.
  The loop's launcher is `|| launch_mpv(&mpv)`, borrowing a config that
  outlives `run`.

`main.rs` (terminal):
- `mode(&args) -> anyhow::Result<(Mode, ClientInput)>`. The tests compare
  the input with `Share { title: "My Film", file }` and `PickCopy`.
- After `start`, `let first = running.session.handle(input).await?;`.
  - `Some(CannotWatch(e))`: leave, then return an error with the context
    "cannot watch --file".
  - `Some(MediaMismatch { .. })`: today's warning.
  - Joining with no active item: `info!("the host hasn't shared a file
    yet; your player opens when they do")`.
- `report` gets arms for `PlayerClosed` (info) and `CannotWatch` (warn).
- `after` is `|_, n| { if let Some(n) = &n { report(n) } leave_without_player(n.as_ref()) }`.
- `Ending::CannotWatch(e)` maps to an error: "the session ended".
- After `leave`, `if let Some(mut rx) = player_events { wait_for_player_exit(&mut rx).await }`.

`window.rs` (the controller; the window itself is unchanged):
- `mode_for` returns `(Mode, ClientInput)` via `file_input`.
- After `enter`, handle the first input.
  - On `Err(e)` or `Ok(Some(CannotWatch(e)))`: `session.leave()`, then
    `show_setup_error` with "opening your file", `connecting: false`, and
    `continue`.
  - Any other notice is ignored: a mismatch shows through `RoomScreen`'s
    flag.
- `run` gets the `Io` with `launch: || launch_mpv(&mpv)`. `after` returns
  `leave_without_player(..)`, checked first; when it continues, it records
  and shows as today.
- `ended_screen` adds `CannotWatch(e)` as
  `Ended { message: format!("Couldn't open your file: {e}"), failed: true }`,
  with a row in its test.
- At the end, drain `player_events` if `Some`, as in `main.rs`.

### 6. End to end (`bin-e2e/tests/two_clients.rs`)

- `Client.session` gets the fourth type parameter, `FixedFingerprinter`.
- `host_creates`: `create(gateway, clock, FixedFingerprinter::new(film()), name("Ana"))`,
  then `handle(Share { file: "film.mkv", title: "Film" })`, which returns
  `None`, then `attach_player(player.clone())`, which also returns `None`.
  The `pump(&mut ana, 9)` assertions stay. They count with filters, so
  the order doesn't matter: the pings now go out before add and select.
- `guest_joins_with`: `join(..)`, `handle(PickCopy("film.mkv"))`, then
  `attach_player(player.clone())`. The rest is unchanged.
- New `#[tokio::test] async fn closing_and_stopping_close_players()`:
  1. `host_creates`, `guest_joins`, `ana_plays`.
  2. `bo.session.handle(PlayerExited)` gives `Some(PlayerClosed)`. Bo
     sent `Pause`, so Bo pumps `[Accepted(5), playback_changed(5,
     paused)]` and Ana pumps `[playback_changed(5, ..)]`. Use
     `matches!` on the paused phase, not an exact position: the server
     clock decides it.
  3. `bo.session.handle(OpenPlayer)` makes `bo.session.wants_player()`
     true. `attach_player(Arc::new(FakePlayer::new(DURATION)))` gives
     `None`.
  4. Ana: `handle(SelectMedia(None))`. Ana pumps `[Accepted(6),
     PlaybackChanged(None, 6)]` and Bo pumps `[PlaybackChanged(None,
     6)]`. Both then have `!has_player()` and `!wants_player()`.
  5. Both leave.

### 7. Docs (`docs/architecture.md`)

- **Roadmap:**
  - The intro: "Plans 001–026 are done", adding "the client session
    without a player (plan 026)".
  - Item 8's third bullet splits in two:
    - "The client session **[done] (plan 026)**: no player at create or
      join; `Share`, `PickCopy`, `OpenPlayer`; the loop opens mpv when the
      session wants it; closing it pauses the room; stopping sharing
      closes everyone's player. Both front ends still take the file at
      start and leave when mpv closes."
    - "The window's sharing screens **[next] (plan 027)**: the file leaves
      the setup card; Share a file, Pick your copy, Open player, Stop
      sharing (`docs/ui-styleguide.md` §5, §6)."
  - Delete the sentence "Until the next bullet, `ClientSession::create`
    opens the host's file first…".
- **Behaviors, client rows:**
  - Session: create and join take no file.
  - Media: `Share` (host: add the item if new, then select it), `PickCopy`
    (your copy must match the active item before the player opens),
    `OpenPlayer`, and `VerifyMedia` folded into them.
- **Ports, client:**
  - `MediaPlayer`: a player is opened on demand by the composition root
    and handed to the session with `attach_player`; dropping it closes it.
  - The UI accessor list adds `has_player` and `wants_player`.
- **Decisions:**
  - Under "A room starts without media", replace the last bullet ("Plan
    025 did the wire and server…") with plan 026's decisions, compactly:
    - Players are opened by the loop on demand, with no port. It holds
      the event stream only while the session has a player.
    - The fingerprinter is the session's fourth type parameter.
    - A file problem is `Notice::CannotWatch`, never a session error.
    - `PlayerError::Exited` from any player call means the player was
      closed.
    - Closing the player pauses the room if it was playing, and it is not
      reopened until `OpenPlayer`, a new share or pick, or a new active
      item.
    - A re-shared listed file is only selected.
    - A copy that fails to load is forgotten, so the loop can't relaunch
      forever.
    - The terminal leaves when mpv closes (user decision, 2026-12-13).
  - "The player follows the room only when the active item is the loaded
    file (plan 006)": replace its last two sentences ("The host's file
    becomes… mpv is already running when the join is sent") with "Since
    plan 026 the player is optional; see 'A room starts without media'."
  - "mpv starts before the join (plan 009)": prefix it with "Superseded
    by plan 026 (mpv starts when a file is shared or picked):" and keep the
    rest as history.
  - In "One `tokio::select!` per loop iteration", change "Any
    `PlayerError::Exited` ends the session normally (window closed)" to
    "Closing the player gives `Notice::PlayerClosed`; the terminal (and,
    until plan 027, the window) then leaves with exit 0".

## Acceptance checks

- `scripts/check.sh` passes: fmt, clippy `-D warnings`, the tests, and
  the dependency check.
- `cargo test -p app`: rows `zf` to `zv` and the changed rows `l p q r ue
  zb` pass, and so do the new doctests on `create`, `attach_player` (both
  examples), and `FixedFingerprinter`.
- `cargo test -p bin-client`: the four new loop tests pass, and so do the
  `ended_screen`, `mode`, and `mode_for` tests.
- `cargo test -p bin-e2e`: `two_clients_stay_in_step`,
  `a_dropped_guest_rejoins`, and `closing_and_stopping_close_players`
  pass.
- `grep -rn 'CreateRequest\|JoinRequest' crates docs/architecture.md`
  finds nothing.
- `git diff --stat` lists only the files under "Files to touch".
- By hand on Linux, with a display, a local server (`cargo run -p
  bin-server`), and two terminals:
  1. Start `cowatcher-client --name Ana --file X` and `--name Bo --join
     CODE --file X`.
  2. Ana's mpv opens after the code is printed, and Bo's after joining.
     Play in Ana's mpv, and Bo's follows.
  3. Close Bo's mpv. Ana's player pauses, and Bo's client exits 0.
  4. With `--file` set to a non-video file (e.g. a `.txt`), the client
     exits with "cannot watch --file" and an error status.
  5. The window, Create with a file: it behaves as before plan 026.

## Out of scope

- Anything in `adapter-ui-egui` or the style guide: the setup card's file
  row, the sidebar's Share, Pick, Open, and Stop buttons, new glyphs,
  system rows for sharing, "Checking your file…", and snapshot updates.
  All of that is plan 027.
- A terminal command to reopen the player or to stop sharing.
- Fingerprinting or launching off the loop: both are awaited in `handle`
  and the loop, as `load` already is.
- Removing items from the room's list, or protocol and server changes.
- Open question 10 (live mpv tests on Windows).

## Risks / notes for the implementer

- **An endless relaunch loop is the main failure mode.** Every path that
  leaves `player == None` while `copy` is still set must also set
  `dismissed` (user close, launch failure) or clear `copy` (load or
  duration failure). Rows `zr`, `zs`, `zu` and
  `a_failed_launch_is_a_notice_and_not_retried` guard it. If a loop test
  hangs or the launch count climbs, look here first.
- **Don't call `correct()` after `PlayerExited`**, and return early from
  `correct()` without a player. Otherwise `status()` on a dropped player
  becomes an infinite `Exited` → `player_closed` path.
- **The host's own share must not close its player.** While the host is
  sharing B, the room still shows A, so the copy (B) differs from the
  active item. `on_active_change` acts only when the active fingerprint
  *changes*, never on "active ≠ copy" in general. The hold-paused branch
  in `correct()` covers that window. Row `zi` pins it.
- **A known edge, left as is:** if the server refuses a share's
  `add_media`, its `select_media` is refused too. That gives two
  `Rejected` notices, and the host keeps B loaded and held paused. It is
  not worth more state.
- **Type inference:** `create`/`join` don't mention `P`. Where `P` can't
  be inferred, add a turbofish or annotate the binding. Don't add a
  `PhantomData` argument.
- **`select!` borrows:** keep `next_player_event(player_events)` on a
  destructured local. If the compiler complains about two mutable borrows
  of `io`, the destructuring at the top of `run` is missing.
- **e2e timing:** the pings now go out right after create, before add and
  select, so the order of replies differs from before. Keep the
  filter-based counts in `host_creates`; don't turn them into an exact
  `vec!`.
- **Unchanged, do not fix:** the window's `RoomScreen` mismatch banner
  shows `active.is_some() && !active_is_local`. That is correct here,
  because the window always picks a copy first. Plan 027 handles "not
  picked yet".

## Routing log
