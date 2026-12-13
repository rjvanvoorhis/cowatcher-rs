# Plan 014: Per-host Windows build (MinGW on Linux, static-CRT MSVC on Windows)

## Context / why

Plan 013 made the client build for Windows, but only by cross-compiling
from Linux with MinGW (`scripts/check-windows.sh`, and see the plan 013
decision "The Windows client is cross-compiled with MinGW" in
architecture.md). The client targets Linux and Windows, and development
also happens on a Windows machine. Here `check-windows.sh` stops at its
MinGW guard. **The user chose per-host builds**, over always shipping the
MSVC build or always shipping the MinGW build:

- **On a Linux host:** cross-compile `x86_64-pc-windows-gnu` with MinGW
  (unchanged).
- **On a Windows (MSVC) host:** build `x86_64-pc-windows-msvc` natively,
  with the C runtime linked statically.
- **On both:** run the same DLL-import check, using `llvm-objdump` from
  rustup's `llvm-tools` component.

The two hosts produce different `.exe` files. Either one may go in the zip.

This plan adds no Rust code changes, no dependencies, no ports, and no
protocol changes.

**Verified on the Windows host while planning (do not re-investigate):**
- The host is rustc 1.100.1 for `x86_64-pc-windows-msvc`, with Visual
  Studio 18 Build Tools (MSVC 14.44) and Git Bash. `rustc -vV` prints
  `host: x86_64-pc-windows-msvc`.
- **Without `+crt-static`,** the MSVC release `.exe` imports
  `VCRUNTIME140.dll` and nine `api-ms-win-crt-*-l1-1-0.dll`. It won't start
  on a machine without the Visual C++ runtime.
- **With the config in step 1,** the `.exe` (6.3 MB) imports only
  `bcryptprimitives.dll`, `kernel32.dll`, `ws2_32.dll`,
  `api-ms-win-core-synch-l1-2-0.dll`, `ntdll.dll`, `KERNEL32.dll` and
  `WS2_32.dll`. That is the same set as the MinGW build, apart from
  `msvcrt`/`userenv`.
  - aws-lc-sys picks up `crt-static` by itself (the `cc` crate uses `/MT`).
- **`bash scripts/check.sh` still passes with the step 1 config in place**
  (323 tests). Without `--target`, `target.<triple>.rustflags` applies to
  native dev builds too. That is intended and works.
- **The `llvm-tools` component** installs `llvm-objdump` (LLVM 23.1.5) at
  `$(rustc --print sysroot)/lib/rustlib/<host>/bin/llvm-objdump`, with
  `.exe` on Windows. Git Bash runs it by that path without the `.exe`.
  rustup installs the component automatically the first time a
  `cargo`/`rustc` runs in the repo after `rust-toolchain.toml` lists it.
