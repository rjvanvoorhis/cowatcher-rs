# Plan 017: Reconnecting, part 3: the client rejoins by itself

## Context / why

This is part 3 of 3 (architecture.md, Roadmap item 7).

**What plan 016 left in place:**
- The server holds a dropped member's seat for `RECONNECT_GRACE`, which is
  2 minutes.
- It answers `rejoin_room { code, member_id, token }` with `room_joined`,
  the same member id and token, and a fresh snapshot.
- It auto-paused the room if it was playing, and it tells the others.

**What is still missing on the client:**
- It treats any lost connection as final (`ServerEvent::Disconnected`
  ends the session, and `bin-client` exits).
- It ignores `reconnect_token`.

This plan makes the client ride out a drop:
1. Notice it (socket closed, or no inbound frame for 30 s).
2. Pause the local player to match the server's auto-pause.
3. Redial with backoff, then hello and `rejoin_room`.
4. Rebuild the view from the snapshot and follow the room again.
5. Give up cleanly if the seat is gone or the grace has passed.

The user is told about every step, and about other members dropping and
coming back. See the Decisions "Reconnecting: a dropped member keeps their
seat" and "The server holds a dropped seat with a timer".

**Design settled while planning (do not revisit):**

- **The adapter reconnects, and the session follows.** Redialing,
  backoff, hello, `rejoin_room`, and keeping the token are transport work.
  They live in `adapter-ws-client`'s connection task, which already owns
  the socket.
  - The token never leaves the adapter: it is stored as the wire
    `String`, never logged, and has no `Debug`.
  - The port only gains two events (below). `SessionGateway`'s methods are
    unchanged.
- **Port events** (`app::client::ports::ServerEvent`):
  - **`ConnectionLost`:** the transport dropped while in a room; the
    adapter is redialing.
  - **`Rejoined(RoomViewParts)`:** back in, with a fresh snapshot.
  - **`Disconnected`** stays and stays final. The adapter sends it when it
    gives up, or for any loss outside a room.
  - The order is always `ConnectionLost`, then either `Rejoined` or
    `Disconnected`. Nothing else arrives between them.
- **What is reconnectable:**
  - **Transport loss is:** a close frame, a socket error, end of stream,
    or the new client idle timeout.
  - **A protocol violation is not:** it stays final, as today; server and
    client are built together, so a violation is a bug.
  - **A loss before create/join finished is not:** there is no seat yet,
    so `Disconnected` is final, as today.
- **Retry policy** (`adapter_ws_client::Timing`; `Default` is
  production):
  - `idle_timeout = 30 s`. This mirrors the server's: three of the
    session's 10 s pings.
  - The first attempt is immediate. After a failed attempt, wait
    `first_retry = 1 s`, doubling up to `max_retry = 15 s`.
  - Stop and send `Disconnected` once `give_up_after = 120 s` (the grace)
    has passed since the loss was noticed. Check before each attempt.
  - Each attempt is bounded by the existing `CONNECT_TIMEOUT` (10 s) for
    connect plus hello plus the `rejoin_room` reply.
- **Fatal replies during a rejoin** (send `Disconnected` and stop):
  `cannot_rejoin`, `room_not_found`, `wrong_passphrase`,
  `unsupported_version`. Anything else (a socket error, a timeout,
  `internal`) is retried.
- **Commands while reconnecting:**
  - `Command::Request` is dropped, with a debug log. The session doesn't
    send while offline anyway; this covers the race before it has seen
    `ConnectionLost`.
  - `Command::Leave(done)` stops quietly: no `Disconnected`, and `done`
    fires.
  - A closed command channel stops quietly.
  - The reconnect loop must `select!` on commands, so a `Leave` interrupts
    a backoff sleep *or* an attempt in progress.
