# Plan 013: Windows client (mpv over a named pipe, bundled `mpv.exe`, cross-compile)

## Context / why

Roadmap item 6 (architecture.md, Roadmap) includes Windows packaging for
the partner (see Users and deployment: a zip with the client and
`mpv.exe`). This plan does the code side of that. The zip itself, `egui`,
and deployment come later. It has three parts:

1. **`adapter-player-mpv` on Windows.** Plan 008 left the named pipe as a
   follow-up. `connection::run` is already generic over
   `S: AsyncRead + AsyncWrite + Send + 'static`, so only `lib.rs` changes.
   It is the crate's one Windows compile error today:
   `cargo clippy -p adapter-player-mpv --target x86_64-pc-windows-gnu`
   reports exactly `unresolved import tokio::net::UnixStream` (lib.rs:28).
2. **Finding `mpv.exe` next to the client** in `bin-client`. The zip puts
   both in one folder, and the partner has no mpv on `PATH`.
3. **Checking that the client cross-compiles** to `x86_64-pc-windows-gnu`
   with aws-lc-rs. The plan 007 decision ("Client TLS") marks this as
   unverified, with native-tls as the fallback.

**Verified while planning (do not re-investigate):**
- **The cross-compile works with aws-lc-rs; native-tls is not needed.**
  This machine now has the `x86_64-pc-windows-gnu` rustup target and the
  `mingw-w64` apt package (`x86_64-w64-mingw32-gcc` 13, the `-win32`
  thread model). I made a throwaway version of the step 1 change (since
  reverted). With it, `cargo build -p bin-client --target
  x86_64-pc-windows-gnu --release` linked a 12.9 MB `cowatcher-client.exe`.
  `cargo clippy -p adapter-player-mpv -p bin-client --target
  x86_64-pc-windows-gnu --all-targets -- -D warnings` was clean.
- **No nasm or cmake is needed.** aws-lc-sys 0.48.0 builds with its `CC`
  builder. rustls's default features enable aws-lc-sys's `prebuilt-nasm`
  feature (`cargo tree -e features -i aws-lc-sys` shows it), so it links
  prebuilt `.obj` files and prints only the warning "NASM command not
  found". That warning is harmless.
- **The `.exe` imports only Windows system DLLs:** kernel32, ntdll,
  msvcrt, ws2_32, userenv, bcryptprimitives, and
  api-ms-win-core-synch-l1-2-0 (from `x86_64-w64-mingw32-objdump -p`).
  There is no `libgcc_s_seh-1.dll` or `libwinpthread-1.dll`, so the zip
  needs only the client and mpv.
- **The mpv manual (`--input-ipc-server`):** "On Windows, named pipes are
  used, so the path refers to the pipe namespace (`\\.\pipe\<name>`). If
  the `\\.\pipe\` prefix is missing, mpv will add it automatically." The
  protocol is the same newline-delimited JSON. We pass the full
  `\\.\pipe\...` name, because the client side has to open that exact name.
- **tokio 1.54.1:** `tokio::net::windows::named_pipe::ClientOptions::new()
  .open(name) -> io::Result<NamedPipeClient>` is **synchronous** (no
  `.await`). It is under the `net` feature, which the adapter already
  enables. `NamedPipeClient` implements `AsyncRead + AsyncWrite` and is
  `Send + 'static`. Until mpv creates the pipe, `open` fails with
  `NotFound`. It fails with `ERROR_PIPE_BUSY` (231) if every instance is
  taken. The existing `connect` loop retries on any error until the child
  exits or `START_TIMEOUT`, so both cases are already handled. Do not add
  special cases for them.
