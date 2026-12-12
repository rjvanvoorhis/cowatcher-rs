#!/usr/bin/env bash
# The full project check: format, lint, test, dependency direction.
#
# Output is kept short on purpose (it usually lands in an LLM's context):
# one line per passing step, and the full output only for a step that fails.
# Every step runs even after a failure, so one run reports everything.
#
#   scripts/check.sh            # all steps
#   scripts/check.sh -v         # also print output of passing steps
set -uo pipefail

cd "$(dirname "$0")/.." || exit 2

verbose=0
[[ "${1:-}" == "-v" ]] && verbose=1

failed=0
log=$(mktemp)
trap 'rm -f "$log"' EXIT

step() {
    local name=$1
    shift
    if "$@" >"$log" 2>&1; then
        printf 'pass  %s%s\n' "$name" "$(summary "$name")"
        ((verbose)) && cat "$log"
    else
        printf 'FAIL  %s\n' "$name"
        # Drop what carries no information once a step has failed: cargo's
        # progress lines and the output of test binaries that passed.
        grep -vE '^\s*(Compiling|Checking|Finished|Running|Doc-tests|Blocking) |^running [0-9]+ tests?$|^\.+( [0-9]+/[0-9]+)?$|^test result: ok\.' "$log" | cat -s
        failed=1
    fi
}

# A one-line result for steps that have something worth counting.
summary() {
    case $1 in
        test)
            awk '/^test result:/ { p += $4; f += $6; i += $8 }
                 END { printf " (%d passed, %d failed, %d ignored)", p, f, i }' "$log"
            ;;
    esac
}

step fmt cargo fmt --all
step clippy cargo clippy --workspace --all-targets --quiet --message-format short -- -D warnings
step test cargo test --workspace --quiet
step deps python3 -I scripts/check-deps.py

exit $failed