- **The session while offline** (a new `online: bool`, true at start):
  - **`ConnectionLost`:** set `online = false`. If the player is not
    paused, `echo.expect(Pause)` and send `PlayerCommand::Pause`, to match
    the server's auto-pause. Return `Notice::ConnectionLost`. No
    correction runs.
  - **While offline:**
    - `Request`, `SelectMedia` and `Chat` send nothing and return
      `Notice::NotConnected`.
    - `Tick` neither pings nor corrects.
    - Player events are still classified (so echoes are used up), but a
      user action sends nothing.
    - No correction runs after any input.
  - **`Rejoined(parts)`:**
    1. `view = RoomView::new(parts)?`
    2. `pending = PendingRequests::new()`, because replies to requests in
       flight were lost with the old connection.
    3. `online = true`.
    4. `ping_burst()`.
    5. The notice is `MediaMismatch { active }` if the active item exists
       and isn't the local file; otherwise `Rejoined`.
    6. Then the normal correction runs.
    - The clock samples are kept: it is the same server clock, and a
      restarted server has no room, which gives `room_not_found`, which is
      final.
- **Presence notices:** `on_update` returns
  `Notice::MemberDropped { member }` for `RoomUpdate::MemberDisconnected`
  and `Notice::MemberBack { member }` for `MemberReconnected`. `member` is
  the `Member` cloned from the view. It is never this client: the server
  never sends a member their own presence.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `rust-idioms`, `wire-protocol`
(read-only here: no protocol change)

## Files to touch (and nothing else)

- `crates/app/src/client/ports.rs`: app, client. Two `ServerEvent`
  variants.
- `crates/app/src/client/session.rs` and `session/tests.rs`: app, client.
  `online`, the new notices, and the handling above.
- `crates/adapter-ws-client/src/{lib.rs,connection.rs}` and
  `tests/gateway.rs`: adapter, client. `Timing`, `connect_with`, the seat,
  and the reconnect loop.
- `crates/adapter-ws-client/src/mapping.rs`: only if a helper for
  `ClientMessage::RejoinRoom` is cleaner there (an `Outgoing::Rejoin` is
  fine).
- `crates/bin-client/src/event_loop.rs`: client. `report` for the new
  notices.
- `crates/bin-e2e/tests/two_clients.rs`: the new end-to-end test, a TCP
  proxy helper, and the `connect_with` use.
- `docs/architecture.md`: the sections in step 6.

- `crates/bin-e2e/Cargo.toml`: add `"io-util"` to the existing `tokio`
  features list, for `copy_bidirectional`. That is the only change. It is a
  feature of a dependency the test-only crate already has; no new crate,
  and `Cargo.lock` should not change.

No new port, protocol message, dependency edge, or external crate.
`adapter-ws-client` already has `tokio`'s `net` and `time`.

**Must NOT be modified:** `protocol`, `domain`, `adapter-ws-server`,
`app::server`, `adapter-player-mpv`, every other `Cargo.toml`, and
`Cargo.lock`.

## Steps

### 1. `app::client::ports` (client)

Add to `ServerEvent`, with doc comments that state the ordering guarantee
from Context:

```rust
/// The connection dropped while in a room; the gateway is reconnecting.
/// Followed by exactly one `Rejoined` or `Disconnected`, with nothing in between.
ConnectionLost,
/// Back in the room after `ConnectionLost`, with a fresh snapshot.
Rejoined(RoomViewParts),
```

Reword `Disconnected`'s doc: "The connection is gone for good (outside a
room, after a protocol violation, or the gateway gave up reconnecting)."

### 2. `app::client::session` (client)

1. **`Notice`** gains `ConnectionLost`, `Rejoined`, `NotConnected`,
   `MemberDropped { member: Member }` and `MemberBack { member: Member }`.
   Give each a doc line.
2. **`ClientSession`** gains `online: bool` (set in `build`) and
   `pub fn is_online(&self) -> bool`.
3. **`handle`:** add the arms for `ConnectionLost` and `Rejoined`, plus the
   offline guards described in Context. Restructure so the offline paths
   return *before* the trailing `self.correct().await?`. Keep the online
   paths as they are.
4. **`on_player_event`:** after classifying, `if !self.online { return Ok(()); }`,
   before the `active_is_local` check.
5. **`on_update`:**
   - Look up the member *before* `apply` for `MemberDisconnected` and
     `MemberReconnected`.
   - After a successful `apply`, return `MemberDropped`/`MemberBack`.
   - The existing media-mismatch notice is unchanged for the other
     variants.
