# Plan 011: server passphrase, checked at `hello`

## Context / why

Roadmap item 5 (architecture.md, Roadmap) still lists "a server passphrase
(needed before deployment)". Open question 9 (architecture.md, Open
questions) explains why: the server will sit behind Tailscale Funnel, which
is public, and `ts.net` hostnames show up in certificate-transparency logs,
so scanners will find it. Its recommendation is one server-wide passphrase:
a `COWATCHER_*` setting on the server, preconfigured in the client, and
checked at `hello`.

**Decisions settled with the user (the verifier records them in
architecture.md; the implementer does not edit docs):**
- **The server runs open when no passphrase is set**, and logs a warning at
  startup. Local dev and `cargo run` keep working as they do now.
- **The client gets the passphrase at runtime** (`--passphrase` /
  `COWATCHER_PASSPHRASE`). **Its default is baked in at compile time** from
  the same variable via `option_env!`. `--server`'s default gets the same
  treatment from `COWATCHER_SERVER`, so a release build for the partner's
  zip needs no flags. The passphrase can be read from the `.exe`, which is
  fine for a zip sent only to the partner.

**Settled here (the design):**
- **Wire:** `hello` gets an optional field `passphrase: Option<String>`
  (`#[serde(default)]`, serialized as `null` when absent, like the
  existing `request_id: null`). `ErrorCode` gets a new variant,
  `WrongPassphrase` (`"wrong_passphrase"`). This is an additive change.
  The protocol stays at v1 (Decisions: "The protocol stays at v1 until the
  server is first deployed"), so **do not bump `PROTOCOL_VERSION`**.
- **Server semantics at `hello`:** the version is checked first. A wrong
  version still gets `unsupported_version` whatever the passphrase is. Then,
  if the server has a passphrase, a `hello` whose `passphrase` is missing,
  `null`, or not exactly equal (byte for byte, no trimming) gets
  `error { request_id: null, code: wrong_passphrase, message: "wrong or
  missing passphrase" }` and the connection is closed, the same way as
  `unsupported_version`. A server with no passphrase ignores the field.
- **Where the check lives:** in `adapter-ws-server`, next to the version
  check in `decide_awaiting_hello`. Admission happens at the transport, not
  under a room rule. `domain` and `app` never see the passphrase. **No new
  port, no new use case, no new dependency edge.** One new external
  dependency: `thiserror` (already a workspace dependency) is added to
  `adapter-ws-server` for `BlankPassphrase`. Adapters may take external
  crates.
- **Comparison:** when the lengths match, every byte is compared (an XOR/OR
  fold), so timing reveals at most the length. That is enough against
  attackers on the internet. There is no rate limiting (see Out of scope).
- **Client:** `WsGateway::connect(url, passphrase: Option<&str>)`. A
  `wrong_passphrase` error during the handshake becomes a new
  `ConnectError::WrongPassphrase`, so the future UI can ask again. Any
  other error reply is still `Refused(message)`.

Verified facts (clap 4.6.10, checked in a scratch crate; don't re-derive
them):
- `#[arg(long, env = "X", default_value = CONST)]` compiles both for
  `CONST: &'static str` (with a `String` field) and for
  `CONST: Option<&'static str>` (with an `Option<String>` field).
  `Option<&'static str>` implements `IntoResettable<OsStr>`, and `None`
  means no default.
- `const DEFAULT_SERVER: &str = match option_env!("COWATCHER_SERVER") {
  Some(url) => url, None => "ws://127.0.0.1:7878/ws" };` is a valid const.
  Cargo rebuilds when the build-time variable changes, and a runtime env
  var or flag still overrides the baked-in default.
- `hide_env_values = true` together with `hide_default_value = true` keeps
  the value out of `--help`, which shows only `[env: COWATCHER_PASSPHRASE]`.
  `Arg::is_hide_env_values_set()` and `Arg::is_hide_default_value_set()`
  exist for tests.
- **An env var set to the empty string yields `Some("")`, not `None`.**
  Hence the blank check on the server (startup error) and the empty-to-`None`
  filter on the client.
- Serde derive already treats a missing `Option` field as `None`. The
  explicit `#[serde(default)]` follows the wire-protocol skill's rule for
  optional fields. The existing test `rejects_unknown_type_and_missing_field`
  (a `hello` without `protocol_version`) still fails to parse, as it should.
- The toolchain is 1.100.1, so `Option::is_none_or` (stable since 1.82) is
  available.

## Skills to load

`wire-protocol, ports-and-adapters, rust-idioms, testing-patterns`

## Files to touch (and nothing else)

- `crates/protocol/src/lib.rs` (shared): the `Hello` field, the
  `ErrorCode::WrongPassphrase` variant, and fixture tests.
- `crates/adapter-ws-server/Cargo.toml` (server): add `thiserror.workspace = true`.
- `crates/adapter-ws-server/src/passphrase.rs` (server, **new**):
  `Passphrase`, `BlankPassphrase`.
- `crates/adapter-ws-server/src/lib.rs` (server): `mod passphrase`, the
  re-exports, `Shared`, and the `router` signature.
- `crates/adapter-ws-server/src/connection.rs` (server): thread the
  passphrase into `decide`/`decide_awaiting_hello`, and change `run`'s
  state type.
- `crates/adapter-ws-server/tests/rooms.rs` (server): call-site updates
  and the new tests.
- `crates/adapter-ws-client/src/lib.rs` (client): `connect`/`handshake`
  signatures and `ConnectError::WrongPassphrase`.
- `crates/adapter-ws-client/tests/gateway.rs` (client): call-site updates
  and the new tests.
- `crates/adapter-ws-client/src/mapping.rs` (client): only
  `| ErrorCode::WrongPassphrase` in `reject_reason`'s `RejectReason::Internal`
  group (next to `UnsupportedVersion`), and a
  `(ErrorCode::WrongPassphrase, RejectReason::Internal)` row in
  `reject_reason_table`. The code only arrives during the handshake, which
  `handshake()` handles; the match is exhaustive, so it needs the arm anyway.
- `crates/bin-server/src/main.rs` (server): the `--passphrase` arg, the
  wiring, and the warning.
- `crates/bin-client/src/main.rs` (client): the build-time defaults, the
  `--passphrase` arg, the `connect` call, and tests.
- `crates/bin-e2e/tests/two_clients.rs` (both): a protected server, and a
  refusal test.

Must NOT be modified: `domain`, `app`, any `Cargo.toml` other than
`adapter-ws-server`'s, `crates/adapter-ws-client/src/connection.rs` (a `Welcome` or `Error`
after the handshake is already handled there; don't touch it), anything in
`adapter-ws-client/src/mapping.rs` beyond the one arm and table row above, `adapter-ws-server/src/mapping.rs` and
`events.rs`, `docs/` (the verifier updates architecture.md), and
`PROTOCOL_VERSION`.

## Steps

### 1. `protocol` (shared)

In `ClientMessage`:

```rust
Hello {
    protocol_version: u32,
    /// The server's passphrase; `null` or absent when the client has none.
    #[serde(default)]
    passphrase: Option<String>,
},
```

In `ErrorCode`, add `WrongPassphrase` directly after `UnsupportedVersion`.

Tests in the existing `mod tests`:
- Replace the `hello` test with fixtures for both shapes:
  `Hello { protocol_version: 1, passphrase: Some("open sesame".into()) }`
  ↔ `{"type":"hello","protocol_version":1,"passphrase":"open sesame"}`,
  and `passphrase: None` ↔
  `{"type":"hello","protocol_version":1,"passphrase":null}`.
- `hello_without_passphrase_parses`:
  `serde_json::from_str::<ClientMessage>(r#"{"type":"hello","protocol_version":1}"#)`
  equals `Hello { protocol_version: 1, passphrase: None }`.
- `wrong_passphrase_error`: `assert_wire` of
  `Error { request_id: None, code: WrongPassphrase, message: "m" }` ↔
  `{"type":"error","request_id":null,"code":"wrong_passphrase","message":"m"}`.

### 2. `adapter-ws-server` (server)

**`src/passphrase.rs`** (new):

```rust
//! The server-wide passphrase a client must send in `hello`.

use std::fmt;

/// The passphrase every client must send in `hello`. Never blank. Its
/// `Debug` output hides the value, so logging it is safe.
///
/// (doctest: `new("correct horse")?`; admits `Some("correct horse")`;
/// rejects `Some("correct horsE")`, `Some("correct")`,
/// `Some("correct horse ")`, and `None`; `format!("{p:?}")` is
/// `"Passphrase(..)"`; end with `# Ok::<(), adapter_ws_server::BlankPassphrase>(())`)
pub struct Passphrase(String);

/// A passphrase that is empty or only whitespace.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the passphrase must not be blank")]
pub struct BlankPassphrase;

impl Passphrase {
    /// Wraps `value` unchanged (no trimming).
    ///
    /// # Errors
    ///
    /// [`BlankPassphrase`] if `value` is empty or only whitespace.
    /// (doctest: `Passphrase::new("")` and `Passphrase::new("  \t")` are both
    /// `Err(BlankPassphrase)`; match with `matches!` or `.err()`, because
    /// `Passphrase` has no `PartialEq`)
    pub fn new(value: impl Into<String>) -> Result<Self, BlankPassphrase> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(BlankPassphrase);
        }
        Ok(Passphrase(value))
    }

    /// Whether `given` is exactly this passphrase. When the lengths match,
    /// every byte is compared, so timing reveals at most the length.
    #[must_use]
    pub fn admits(&self, given: Option<&str>) -> bool {
        given.is_some_and(|given| same_bytes(self.0.as_bytes(), given.as_bytes()))
    }
}

fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(..)")
    }
}
```

Write the doctests described in the parentheses as real `///` examples.
Don't derive `Clone`, `PartialEq`, or `Display`: nothing needs them, and
`Display` would make the value easy to leak.

**`src/lib.rs`:**
- Add `mod passphrase;` and `pub use passphrase::{BlankPassphrase, Passphrase};`.
- Add the shared router state:

```rust
/// What every connection shares: the use cases and the passphrase, if any.
pub(crate) struct Shared<R, I, C> {
    pub(crate) handlers: Handlers<R, I, C>,
    pub(crate) passphrase: Option<Passphrase>,
}
```

- `router` becomes
  `pub fn router<R, I, C>(handlers: Handlers<R, I, C>, passphrase: Option<Passphrase>) -> Router`
  (same bounds), with `.with_state(Arc::new(Shared { handlers, passphrase }))`.
  Its doc comment says that with `Some`, every `hello` must carry the
  passphrase or the connection gets `wrong_passphrase` and is closed, and
  that `None` admits everyone.
- `ws_handler`'s extractor becomes `State(state): State<Arc<Shared<R, I, C>>>`.
  The body is unchanged.

**`src/connection.rs`:**
- Import `crate::Shared` and `crate::passphrase::Passphrase`.
- `run<R, I, C>(mut socket: WebSocket, shared: Arc<Shared<R, I, C>>)`.
  Inside, `handle_message(&shared.handlers, shared.passphrase.as_ref(), &state, &mut events, &message)`,
  and the leave at the end uses `shared.handlers.leave_room`. Nothing else
  in the loop changes.
