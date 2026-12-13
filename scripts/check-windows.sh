#!/usr/bin/env bash
# The Windows client check, building for the host it runs on: clippy and a
# release build of the client, then a check that the .exe imports no C or C++
# runtime DLLs (they would have to ship in the zip).
#   - On Linux it cross-compiles x86_64-pc-windows-gnu and needs `mingw-w64`
#     (`sudo apt install mingw-w64`).
#   - On Windows it builds x86_64-pc-windows-msvc natively with a static C
#     runtime (.cargo/config.toml) and needs the Visual Studio Build Tools.
# The two hosts make different .exes; either one can ship. Not part of
# check.sh, because the release build is slow and needs per-host tooling.
#
#   scripts/check-windows.sh            # all steps
#   scripts/check-windows.sh -v         # also print output of passing steps
set -uo pipefail

cd "$(dirname "$0")/.." || exit 2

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

verbose=0
[[ "${1:-}" == "-v" ]] && verbose=1

failed=0
log=$(mktemp)
trap 'rm -f "$log"' EXIT

step() {
    local name=$1
    shift
    if "$@" >"$log" 2>&1; then
        printf 'pass  %s\n' "$name"
        ((verbose)) && cat "$log"
    else
        printf 'FAIL  %s\n' "$name"
        grep -vE '^\s*(Compiling|Checking|Finished|Running|Doc-tests|Blocking) |^running [0-9]+ tests?$|^\.+( [0-9]+/[0-9]+)?$|^test result: ok\.' "$log" | cat -s
        failed=1
    fi
}

# Fails, printing the names, if either .exe imports a C or C++ runtime DLL
# (MinGW's or MSVC's) that would have to ship in the zip.
no_runtime_dlls() {
    local exe imports bad status=0
    for exe in cowatcher-client cowatcher; do
        imports=$("$objdump" -p "target/$target/release/$exe.exe") || return 1
        bad=$(grep 'DLL Name:' <<<"$imports" | grep -iE 'libgcc|libwinpthread|libstdc\+\+|vcruntime|msvcp|ucrtbase|api-ms-win-crt-')
        if [[ -n "$bad" ]]; then
            echo "$exe.exe:"
            echo "$bad"
            status=1
        fi
    done
    return $status
}

step clippy cargo clippy -p adapter-player-mpv -p bin-client --target "$target" --all-targets --quiet --message-format short -- -D warnings
step build cargo build -p bin-client --target "$target" --release --quiet
step dlls no_runtime_dlls

exit $failed