6. **Tests:**
   - **Doctest on `handle`:** `ConnectionLost` then `Rejoined`.
     - The player was playing, so it gets a `Pause`.
     - `Notice::ConnectionLost`, then `Notice::Rejoined`.
     - `is_online()` goes false, then true.
   - **`#[cfg(test)]` in `session/tests.rs`:**
     - Offline `Request(Play)` gives `NotConnected`, with no gateway call.
     - Offline `Tick`: no ping, even after `PING_INTERVAL`.
     - Offline user `Paused` player event: no intent sent.
     - `ConnectionLost` while already paused: no player command.
     - `Rejoined` whose snapshot is paused at a new position: after the
       echo window has expired (advance the `ManualLocalClock` past
       `ECHO_WINDOW`) and a `Tick`, the correction seeks there.
     - `Rejoined` with a non-local active item gives `MediaMismatch`.
     - `MemberDisconnected`/`MemberReconnected` updates give
       `MemberDropped`/`MemberBack` with the right `Member`, and the view's
       `is_connected` follows.
     - `Rejoined` resets pending: a request sent before the loss no longer
       blocks correction.
     - The `ping_burst` after `Rejoined` sends `INITIAL_PINGS` pings.

### 3. `adapter-ws-client` (client)

1. **`lib.rs`:**

   ```rust
   /// Reconnection timing. `Default` is production.
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub struct Timing {
       /// No inbound frame for this long while in a room: the connection is lost.
       pub idle_timeout: Duration,
       /// Wait after the first failed attempt; doubles up to `max_retry`.
       pub first_retry: Duration,
       pub max_retry: Duration,
       /// Stop trying this long after the loss was noticed (the server's seat grace).
       pub give_up_after: Duration,
   }
   ```

   - `Default` is 30 s, 1 s, 15 s and 120 s. Make 30 s
     `pub const IDLE_TIMEOUT` and 120 s `pub const GIVE_UP_AFTER`, and give
     each a doc comment saying why: three pings, and the server's
     `RECONNECT_GRACE`. Use plain `Duration`s. `adapter-ws-client` may
     depend on `domain`, so you may derive `GIVE_UP_AFTER` from
     `domain::room::RECONNECT_GRACE` if it is a const expression;
     otherwise write the literal and reference the constant in the doc.
   - `WsGateway::connect_with(url, passphrase, timing)` does what
     `connect` does now, and also passes `url.to_owned()`,
     `passphrase.map(str::to_owned)` and `timing` into `connection::run`.
     `connect(url, passphrase)` becomes `connect_with(.., Timing::default())`.
   - Move the redial-and-hello part of `handshake` into a function that
     `connection.rs` can call. Keeping `handshake` in `lib.rs` as
     `pub(crate)` is fine.
