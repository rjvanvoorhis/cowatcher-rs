#!/usr/bin/env bash
# The Windows client cross-check: clippy and a release build of the client for
# x86_64-pc-windows-gnu, then a check that the .exe imports no MinGW runtime
# DLLs (they would have to ship in the zip). Needs `mingw-w64`
# (`sudo apt install mingw-w64`); no nasm or cmake. Not part of check.sh,
# because not every machine has mingw.
#
#   scripts/check-windows.sh            # all steps
#   scripts/check-windows.sh -v         # also print output of passing steps
set -uo pipefail

cd "$(dirname "$0")/.." || exit 2

if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
    echo 'missing x86_64-w64-mingw32-gcc: sudo apt install mingw-w64'
    exit 2
fi

verbose=0
[[ "${1:-}" == "-v" ]] && verbose=1

target=x86_64-pc-windows-gnu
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

# Fails, printing the names, if the .exe imports a MinGW runtime DLL.
no_mingw_dlls() {
    local imports
    imports=$(x86_64-w64-mingw32-objdump -p "target/$target/release/cowatcher-client.exe") || return 1
    local bad
    bad=$(grep 'DLL Name:' <<<"$imports" | grep -iE 'libgcc|libwinpthread|libstdc\+\+')
    if [[ -n "$bad" ]]; then
        echo "$bad"
        return 1
    fi
}

step clippy cargo clippy -p adapter-player-mpv -p bin-client --target "$target" --all-targets --quiet --message-format short -- -D warnings
step build cargo build -p bin-client --target "$target" --release --quiet
step dlls no_mingw_dlls

exit $failed