- **A pipe leaves no file behind.** Only the Unix socket file needs
  removing after mpv exits (plan 008 decision "mpv exiting ends the
  player's event channel").

Nothing here can be run on Windows from this machine (no Wine, no Windows
host). On Windows, the code is checked by compiling only. The first real
run will be the partner's, when the zip is packaged.

## Skills to load

`ports-and-adapters`, `rust-idioms`, `testing-patterns`

## Files to touch (and nothing else)

- `crates/adapter-player-mpv/src/lib.rs`: adapter, client side. The
  platform split: pipe name, connect, and IPC file removal.
- `crates/adapter-player-mpv/src/connection.rs`: adapter, client side.
  Replace the one `tokio::fs::remove_file` call with the new helper.
- `crates/bin-client/src/main.rs`: composition root, client. Add the
  `mpv_program` lookup and its unit tests.
- `rust-toolchain.toml`: add the Windows target.
- `scripts/check-windows.sh`: **new**. The Windows cross-check.
- `CLAUDE.md`: the Setup and Commands sections only.
- `docs/architecture.md`: Roadmap item 3, the Crate layout rows for
  `adapter-player-mpv` and `bin-client`, the plan 007 "Client TLS"
  decision, the status paragraph at the top, and new plan 013 decisions.

**Must NOT be modified:** `domain`, `app`, `protocol`, any other adapter,
`crates/adapter-player-mpv/src/{ipc,tracker}.rs`,
`crates/adapter-player-mpv/tests/player.rs`, every `Cargo.toml`
(no new dependencies or features: `tokio`'s `net` already covers named
pipes), `Cargo.lock`, and `scripts/check.sh`.

This plan adds no new port, protocol message, dependency edge, or external
crate.

## Steps

### 1. `adapter-player-mpv` (client): `lib.rs`

1. Replace `use tokio::net::UnixStream;` with a platform alias:

   ```rust
   #[cfg(unix)]
   use tokio::net::UnixStream as IpcStream;
   #[cfg(windows)]
   use tokio::net::windows::named_pipe::NamedPipeClient as IpcStream;
   ```

   Other platforms are not targets, so there is no fallback `cfg`.

2. Add a private `open_ipc`, and call it from `connect`, which then
   returns `Result<IpcStream, StartError>`. The rest of the loop stays the
   same:

   ```rust
   #[cfg(unix)]
   async fn open_ipc(path: &Path) -> std::io::Result<IpcStream> {
       IpcStream::connect(path).await
   }

   /// mpv creates the pipe some time after starting; until then this fails
   /// (`NotFound`, or `ERROR_PIPE_BUSY`), and `connect` polls again.
   #[cfg(windows)]
   #[expect(clippy::unused_async, reason = "same signature as the Unix version")]
   async fn open_ipc(path: &Path) -> std::io::Result<IpcStream> {
       tokio::net::windows::named_pipe::ClientOptions::new().open(path)
   }
   ```

   In `connect`: `if let Ok(stream) = open_ipc(socket_path).await { return Ok(stream); }`.
   If clippy on the Windows target does not report `unused_async`
   (`unused_async` is a pedantic lint, so it should), the `#[expect]`
   itself fails as `unfulfilled_lint_expectations`. In that case remove the
   attribute. Do not change it to `#[allow]`.

3. Split `default_socket_path` by platform. Both versions keep the same
   `cowatcher-mpv-{pid}-{n}` naming and the `NEXT` counter. Move `NEXT` to
   a module-level `static` so both versions share it:

   ```rust
   static NEXT_IPC: AtomicU64 = AtomicU64::new(0);

   #[cfg(unix)]
   fn default_socket_path() -> PathBuf {
       std::env::temp_dir().join(format!("cowatcher-mpv-{}-{}.sock", std::process::id(), NEXT_IPC.fetch_add(1, Ordering::Relaxed)))
   }

   /// A pipe name, not a file: `\\.\pipe\` is the pipe namespace.
   #[cfg(windows)]
   fn default_socket_path() -> PathBuf {
       PathBuf::from(format!(r"\\.\pipe\cowatcher-mpv-{}-{}", std::process::id(), NEXT_IPC.fetch_add(1, Ordering::Relaxed)))
   }
   ```

4. Add one crate-visible helper, and use it everywhere `remove_file` is
   called on the socket. That is two places in `start`'s error arms and
   one in `connection::run`:

   ```rust
   /// mpv leaves its Unix socket file behind; a Windows pipe goes away with mpv.
   pub(crate) async fn remove_ipc_file(path: &Path) {
       if cfg!(unix) {
           let _ = tokio::fs::remove_file(path).await;
       }
   }
   ```

   Use `cfg!` and not `#[cfg]`. That way `path` counts as used on both
   platforms, and no `let _ = path` or `#[expect]` is needed.

5. Update the docs to cover both platforms:
   - The crate doc's first line becomes "...over mpv's JSON IPC (a Unix
     socket on Linux, a named pipe on Windows)."
   - `MpvConfig::socket_path` becomes "The IPC socket path (Unix) or pipe
     name (Windows, `\\.\pipe\...`); `None` picks a fresh one."
   - `MpvConfig::program` becomes "(default `mpv`, looked up on `PATH`; the
     client binary passes a bundled one when present)."

   Keep the field name `socket_path`. Renaming it would affect the tests
   for no gain.