2. **`connection.rs`:**
   - **The seat.** In `Wire`, store
     `seat: Option<Seat>` with `struct Seat { code: String, member_id: u64, token: String }`,
     with no derives that print the token. It is set from
     `RoomCreated`/`RoomJoined` (`room.code`, `member_id`,
     `reconnect_token`), replacing plan 016's `reconnect_token: _`.
   - **Split `End::Lost`** into `End::Lost` (transport: close frame,
     `Err`, `None`, the idle timeout, or a failed `send`) and
     `End::Violation` (today's protocol-violation and unexpected-frame
     breaks).
   - **The idle timeout,** as on the server:
     - Track `last_inbound`, reset on every `Input::Frame(Some(Ok(_)))`.
     - Add a `select!` arm on `sleep_until(last_inbound + timing.idle_timeout)`
       that breaks with `End::Lost`, only while `wire.seat.is_some()`.
       Before a room is joined there is no idle timeout, so connect-time
       behavior is unchanged.
   - **Restructure `run`** into an outer loop over connections:

     ```text
     loop {
         end = serve(&mut socket, &mut wire, ...)   // today's inner loop
         match end {
             Quiet(done)          -> close quietly, fire done, return
             Violation            -> close, send Disconnected, return
             Lost if seat is None -> close, send Disconnected, return     (as today)
             Lost                 -> send ConnectionLost; match reconnect(...) {
                                        Rejoined(new_socket, parts) -> wire.media = parts.media.clone();
                                                                       send Rejoined(parts); socket = new_socket; continue
                                        Gave up / fatal             -> send Disconnected, return
                                        Left(done)                  -> fire done, return   (no Disconnected)
                                        Dropped                     -> return              (command channel closed)
                                     }
         }
     }
     ```

     - Keep today's drop order for the final `Disconnected`: drop the
       waiters and commands first, as the existing comments say.
     - Fail any create/join waiters still pending with `Disconnected` when
       `ConnectionLost` is sent (normally there are none).
   - **`reconnect`:**
     - `let lost_at = Instant::now(); let mut delay = timing.first_retry;`
     - Loop:
       1. If `lost_at.elapsed() >= timing.give_up_after`, give up.
       2. Run one attempt under `timeout(CONNECT_TIMEOUT, attempt(...))`,
          inside a `select!` against `commands.recv()`.
       3. On success, return it. On a fatal reply, return fatal. On a
          retryable failure, run `select!` of `sleep(delay)` against
          `commands.recv()`, then `delay = (delay * 2).min(timing.max_retry)`.
     - While waiting, a `Request` command is dropped with a debug log, and
       the wait continues. `Leave` and `None` return at once.
   - **`attempt`:**
     1. Dial and hello, through the shared handshake. A `WrongPassphrase`
        or `unsupported_version` refusal is fatal; other connect errors
        are retryable.
     2. Send `ClientMessage::RejoinRoom { request_id: 1, code, member_id, token }`
        from the seat. Request ids are per connection, so `wire.last_id`
        restarts there. Set `wire.last_id = 1` after success, or keep a
        separate counter.
     3. Read frames, skipping ping and pong.
        - `RoomJoined { request_id: 1, member_id, room, reconnect_token }`:
          map with `mapping::view_parts(member_id, &room)`. A mapping error
          is retryable and logged. Return `(socket, parts)`, and update
          the seat's token from the reply (it is the same; storing it keeps
          one source).
        - `Error { request_id: Some(1), code }` with `CannotRejoin`,
          `RoomNotFound`, `WrongPassphrase` or `UnsupportedVersion` is
          fatal. Any other error is retryable.
        - Anything else, a close, or a socket error is retryable.
   - **Logs** go at info or warn: "connection lost; reconnecting", each
     failed attempt with its error at debug, "rejoined room {code}", and
     "gave up reconnecting: {reason}". Never log `token`.
3. **`tests/gateway.rs`:**
   - **Existing tests:** `server_close_is_disconnected` (not in a room) and
     `violations_disconnect` (a violation is final) must pass unchanged.
   - **New tests,** using `WsGateway::connect_with` with a fast `Timing`
     (`first_retry: 20 ms`, `max_retry: 100 ms`, `idle_timeout: 300 ms`,
     `give_up_after: 2 s` unless the test says otherwise) and the scripted
     `TcpListener` server. Keep the listener alive to accept the
     redial.
     - **`a_dropped_connection_rejoins`:**
       1. Join as Bo with token `token-2`, then drop the server socket.
       2. Expect `ConnectionLost`.
       3. Accept the redial. Expect hello (send welcome), then
          `RejoinRoom { code: "K7Q2XM", member_id: 2, token: "token-2", .. }`.
       4. Reply `room_joined` and expect `Rejoined(parts)`.
       5. Send a `member_left` on the new socket and expect it as an
          `Update`, which proves the new socket is live.
     - **`a_refused_rejoin_is_final`:** the redial is answered
       `cannot_rejoin`. Expect `Disconnected`, then the channel ends.
     - **`gives_up_after_the_window`:** use `give_up_after: 300 ms`, and
       drop the listener as well, so redials are refused. Expect
       `ConnectionLost`, then `Disconnected` within 2 s.
     - **`leave_while_reconnecting_is_quiet`:** with the listener dropped,
       after `ConnectionLost`, `gateway.leave()` returns and the channel
       ends with no `Disconnected`.
     - **`a_silent_server_is_lost`:** after joining, the server says
       nothing. Expect `ConnectionLost` within about 1 s.
     - **`requests_while_reconnecting_are_dropped`:** after
       `ConnectionLost`, `send_intent` returns `Ok(())`. Then the rejoin
       succeeds, and the redialed server's next frame is *not* a `Play`.

### 4. `bin-client` (client)