- **`llvm-objdump -p <exe>`** prints imports as `    DLL Name: X.dll`, the
  same format as MinGW's objdump. It also prints one ` DLL name:
  cowatcher_client.exe` line, with a lowercase `name`. That line is the
  export-table name, not an import, and the case-sensitive `DLL Name:` grep
  skips it.
- **The failure case:** `RUSTFLAGS="-C target-feature=-crt-static"` replaces
  the config's rustflags. `RUSTFLAGS` has higher precedence; an *empty*
  `RUSTFLAGS` or `CARGO_TARGET_..._RUSTFLAGS` does **not** turn it off. It
  brings back the `VCRUNTIME140`/`api-ms-win-crt-*` imports, and the step 3
  pattern catches them.

## Skills to load

None. No Rust code changes. This plan touches only build configuration, a
shell script, and docs.

## Files to touch (and nothing else)

- `.cargo/config.toml`: **new**, workspace build config (shared).
- `rust-toolchain.toml`: add the `llvm-tools` component.
- `scripts/check-windows.sh`: choose the target by host, and run the DLL
  check with `llvm-objdump`.
- `CLAUDE.md`: the Setup and Commands sections only.
- `docs/architecture.md`: the specific passages listed in step 5.

**Must NOT be modified:** any file under `crates/`, every `Cargo.toml`,
`Cargo.lock`, `scripts/check.sh`, `scripts/check-deps.py`, and earlier
plans. Do not add a `.gitattributes`.

## Steps

### 1. `.cargo/config.toml` (new)

```toml
# The Windows client links the C runtime statically, so the .exe needs no
# Visual C++ runtime installed (plan 014). MinGW builds don't need this.
[target.x86_64-pc-windows-msvc]
rustflags = ["-C", "target-feature=+crt-static"]
```

Nothing else goes in it. Do not put this in `RUSTFLAGS` or in the script:
it has to apply to every MSVC build, including a plain `cargo build
--release` on Windows.

### 2. `rust-toolchain.toml`

`components = ["rustfmt", "clippy", "llvm-tools"]`. Keep
`targets = ["x86_64-pc-windows-gnu"]` as it is. Linux needs it, and on a
Windows host it is harmless.

### 3. `scripts/check-windows.sh`

Keep the header style, `set -uo pipefail`, the `cd`, `-v`, `step`
function, and the `clippy`/`build`/`dlls` steps. They stay the same except
that `$target` now depends on the host. Change the following:

1. **Header comment:** this script checks the Windows client's clippy, its
   release build, and its runtime DLL imports, building for the host it
   runs on.
   - On Linux, it cross-compiles `x86_64-pc-windows-gnu` and needs
     `mingw-w64`.
   - On Windows, it builds `x86_64-pc-windows-msvc` natively with a static
     C runtime (`.cargo/config.toml`) and needs the Visual Studio Build
     Tools.
   - The two hosts make different `.exe`s; either one can ship.
   - It is kept out of `check.sh` because the release build is slow and
     needs per-host tooling.
2. **Choose the target by host** (replacing the plain `target=` line and
   the unconditional MinGW guard). Put this after the `cd` and before
   `verbose`:

   ```bash
   host=$(rustc -vV | sed -n 's/^host: //p')
   case $host in
       *-linux-*)
           target=x86_64-pc-windows-gnu
           if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
               echo 'missing x86_64-w64-mingw32-gcc: sudo apt install mingw-w64'
               exit 2
           fi
           ;;
       *-windows-msvc)
           target=x86_64-pc-windows-msvc
           ;;
       *)
           echo "unsupported host $host: build the Windows client on Linux (MinGW) or Windows (MSVC)"
           exit 2
           ;;
   esac

   objdump="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-objdump"
   if [[ ! -x $objdump && ! -x $objdump.exe ]]; then
       echo 'missing llvm-objdump: rustup component add llvm-tools'
       exit 2
   fi
   ```

   Use `rustc -vV`, not `uname`. The toolchain's host is what decides what
   it can build.
3. **Rename `no_mingw_dlls` to `no_runtime_dlls`.** It now uses `"$objdump"`
   instead of `x86_64-w64-mingw32-objdump`, with the same
   `target/$target/release/cowatcher-client.exe` path. Change its comment to
   "Fails, printing the names, if the .exe imports a C or C++ runtime DLL
   (MinGW's or MSVC's) that would have to ship in the zip." The pattern
   becomes:

   ```bash
   grep 'DLL Name:' <<<"$imports" | grep -iE 'libgcc|libwinpthread|libstdc\+\+|vcruntime|msvcp|ucrtbase|api-ms-win-crt-'
   ```

   Keep the first grep (`DLL Name:`) case-sensitive (see Context). Do not
   match `msvcrt`: the MinGW build imports the system `msvcrt.dll`, and
   that is fine.
4. Keep `step dlls no_runtime_dlls` as the step name `dlls`.

The script must keep LF line endings and stay executable (mode 100755 in
git).

### 4. `CLAUDE.md`

- **Setup:** replace the sentence "Cross-compiling the Windows client needs
  `mingw-w64` (...); rustup installs the target from
  `rust-toolchain.toml`." with:

  > Building the Windows client on Linux cross-compiles it and needs
  > `mingw-w64` (`sudo apt install mingw-w64`). On Windows, building needs
  > the Visual Studio Build Tools with the "Desktop development with C++"
  > workload (the MSVC linker and Windows SDK), and the scripts run in Git
  > Bash with Python 3 on `PATH`. rustup installs the targets and
  > `llvm-tools` from `rust-toolchain.toml`.

  Rewrap it to the file's width.
- **Commands:** change the `check-windows.sh` line to
  `scripts/check-windows.sh   # Windows client for this host (MinGW on Linux, MSVC on Windows): clippy, release build, runtime DLLs`.

Change nothing else in the file.

### 5. `docs/architecture.md`

Make these exact edits. Keep the surrounding text and wrapping style.

- **Roadmap item 6:** "The Windows build itself is done (plan 013):
  `scripts/check-windows.sh` cross-compiles the client; the zip is still to
  do." becomes "The Windows build itself is done (plans 013, 014):
  `scripts/check-windows.sh` builds the client on Linux or Windows; the zip
  is still to do."
- **Crate layout, `bin-client` row:** "(command line; Linux, and Windows by
  cross-compile)" becomes "(command line; Linux and Windows)".
- **Decision "Client targets: Linux and Windows":** "Windows builds are
  cross-compiled (`x86_64-pc-windows-gnu`) or built in CI, and packaged as
  a zip with `mpv.exe`." becomes "Windows builds come from either host
  (plan 014): cross-compiled with MinGW on Linux or built natively with
  MSVC on Windows, and packaged as a zip with `mpv.exe`."
- **Decision "Client TLS" (plan 007):** "The cross-compile to
  `x86_64-pc-windows-gnu` works (plan 013), so native-tls is not needed."
  becomes "aws-lc-rs builds for Windows both by the MinGW cross-compile
  (plan 013) and natively with MSVC (plan 014), so native-tls is not
  needed."