### 2. `adapter-player-mpv` (client): `connection.rs`

Replace `let _ = tokio::fs::remove_file(&socket_path).await;` with
`crate::remove_ipc_file(&socket_path).await;`. Keep the comment above it
("mpv leaves the socket file behind.") and the order of the calls exactly
as they are. The events sender must still be dropped last.

### 3. `bin-client` (client): `main.rs`

Add this function and use it in `main` when building `MpvConfig`:

```rust
/// The mpv to start: `mpv` (`mpv.exe` on Windows) in `exe_dir`, the client's
/// own folder, where the Windows zip ships it; otherwise `mpv` on `PATH`.
fn mpv_program(exe_dir: Option<&Path>) -> PathBuf {
    let bundled = format!("mpv{}", std::env::consts::EXE_SUFFIX);
    exe_dir
        .map(|dir| dir.join(bundled))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("mpv"))
}
```

In `main`:

```rust
let exe = std::env::current_exe().ok();
let config = MpvConfig {
    program: mpv_program(exe.as_deref().and_then(Path::parent)),
    extra_args: args.mpv_options,
    ..MpvConfig::default()
};
tracing::debug!(program = %config.program.display(), "starting mpv");
```

The lookup runs on Linux too, where it normally falls back to `PATH`.
`current_exe` failing is not an error; it falls back to `PATH` as well.
Do not add a `--mpv` flag (see Out of scope).

Add the tests to the existing `#[cfg(test)] mod tests`. The function is
private in a binary crate, so doctests can't reach it (see the
testing-patterns skill). Each test gets its own directory under
`std::env::temp_dir()`, named with the process id and the test name, and
removes it at the end:

- `mpv_next_to_the_client_is_preferred`: create the directory and an
  empty file `mpv{EXE_SUFFIX}` in it. `mpv_program(Some(&dir))` returns
  `dir.join(...)` for that file.
- `mpv_falls_back_to_path_when_not_bundled`: an empty existing directory
  gives `PathBuf::from("mpv")`.
- `mpv_falls_back_to_path_without_an_exe_dir`: `mpv_program(None)` gives
  `PathBuf::from("mpv")`.
- `a_directory_named_mpv_is_not_a_program`: create a **directory** named
  `mpv{EXE_SUFFIX}` in the test directory. The result is
  `PathBuf::from("mpv")`. This is why the code checks `is_file` and not
  `exists`.

### 4. `rust-toolchain.toml`

Add `targets = ["x86_64-pc-windows-gnu"]` under `[toolchain]`, so rustup
installs the Windows standard library along with the pinned toolchain.

### 5. `scripts/check-windows.sh` (new, executable)

Follow `check.sh`'s style: `set -uo pipefail`, `cd` to the repo root, one
`pass  <step>` or `FAIL  <step>` line per step, the full output only for a
failed step, every step run even after a failure, and a non-zero exit on
any failure. Reuse the same `step` function body (copy it; do not source
`check.sh`, which runs its steps when sourced). Use
`target=x86_64-pc-windows-gnu`. The steps:

1. `clippy`: `cargo clippy -p adapter-player-mpv -p bin-client --target
   "$target" --all-targets --quiet --message-format short -- -D warnings`
2. `build`: `cargo build -p bin-client --target "$target" --release --quiet`
3. `dlls`: run `x86_64-w64-mingw32-objdump -p
   target/$target/release/cowatcher-client.exe` and fail if any
   `DLL Name:` line matches (case-insensitive)
   `libgcc|libwinpthread|libstdc\+\+`. Print the offending names. MinGW
   runtime DLLs would have to ship in the zip.

Before the steps, if `x86_64-w64-mingw32-gcc` is not on `PATH`, print
`missing x86_64-w64-mingw32-gcc: sudo apt install mingw-w64` and exit 2.
The header comment says what the script checks and that it needs
`mingw-w64` (no nasm or cmake). Do not add it to `check.sh`: not every
machine has mingw.

### 6. `CLAUDE.md`

- **Setup:** add one sentence: "Cross-compiling the Windows client needs
  `mingw-w64` (`sudo apt install mingw-w64`); rustup installs the target
  from `rust-toolchain.toml`."
- **Commands:** add `scripts/check-windows.sh   # Windows client: clippy, release build, no MinGW DLLs`
  to the code block.

Change nothing else in the file. Project status does not go in CLAUDE.md.