`event_loop::report` prints the new notices:
- `ConnectionLost`: warn, "lost the connection to the server; reconnecting
  (your player is paused)".
- `Rejoined`: info, "reconnected".
- `NotConnected`: warn, "not connected; that wasn't sent".
- `MemberDropped`: info, "{name} lost their connection".
- `MemberBack`: info, "{name} is back".

`main.rs` keeps `WsGateway::connect` (the default `Timing`). No other
change.

### 5. `bin-e2e` (both)

Add `a_dropped_guest_rejoins` to `tests/two_clients.rs`:

1. **A small TCP proxy helper.**
   - Bind `127.0.0.1:0`, and for each accepted socket connect to the
     server's address and spawn `tokio::io::copy_bidirectional`.
   - Keep each task's `AbortHandle` in an `Arc<Mutex<Vec<_>>>`.
   - `cut()` aborts them all, which drops both sockets. The listener keeps
     accepting, so a redial goes through.
2. **Ana and Bo.** Ana creates the room directly (`host_creates`). Bo
   joins through the proxy with
   `WsGateway::connect_with(proxy_url, Some(PASSPHRASE), fast timing)`.
   Generalise `guest_joins` to take the URL and the gateway, or add a
   sibling helper. Keep the existing test's calls unchanged.
3. **Play, then cut.**
   - `ana_plays(&mut ana, &mut bo)`, which plays at revision 3.
   - `server_clock.advance(Millis(5_000))`.
   - `proxy.cut()`.
4. **Ana's side.** Ana handles `MemberDisconnected { member: 2, revision: 4 }`,
   which gives `Notice::MemberDropped` for Bo. Then
   `PlaybackChanged(paused at 5_000, revision 5)`, which gives `None`.
5. **Bo's side.**
   - Bo handles `ConnectionLost`, which gives `Notice::ConnectionLost`, and
     `bo.player.take_commands()` contains `PlayerCommand::Pause`.
   - Then Bo handles `Rejoined(parts)`, which gives `Notice::Rejoined`.
     `bo.session.view().revision()` is `Revision(6)`, the active item is
     paused at 5 000, and `bo.session.is_online()` is true.
   - Pump Bo's `INITIAL_PINGS` pongs. Don't assert exact correction
     commands: Bo's manual clock hasn't moved, so the echo from the offline
     pause is still pending.
6. **Ana sees Bo come back:** `MemberReconnected { member: 2, revision: 6 }`
   gives `Notice::MemberBack`. Ana and Bo both end at `Revision(6)`.
7. **Clean up:** both sessions `leave()`. Don't reuse `both_leave`, whose
   revisions are hard-coded.

Note: `pump` asserts `Ok(None)` notices, so handle the notice-producing
events directly rather than through `pump`.

### 6. `docs/architecture.md`

- **Ports, `SessionGateway`:** add `ConnectionLost` and
  `Rejoined(RoomViewParts)` to the `ServerEvent` list, with the ordering
  guarantee, and add the reworded meaning of `Disconnected`.
- **Crate layout:**
  - In the `adapter-ws-client` row, add "reconnects and rejoins on
    transport loss (`Timing`, `connect_with`)".
  - In the `bin-client` row, add "rides out drops".
- **Decisions:**
  - Replace "No dead-link timeout in the client adapter yet" with **"The
    client adapter reconnects"** (plan 017). Cover:
    - Transport loss versus violation versus loss before a seat.
    - The idle timeout of 30 s.
    - The backoff of 1 s doubling to 15 s, giving up at 120 s.
    - The fatal codes.
    - The token staying in the adapter.
    - Requests dropped while offline.
  - Add **"The session pauses and holds while offline"** (plan 017):
    - The pause on `ConnectionLost` mirrors the server's auto-pause.
    - Nothing is sent while offline, and the user gets `NotConnected`.
    - `Rejoined` rebuilds the view, resets pending, and keeps the clock
      samples.
- **Roadmap item 7:** mark plan 017 [done] and the item [done].
- **Status paragraph at the top:** add reconnecting (plans 015-017).

## Acceptance checks

- `bash scripts/check.sh` passes all four steps.
- `cargo test -p adapter-ws-client --test gateway`: the six new tests pass,
  and `server_close_is_disconnected` and `violations_disconnect` pass
  unchanged. Run it 3 times in a row; the timer tests must be stable.