- `handle_message` gets a `passphrase: Option<&Passphrase>` parameter
  after `handlers` and calls `decide(state, passphrase, message)`.
- `decide(state, passphrase: Option<&Passphrase>, message)` passes the
  passphrase only to `decide_awaiting_hello(passphrase, message)`.
  `decide_ready` and `decide_in_room` don't change: their
  `ClientMessage::Hello { .. }` patterns already ignore the new field.
- `decide_awaiting_hello`'s two `Hello` arms become three, **in this
  order** (version first):

```rust
ClientMessage::Hello { protocol_version, .. } if *protocol_version != PROTOCOL_VERSION => Step {
    /* the existing unsupported_version reply, close: true */
},
ClientMessage::Hello { passphrase: given, .. }
    if !required.is_none_or(|p| p.admits(given.as_deref())) =>
{
    tracing::info!("refused a connection: wrong or missing passphrase");
    Step {
        reply: error(None, ErrorCode::WrongPassphrase, "wrong or missing passphrase"),
        next: stay,
        close: true,
    }
}
ClientMessage::Hello { .. } => Step::reply(ServerMessage::Welcome { protocol_version: PROTOCOL_VERSION }, ConnState::Ready),
```

  (The parameter is named `required: Option<&Passphrase>` here, so that it
  doesn't shadow the field binding.) `run` already sends the reply and then
  a `Close` frame when `step.close` is true, so the closing needs no new
  code.

**`tests/rooms.rs`:**
- `hello()` and the `protocol_version: 999` hello get `passphrase: None`.
- Refactor the start helper: `async fn start_with(passphrase: Option<Passphrase>) -> (SocketAddr, Arc<InMemoryRooms>, Arc<ManualClock>)`
  holds today's body, passing `router(handlers, passphrase)`.
  `start_with_clock()` becomes `start_with(None).await`. Add
  `async fn start_protected() -> SocketAddr` that calls
  `start_with(Some(Passphrase::new(SECRET).unwrap()))` with
  `const SECRET: &str = "correct horse";`.
- Add `fn hello_with(passphrase: Option<&str>) -> ClientMessage` (version
  `PROTOCOL_VERSION`), and a helper `async fn expect_closed(client: &mut Client)`
  that holds the closing assertion now inline in `unsupported_version_closes`
  (`matches!(next, None | Some(Ok(Message::Close(_)) | Err(_)))` within 5 s).
  Use it there too.
- New tests:
  1. `the_right_passphrase_is_welcomed`: protected server,
     `hello_with(Some(SECRET))` → `Welcome { protocol_version: 1 }`, then a
     `create` succeeds (`RoomCreated`).
  2. `a_wrong_passphrase_closes`: `hello_with(Some("correct horsE"))` →
     `expect_error(.., None, &ErrorCode::WrongPassphrase)`, then
     `expect_closed`.
  3. `a_missing_passphrase_closes`: `hello_with(None)` → the same as
     test 2.
  4. `requests_before_hello_still_need_hello`: protected server, a
     `create` before `hello` → `HelloRequired` with `Some(1)`, and the
     connection stays open: a following `hello_with(Some(SECRET))` gets
     `Welcome`.
  5. `the_version_is_checked_before_the_passphrase`: protected server,
     `Hello { protocol_version: 999, passphrase: Some("nope".into()) }` →
     `UnsupportedVersion`, then closed.
  6. `an_open_server_ignores_a_passphrase`: `start().await`,
     `hello_with(Some("anything"))` → `Welcome`.

### 3. `adapter-ws-client` (client)

**`src/lib.rs`:**
- `use protocol::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};`
- Add a `ConnectError` variant directly before `Refused`:

```rust
/// The server answered `hello` with `wrong_passphrase`.
#[error("the server refused the passphrase")]
WrongPassphrase,
```

- `async fn handshake(url: &str, passphrase: Option<&str>)`. The hello
  is `ClientMessage::Hello { protocol_version: PROTOCOL_VERSION, passphrase: passphrase.map(str::to_owned) }`.
  In the reply match, put this arm **before** the generic `Error` arm:
  `Ok(ServerMessage::Error { code: ErrorCode::WrongPassphrase, .. }) => Err(ConnectError::WrongPassphrase),`.
- `pub async fn connect(url: &str, passphrase: Option<&str>)` passes it
  to `handshake(url, passphrase)`. Doc changes: add a sentence saying
  "`passphrase` is sent in `hello`; pass `None` for a server without one."
  The doctest calls `WsGateway::connect("ws://127.0.0.1:7878/ws", Some("correct horse"))`.
  `# Errors` gets the line `- [`ConnectError::WrongPassphrase`]: the server refused the passphrase.`

**`tests/gateway.rs`:**
- `handshake(listener)` asserts `Hello { protocol_version: 1, passphrase: None }`.
  Every `WsGateway::connect(&url)` becomes `connect(&url, None)`. That
  covers `connected()`, `refused_hello_is_a_connect_error`, and the ignored
  `wss_handshake_reaches_a_public_server`.
- New tests:
  1. `connect_sends_the_passphrase`: a script accepts, asserts
     `recv(..) == Hello { protocol_version: 1, passphrase: Some("correct horse".into()) }`,
     and sends `Welcome`. `connect(&url, Some("correct horse"))` is `Ok`.
  2. `a_wrong_passphrase_is_its_own_connect_error`: the script replies
     `Error { request_id: None, code: ErrorCode::WrongPassphrase, message: "wrong or missing passphrase".into() }`.
     The result matches `Err(ConnectError::WrongPassphrase)`. Copy the
     `tokio::join!` and returned-`server` pattern of
     `refused_hello_is_a_connect_error`, so the socket isn't dropped before
     the client reads.

### 4. `bin-server` (server)

In `Args`:

```rust
/// Passphrase clients must send to connect. Prefer the environment
/// variable (a flag shows up in `ps`). Unset: anyone who can reach the
/// server can use it.
#[arg(long, env = "COWATCHER_PASSPHRASE", hide_env_values = true)]
passphrase: Option<String>,
```

In `main`, after `Args::parse()`:

```rust
let passphrase = args
    .passphrase
    .map(Passphrase::new)
    .transpose()
    .context("invalid COWATCHER_PASSPHRASE / --passphrase")?;
if passphrase.is_none() {
    tracing::warn!("no passphrase set (COWATCHER_PASSPHRASE): anyone who can reach this server can use it");
}
```

`args.passphrase` is moved there, but `args.bind` is `Copy`, so the later
uses still compile. The serve call becomes `router(handlers, passphrase)`.
Import `adapter_ws_server::Passphrase`.

### 5. `bin-client` (client)

Above `Args`:

```rust
/// `--server`'s default: `COWATCHER_SERVER` at build time, else localhost.
const DEFAULT_SERVER: &str = match option_env!("COWATCHER_SERVER") {
    Some(url) => url,
    None => "ws://127.0.0.1:7878/ws",
};
/// `--passphrase`'s default: `COWATCHER_PASSPHRASE` at build time, if set.
const DEFAULT_PASSPHRASE: Option<&str> = option_env!("COWATCHER_PASSPHRASE");
```

In `Args`, `server`'s attribute becomes
`#[arg(long, env = "COWATCHER_SERVER", default_value = DEFAULT_SERVER)]`.
Add after it:

```rust
/// The server's passphrase, if it has one.
#[arg(
    long,
    env = "COWATCHER_PASSPHRASE",
    default_value = DEFAULT_PASSPHRASE,
    hide_env_values = true,
    hide_default_value = true
)]
passphrase: Option<String>,
```

Update the struct's doc or the module doc only if it lists the flags (it
doesn't today, so leave it alone). The connect call becomes:

```rust
let passphrase = args.passphrase.as_deref().filter(|p| !p.is_empty());
let (gateway, mut server_events) = WsGateway::connect(&args.server, passphrase)
```

The existing `.with_context(|| format!("connecting to {}", args.server))`
stays. anyhow's `{:#}` prints "the server refused the passphrase" in the
error chain.

Tests (`mod tests`, add `use clap::CommandFactory;`):
- Rename `server_defaults_to_localhost` to `server_defaults_to_the_built_in_url`.
  Keep the runtime-`COWATCHER_SERVER` early return, and assert
  `args.server == DEFAULT_SERVER`.
- `passphrase_flag_is_read`: `parse(&["--name", "Ana", "--file", "f.mkv", "--passphrase", "x"]).passphrase == Some("x".into())`.
- `passphrase_is_hidden_from_help`: find the `passphrase` arg in
  `Args::command().get_arguments()` and assert both
  `is_hide_env_values_set()` and `is_hide_default_value_set()`.

### 6. `bin-e2e` (both)

- `use adapter_ws_client::{ConnectError, WsGateway};` and add `Passphrase`
  to the `adapter_ws_server` import. Add `const PASSPHRASE: &str = "correct horse";`.
- `start_with_clock`: `router(handlers, Some(Passphrase::new(PASSPHRASE).unwrap()))`.
- Both `WsGateway::connect(&url)` calls become
  `WsGateway::connect(&url, Some(PASSPHRASE))`. The existing scenario must
  pass unchanged otherwise.
- New `#[tokio::test] async fn a_wrong_passphrase_is_refused()`: start the
  server and build `let url = format!("ws://{addr}/ws");` (the same URL
  `parts` builds). Assert
  `matches!(WsGateway::connect(&url, Some("wrong")).await, Err(ConnectError::WrongPassphrase))`,
  and the same for `None`. Map `Ok` to `()` before formatting a failure
  message, as `wss_handshake_reaches_a_public_server` does, because
  `WsGateway` has no `Debug`.

## Acceptance checks

Beyond `scripts/check.sh` passing:
- `cargo test -p protocol`: the two hello fixtures, the missing-field
  parse, and the `wrong_passphrase` fixture pass.
- `cargo test -p adapter-ws-server`: the six new tests pass, and so do the
  `Passphrase` doctests (`--doc`).
- `cargo test -p adapter-ws-client`: the two new tests pass.
- `cargo test -p bin-e2e`: `two_clients_stay_in_step` and
  `a_wrong_passphrase_is_refused` pass.
- `cargo test -p bin-client` passes.
- Baked-in default (manual): `COWATCHER_PASSPHRASE=baked cargo build -p bin-client`,
  then `target/debug/cowatcher-client --help` shows
  `[env: COWATCHER_PASSPHRASE]` and **does not** contain `baked`. Rebuild
  with `cargo build -p bin-client` (env unset) afterwards.
- Server warning (manual): `cargo run -p bin-server` logs the "no
  passphrase set" warning. `COWATCHER_PASSPHRASE= cargo run -p bin-server`
  exits with an error about the blank passphrase.
- `grep -rn 'passphrase' crates/domain crates/app` finds nothing.

## Out of scope

- Rate limiting, delays after a wrong passphrase, or banning IPs. A long
  passphrase is the defense. Note this in the summary, and don't add it.
- Asking for the passphrase interactively, and config files next to the
  exe (the egui UI and packaging belong to roadmap item 6).
- Chat, reconnecting (Open question 6), and the Windows named pipe.
- Any change to `domain` or `app`, and any new port or use case for
  admission.
- architecture.md and any other docs (the verifier updates them).

## Risks / notes for the implementer

- **Every `ClientMessage::Hello { protocol_version: .. }` struct literal
  stops compiling** until it gets `passphrase`. `cargo check --workspace --tests`
  lists them all. Patterns with `..` are fine as they are.
- **Arm order in `decide_awaiting_hello` matters:** the version arm must
  come first, or test 5 fails. If the `is_none_or` guard reads backwards,
  remember that it is "refuse unless (no passphrase required, or the given
  one is admitted)".
