---
description: Format, lint, test, and verify crate dependency direction
allowed-tools: Bash(scripts/check.sh:*), Bash(cargo fmt:*), Bash(cargo clippy:*), Bash(cargo test:*), Bash(python3 -I scripts/check-deps.py)
---

Run `scripts/check.sh`. It runs `cargo fmt --all`, clippy (`-D warnings`;
pedantic is on), `cargo test --workspace`, and `scripts/check-deps.py`, and
prints one line per passing step and the full output only of a failing one.

If anything fails, fix the cause (don't silence lints without a one-line
`reason`, don't weaken the dependency rules or the `clippy.toml` bans) and
rerun; while iterating, rerun only the failing step scoped to one crate
(`cargo test -p <crate>`), then finish with one full `scripts/check.sh`.
Report its four lines as printed. If a dependency-direction violation or a
banned call reveals a design problem (an adapter needs another adapter, a
client adapter needs a server type, `domain` needs the time), say so and
propose a port in `app` or a wire type in `protocol` instead of editing the
rules.