- `cargo test -p app client::session`: the new session tests pass.
- `cargo test -p bin-e2e`: `a_dropped_guest_rejoins` and the two existing
  tests pass. Run it 3 times.
- `grep -rn "token" crates/adapter-ws-client/src | grep -iE "tracing|debug!|info!|warn!"`
  finds nothing that logs a token.
- `git diff --stat` touches only the files in "Files to touch".

## Out of scope

- Any protocol or server change.
- Reconnecting before a room is joined, or redialing after a protocol
  violation.
- Rejoining with a different file, or re-fingerprinting.
- A UI for reconnect state beyond the log lines (egui is Roadmap 6).
- Persisting the token across client restarts.
- Open questions 4, 7 and 10.

## Risks / notes for the implementer

- **The biggest risk is the `select!` in the reconnect loop.** The
  attempt future and the backoff sleep must both lose to a `Leave` command.
  Hold the attempt as a pinned future in the `select!`. Don't `await` it
  outside one.
- **The event-order guarantee:** send `ConnectionLost` before any redial,
  and send nothing else until `Rejoined`/`Disconnected`. Broadcasts on the
  new socket are read only after `Rejoined` is sent, because the outer
  loop's `serve` reads them.
- **`wire.media` must be updated from the rejoin snapshot** before the new
  socket's broadcasts are mapped. Otherwise a `playback_changed` for the
  active item fails to map and becomes a violation.
- **e2e: the server sees the cut at once** (the proxy drops its upstream
  socket), so Ana's `MemberDisconnected` arrives promptly. If Bo's redial
  reaches the server *before* the server has processed the close, the
  rejoin "takes over" and Ana sees no disconnect. To avoid that, wait until
  Ana has received `MemberDisconnected` before you do anything Bo-side;
  Bo's redial goes through the proxy anyway. If it still races, give Bo's
  `Timing` `first_retry: 200 ms` and make the *first* attempt wait too, but
  only in the test, through the `Timing` (do not change the production
  policy). Report it if you need this.
- **`FakePlayer` doesn't emit events by itself,** so the offline `Pause`'s
  echo stays pending under a manual clock. The plan's e2e assertions avoid
  depending on corrections after `Rejoined`. The session test that checks
  the correction advances the clock past `ECHO_WINDOW` first.
- **An existing test changing behavior,** other than through the new
  events, means stop and report. Watch the `bin-client` event-loop tests
  and the session tests.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 151k
  tokens, 54 tool uses, about 18 minutes.
- **Verification (Opus):** read the client adapter's `run`, `reconnect`
  and `attempt`, the `ConnectError` to `AttemptError` mapping, and
  `ClientSession::handle`, against the plan.
  - A `Leave` beats both the attempt and the backoff sleep (both are
    pinned in a `select!`).
  - The event order is `ConnectionLost`, then exactly one of `Rejoined` or
    `Disconnected`.
  - `wire.media` is refreshed before the new socket is served.
  - A violation and a loss before a seat stay final.
  - The token is never logged.
  - The session pauses on loss, holds while offline, and rebuilds and
    resets pending on rejoin.
  - There is no new `#[allow]` or `#[expect]`, and `Cargo.lock` is
    unchanged.
- **Deviations, accepted:**
  - `gives_up_after_the_window` waits up to 5 s. On Windows a refused
    connect takes about 2 s, and the give-up check runs between attempts,
    as planned.
  - Any refused `hello` during a rejoin is fatal. `handshake` drops the
    error code, but the server only refuses `hello` for the version or the
    passphrase, and both are fatal anyway.
  - `Reconnect::Rejoined` boxes its payload (clippy `large_enum_variant`).
- **Note, not changed:** the old socket's close is awaited, for up to
  `CLOSE_TIMEOUT` (2 s), before `ConnectionLost` is sent. That is a small
  delay to the user's notice.
- **Checks (re-run here):**
  - `scripts/check.sh` passes 4/4, with 396 tests.
  - `adapter-ws-client --test gateway` passed 3 times in a row (21/21
    each).
  - `bin-e2e --test two_clients` passed 3 times in a row (3/3 each,
    including `a_dropped_guest_rejoins`).