- **The empty string:** on the server, `Passphrase::new` rejects it, so a
  blank `COWATCHER_PASSPHRASE=` is a startup error and not an open server.
  That is intended. On the client, `filter(|p| !p.is_empty())` turns it into
  `None`. Don't trim the client's value: the server compares exactly.
- **`hide_default_value` matters**, not just `hide_env_values`. Without it,
  a baked-in passphrase prints in `--help` as `[default: ...]`.
- If clippy pedantic flags `same_bytes` or `new` (for example
  `needless_pass_by_value` or `must_use_candidate`), apply its suggestion
  as long as the behavior doesn't change, and list it as a deviation.
  Don't switch to `==` on the strings.
- Closing after `wrong_passphrase` needs no new code. `run` already sends
  the reply, then `Close`, when `step.close` is true. If test 2 sees no
  close, check that the arm sets `close: true` before suspecting `run`.
- A test that fails with "timed out" in `gateway.rs` usually means the
  scripted server dropped its socket early. Return the `server` from the
  script future, as the existing refusal test does.

## Routing log

- **Implementer:** `plan-implementer` agent; two round-trips. About 91k
  tokens in total, 21 tool uses, about 154 s.
- **Round-trip 1 stopped correctly on a plan error:** the plan said not to
  touch `adapter-ws-client/src/mapping.rs`, but `reject_reason` matches
  every `ErrorCode` exhaustively, so the new variant didn't compile. The
  verifier amended "Files to touch" to allow one arm
  (`WrongPassphrase` → `RejectReason::Internal`, next to
  `UnsupportedVersion`) and one `reject_reason_table` row. Lesson for
  plan authors: grep for exhaustive matches on an enum before adding a
  variant.
- **Deviations:** none besides that amendment. `Cargo.lock` gained the
  `thiserror` line, as adding the dependency implies. No scope creep, no
  new `#[allow]`/`#[expect]`, and nothing outside "Files to touch" changed.
- **Verification (re-run by the verifier):** `scripts/check.sh` passed
  (fmt, clippy, 302 tests passed with 1 ignored, deps). The `domain`/`app`
  grep is clean. A build with `COWATCHER_PASSPHRASE=baked` shows only
  `[env: COWATCHER_PASSPHRASE]` in `--help`, without `baked`. After a
  rebuild with the variable unset, the binary has no `baked`. With no
  passphrase the server logs the warning, and a blank one exits 1 with
  "the passphrase must not be blank".
- **Not run:** a hand test against the real deployment over Funnel.
- **Docs:** architecture.md records the passphrase decision. Open question
  9 is answered, and the status line, Roadmap, Users and deployment, and
  Wire protocol sections are updated.