- **Plan 013 decision "The Windows client is cross-compiled with MinGW":**
  replace its last two sentences ("`scripts/check-windows.sh` checks
  clippy, ... has MinGW.") with "Plan 014 added the native MSVC build (next
  decision)."
- **New decision, right after the three plan 013 bullets:**
  - **The Windows `.exe` is built per host, with a static C runtime on
    MSVC** (plan 014, user decision over always-MSVC or always-MinGW).
    - On Linux, `scripts/check-windows.sh` cross-compiles
      `x86_64-pc-windows-gnu` with MinGW. On Windows, it builds
      `x86_64-pc-windows-msvc` natively.
    - `.cargo/config.toml` sets `+crt-static` for the MSVC target. Without
      it, the `.exe` imports `VCRUNTIME140.dll` and the `api-ms-win-crt-*`
      DLLs and won't start without the Visual C++ runtime. The setting
      applies to native dev builds on Windows too, which pass unchanged.
    - Both builds import only Windows system DLLs, so either can go in the
      zip. The two `.exe`s differ, so the zip depends on which host built
      it.
    - The DLL check uses `llvm-objdump` from rustup's `llvm-tools` on both
      hosts. It fails on MinGW runtime DLLs (`libgcc`, `libwinpthread`,
      `libstdc++`) and MSVC runtime DLLs (`vcruntime`, `msvcp`,
      `ucrtbase`, `api-ms-win-crt-*`).
    - The script stays out of `check.sh`: the release build is slow and
      needs per-host tooling.

## Acceptance checks

Run these on this Windows host, from Git Bash, with a long timeout (each
release build takes about 1.5 minutes).

- `bash scripts/check.sh`: all four steps pass. The test count is
  unchanged at 323 passed and 1 ignored.
- `bash scripts/check-windows.sh` prints `pass  clippy`, `pass  build` and
  `pass  dlls`, and exits 0.
- `"$(rustc --print sysroot)/lib/rustlib/x86_64-pc-windows-msvc/bin/llvm-objdump" -p target/x86_64-pc-windows-msvc/release/cowatcher-client.exe | grep 'DLL Name:'`
  lists exactly the seven system DLLs given in Context.
- **Failure case:**
  `RUSTFLAGS="-C target-feature=-crt-static" bash scripts/check-windows.sh`
  prints `FAIL  dlls` followed by the `VCRUNTIME140.dll` and
  `api-ms-win-crt-*` lines, and exits 1. Then run
  `bash scripts/check-windows.sh` once more so the release build in
  `target/` is static again.
- `git ls-files -s scripts/check-windows.sh` still shows `100755`, and
  `file scripts/check-windows.sh` shows no CRLF.
- `git status --short` lists only the files in "Files to touch".
- **Deferred to the Linux machine:** `scripts/check-windows.sh` passes
  there too. That covers the MinGW path, and `llvm-objdump` reading a PE
  file on Linux.

## Out of scope

- Zip packaging, fetching `mpv.exe`, CI, and release automation.
- Cross-building MSVC from Linux (cargo-xwin and similar), or MinGW on
  Windows.
- Adding `check-windows.sh` to `check.sh`.
- `.gitattributes` and line-ending policy.
- Open question 10 (`tests/player.rs` on Windows with mpv installed).
- macOS, ARM, and 32-bit Windows.

## Risks / notes for the implementer

- **The failure case relies on `RUSTFLAGS` overriding the config's
  rustflags.** That is cargo's documented precedence, not a bug. Do not
  make the script reset or check `RUSTFLAGS`.
- **The first `cargo`/`rustc` run after step 2 prints `info: installing
  component 'llvm-tools'`.** That is expected.
- **If `build` fails with LNK errors about `/MT` vs `/MD` (`LNK2038`,
  `RuntimeLibrary` mismatch),** a C dependency ignored `crt-static`. In the
  verified tree it doesn't happen. Stop and report it rather than removing
  `crt-static`.
- **`clippy` in `check-windows.sh` uses `--target`,** so it builds into
  `target/x86_64-pc-windows-msvc/`, apart from `check.sh`'s builds. The
  first run is slow; that is expected.
- **Line endings:** this machine has `core.autocrlf=true`, and other files
  in the working tree are CRLF. Write the script with LF and keep it that
  way. Git Bash runs either.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 61k
  tokens, 12 tool uses, about 7 minutes. Deviations: none.
- **Planning (Opus):** every tool fact was checked live on the Windows host
  before writing the plan: the static vs dynamic CRT imports, `check.sh`
  passing with `crt-static`, the `llvm-tools` path and output format, and
  that `RUSTFLAGS` overrides the config (an empty override does not). That
  is why the implementer had nothing to re-derive.
- **Verification (Opus):** the diff matches the plan line for line, and
  nothing outside "Files to touch" changed. Re-run here:
  - `scripts/check.sh`: 4/4 pass (323 tests).
  - `scripts/check-windows.sh`: clippy, build and dlls all pass, exit 0.
  - With `RUSTFLAGS="-C target-feature=-crt-static"`: `FAIL  dlls`
    listing `VCRUNTIME140.dll` and the `api-ms-win-crt-*` DLLs, exit 1.
    After that, a plain run passes again.
  - The script is mode 100755 with LF endings.
- **Deferred to the Linux machine:** `scripts/check-windows.sh` there
  (the MinGW path, and `llvm-objdump` on Linux reading a PE file).