### 7. `docs/architecture.md`

- The status paragraph at the top: the mpv adapter is now "on Linux and
  Windows (plan 013)".
- Roadmap item 3: change `[done on Linux]` to `[done]`. Replace the
  follow-up sentence with: "The Windows named pipe and the bundled
  `mpv.exe` lookup came in plan 013 (compile-checked; first run on Windows
  at packaging)."
- Roadmap item 6: add after it: "The Windows build itself is done (plan
  013): `scripts/check-windows.sh` cross-compiles the client; the zip is
  still to do."
- Crate layout: the `adapter-player-mpv` status becomes `[done]` (Unix
  socket; Windows named pipe, compile-checked). In the `bin-client` row,
  "on Linux" becomes "(command line; Linux, and Windows by cross-compile)",
  and add "mpv: the one next to the executable if present, else `PATH`".
- The plan 007 "Client TLS" decision: replace "The `aws-lc-sys`
  cross-compile ... native-tls as a Windows-only fallback." with "The
  cross-compile to `x86_64-pc-windows-gnu` works (plan 013), so native-tls
  is not needed."
- New decisions, after the plan 012 bullets:
  - **The Windows client is cross-compiled with MinGW, and aws-lc-rs
    stays** (plan 013). aws-lc-sys builds with `x86_64-w64-mingw32-gcc`
    alone. rustls's default features turn on its `prebuilt-nasm`, so it
    needs no nasm or cmake. The `.exe` imports only Windows system DLLs,
    so the zip holds just the client and `mpv.exe`.
    `scripts/check-windows.sh` checks clippy, the release build, and the
    DLL imports. It is kept out of `check.sh` because not every machine
    has MinGW.
  - **On Windows the mpv adapter uses a named pipe** (plan 013),
    `\\.\pipe\cowatcher-mpv-<pid>-<n>`. The only platform code is the
    stream type, its open call, the default name, and skipping the
    socket-file removal. tokio's pipe `open` is synchronous and fails
    until mpv creates the pipe, so the existing connect poll covers it.
  - **`bin-client` prefers the mpv next to its own executable** (plan
    013): `mpv` plus the platform's exe suffix in `current_exe()`'s folder,
    else `mpv` on `PATH`. Where the zip puts mpv is a packaging decision,
    so the lookup lives in the composition root, not the adapter.

## Acceptance checks

Beyond `scripts/check.sh` (all four steps pass; the test count grows by 4):

- `scripts/check-windows.sh` prints `pass  clippy`, `pass  build`, and
  `pass  dlls`, and exits 0.
- `x86_64-w64-mingw32-objdump -p target/x86_64-pc-windows-gnu/release/cowatcher-client.exe | grep 'DLL Name'`
  lists only system DLLs (the set in Context).
- `cargo test -p adapter-player-mpv` still passes against the live Linux
  mpv (v0.41 is installed). The socket-removal assertions in
  `tests/player.rs` check that `remove_ipc_file` still removes the file on
  Unix.
- `cargo test -p bin-client` runs the four new `mpv_*` /
  `a_directory_named_mpv_*` tests.
- `git diff --stat` touches only the files listed above, plus the new
  script and plan.

### Host note: first run on a native Windows machine (MSVC)

This run happens on Windows 11 with the `x86_64-pc-windows-msvc` host
toolchain, Git Bash, no MinGW, and no mpv. The code and every file in
"Files to touch" are implemented in full, exactly as specified. Only the
checks change:

- Run `scripts/check.sh` from Git Bash (`bash scripts/check.sh`). On main it
  fails only with the `UnixStream` import error that step 1 fixes, so after
  this plan all four steps must pass. Here, `check.sh` compiles the
  `#[cfg(windows)]` code natively (including the `unused_async` `#[expect]`
  in step 1.2) and runs the four new `bin-client` tests with
  `EXE_SUFFIX = ".exe"`. The live mpv tests in `tests/player.rs` skip
  (no mpv); that is expected.
- Check the `#[cfg(unix)]` side by cross-checking:
  `cargo clippy -p adapter-player-mpv --target x86_64-unknown-linux-gnu --all-targets -- -D warnings`
  (if the target's std is missing, `rustup target add x86_64-unknown-linux-gnu`).
  Only `adapter-player-mpv`: `bin-client` pulls in aws-lc-sys, which would
  need a Linux C cross-compiler.
- `scripts/check-windows.sh` is written in full, but here it must stop at its
  guard: it prints `missing x86_64-w64-mingw32-gcc: ...` and exits 2. Check
  that, and nothing more. The `pass  clippy/build/dlls` checks, the `objdump`
  check, and the live-mpv socket-removal check are **deferred to the Linux
  machine**. Do not install MinGW or mpv, and do not try to emulate the
  checks.
- Do not change `check-windows.sh` to support an MSVC host. Its target stays
  `x86_64-pc-windows-gnu`.

## Out of scope

- The zip packaging (a script, or fetching `mpv.exe`), release
  automation, and CI.
- `adapter-ui-egui`, Windows console handling (`windows_subsystem`), and a
  double-click launch flow. The command-line client is run from a terminal
  for now.
- A `--mpv PATH` flag or a `COWATCHER_MPV` variable.
- Running anything under Wine or on Windows, and making
  `tests/player.rs` work on Windows.
- mpv `show-text` chat, reconnecting, and deployment.
- Renaming `MpvConfig::socket_path`.

## Risks / notes for the implementer

- **The Windows code can only be checked by compiling.** Run
  `scripts/check-windows.sh` (or at least its clippy line) after step 1,
  not only at the end: plain `check.sh` never compiles the `#[cfg(windows)]`
  code.
- **`unused_async` on the Windows `open_ipc`:** see step 1.2. If the
  `#[expect]` is unfulfilled, remove it. Do not make the function sync,
  because `connect` calls both versions the same way.
- **No unused-import warnings on either platform:** `Path` is still used
  on Windows (`open_ipc`, `remove_ipc_file`). If clippy on one target
  reports an unused import, move that import under the matching `#[cfg]`.
  Do not use `#[allow]`.
- **aws-lc-sys build-script warnings** ("Compiler family detection
  failed", "NASM command not found") appear only when a build fails. If
  `build` fails with `ToolNotFound: x86_64-w64-mingw32-gcc`, mingw is
  missing on that machine; the approach is not broken. If an `objdump`
  check ever shows `libwinpthread-1.dll`, the
  `x86_64-w64-mingw32-gcc` alternative has been switched to the `-posix`
  variant (`update-alternatives --display x86_64-w64-mingw32-gcc`). That is
  a machine setup problem, not a reason to switch to native-tls.
- **The first Windows release build takes about 30 s** (aws-lc). Give it
  a long timeout.
- **Do not touch the drop order in `connection::run`** (plan 008
  decision): the events sender is dropped last, after the reap and the
  IPC file removal.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 79k
  tokens, 15 tool uses, about 8 minutes.
- **Host change before dispatch:** the plan was written on Linux, but this
  run was on Windows 11 (MSVC host, no MinGW, no mpv). The verifier added
  the "Host note" section to Acceptance checks. The code scope did not
  change. On main, `check.sh` failed on this host with exactly the
  `UnixStream` error that step 1 fixes.
- **Verification (Opus):** the diff matches the plan hunk for hunk. The
  `connection::run` drop order is unchanged. There is no new `#[allow]`; the
  one `#[expect(clippy::unused_async)]` is the plan's own, and the MSVC
  clippy run fulfilled it. Nothing outside "Files to touch" changed. Small
  deviations, accepted: two test helpers (`temp_dir`, `mpv_name`). The
  verifier fixed by hand two awkward line wraps (the lib.rs crate doc and
  CLAUDE.md Setup).
- **Checks passed here:**
  - `scripts/check.sh`: all four steps, 323 tests. This includes native
    Windows compilation of the `#[cfg(windows)]` code.
  - `cargo clippy -p adapter-player-mpv --target x86_64-unknown-linux-gnu --all-targets -- -D warnings`:
    clean, which covers the `#[cfg(unix)]` side.
  - The four new `bin-client` tests pass with `EXE_SUFFIX = ".exe"`.
  - `check-windows.sh` stops at its MinGW guard with exit 2, as expected.
- **Deferred to the Linux machine:** `check-windows.sh`'s
  `clippy`/`build`/`dlls` steps, the `objdump` DLL list, and
  `cargo test -p adapter-player-mpv` against the live mpv (the
  socket-removal assertions).
- **Found in verification, not fixed (out of scope):** with mpv installed
  on Windows, `tests/player.rs` would fail rather than skip, because it
  uses a file path for the IPC. This is recorded as Open question 10 in
  architecture.md.
- **Commit note:** `scripts/check-windows.sh` was created on Windows. Stage
  it with `git add --chmod=+x` so it is executable on Linux.
