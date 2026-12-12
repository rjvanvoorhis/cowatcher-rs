#!/usr/bin/env python3
"""Enforces the crate dependency-direction rules from CLAUDE.md:

    bin-* -> adapter-* -> app -> domain
                  \\-> protocol

- every crate is named `domain`, `app`, `protocol`, `bin-<name>`, or
  `adapter-<name>`
- `domain` has no workspace dependencies, and only `thiserror` externally
- `protocol` has no workspace dependencies, and only `serde`/`serde_json`/
  `thiserror` externally
- `app` may only depend on `domain` within the workspace
- `adapter-*` crates may only depend on `app`/`domain`/`protocol`, never each
  other or a `bin-*`
- `bin-*` may depend on anything except another `bin-*`

Pure stdlib (`tomllib`, Python 3.11+) so it runs standalone via `python3 -I`.
"""

from __future__ import annotations

import sys
import tomllib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DOMAIN_ALLOWED_EXTERNAL = {"thiserror"}
PROTOCOL_ALLOWED_EXTERNAL = {"serde", "serde_json", "thiserror"}


class Crate:
    def __init__(self, name: str, manifest_path: Path, members: set[str], external: set[str]):
        self.name = name
        self.manifest_path = manifest_path
        self.members = members  # workspace-member crates this crate depends on
        self.external = external  # non-workspace (crates.io) dependencies

    def kind(self) -> str:
        if self.name in ("domain", "app", "protocol"):
            return self.name
        if self.name.startswith("adapter-") and len(self.name) > len("adapter-"):
            return "adapter"
        if self.name.startswith("bin-") and len(self.name) > len("bin-"):
            return "bin"
        return "invalid"

    def label(self) -> str:
        return f"{self.name} ({self.manifest_path.relative_to(REPO_ROOT)})"


def load_toml(path: Path) -> dict:
    with path.open("rb") as f:
        return tomllib.load(f)


def resolve_workspace_paths(root_manifest: dict) -> dict[str, Path]:
    """Maps each `[workspace.dependencies]` key that is a path dependency
    (e.g. `domain = { path = "crates/domain" }`) to the directory it points
    at, so per-crate `foo.workspace = true` deps can be resolved too."""
    paths = {}
    for name, spec in root_manifest.get("workspace", {}).get("dependencies", {}).items():
        if isinstance(spec, dict) and "path" in spec:
            paths[name] = (REPO_ROOT / spec["path"]).resolve()
    return paths


def crate_deps(
    manifest: dict,
    manifest_dir: Path,
    workspace_paths: dict[str, Path],
    path_to_name: dict[Path, str],
) -> tuple[set[str], set[str]]:
    """Splits a crate's dependency tables into (workspace-member crate
    names, external crate names). Covers `dependencies`, `dev-dependencies`,
    and `build-dependencies` -- a forbidden edge shouldn't get a pass just
    because it's test-only. Target-specific tables
    (`[target.'cfg(..)'.dependencies]`) are covered too."""
    members: set[str] = set()
    external: set[str] = set()

    tables = [manifest]
    tables.extend(t for t in manifest.get("target", {}).values() if isinstance(t, dict))

    for table in tables:
        for table_name in ("dependencies", "dev-dependencies", "build-dependencies"):
            for dep_name, spec in table.get(table_name, {}).items():
                # `package = "..."` renames: check the real crate name.
                real_name = spec.get("package", dep_name) if isinstance(spec, dict) else dep_name
                resolved_path: Path | None = None
                if isinstance(spec, dict) and spec.get("path"):
                    resolved_path = (manifest_dir / spec["path"]).resolve()
                elif isinstance(spec, dict) and spec.get("workspace") and dep_name in workspace_paths:
                    resolved_path = workspace_paths[dep_name]

                if resolved_path is not None and resolved_path in path_to_name:
                    members.add(path_to_name[resolved_path])
                else:
                    external.add(real_name)

    return members, external


def check_leaf(crate: Crate, kind: str, allowed_external: set[str]) -> list[str]:
    label = crate.label()
    violations = []
    if crate.members:
        violations.append(
            f"{label}: {kind} must have no workspace dependencies, "
            f"found: {', '.join(sorted(crate.members))}"
        )
    extra = crate.external - allowed_external
    if extra:
        violations.append(
            f"{label}: {kind} may only depend on "
            f"{'/'.join(sorted(allowed_external))} externally "
            f"(adding more needs an explicit discussion first); "
            f"found: {', '.join(sorted(extra))}"
        )
    return violations


def check(crate: Crate) -> list[str]:
    kind = crate.kind()
    label = crate.label()

    if kind == "invalid":
        return [
            f"{label}: crate name must be `domain`, `app`, `protocol`, "
            "`bin-<name>`, or `adapter-<name>`"
        ]

    if kind == "domain":
        return check_leaf(crate, "domain", DOMAIN_ALLOWED_EXTERNAL)

    if kind == "protocol":
        return check_leaf(crate, "protocol", PROTOCOL_ALLOWED_EXTERNAL)

    if kind == "app":
        illegal = crate.members - {"domain"}
        if illegal:
            return [
                f"{label}: app may only depend on domain within the workspace; "
                f"found: {', '.join(sorted(illegal))}"
            ]
        return []

    if kind == "adapter":
        illegal = crate.members - {"app", "domain", "protocol"}
        if not illegal:
            return []
        other_adapters = {d for d in illegal if d.startswith("adapter-")}
        violations = []
        if other_adapters:
            violations.append(
                f"{label}: adapters never depend on each other "
                f"(found: {', '.join(sorted(other_adapters))}) -- "
                "add or reuse a port in `app` (or a wire type in `protocol`) instead"
            )
        rest = illegal - other_adapters
        if rest:
            violations.append(
                f"{label}: adapters may only depend on app/domain/protocol within "
                f"the workspace; found: {', '.join(sorted(rest))}"
            )
        return violations

    # kind == "bin": a composition root may depend on anything but another root.
    other_bins = {d for d in crate.members if d.startswith("bin-")}
    if other_bins:
        return [
            f"{label}: composition roots never depend on each other "
            f"(found: {', '.join(sorted(other_bins))})"
        ]
    return []


def main() -> int:
    root_path = REPO_ROOT / "Cargo.toml"
    if not root_path.exists():
        print("no root Cargo.toml yet; nothing to check")
        return 0
    root_manifest = load_toml(root_path)
    workspace_paths = resolve_workspace_paths(root_manifest)

    manifest_paths = sorted(REPO_ROOT.glob("crates/*/Cargo.toml"))
    if not manifest_paths:
        print("no crates under crates/*/Cargo.toml yet; nothing to check")
        return 0

    manifests = {p: load_toml(p) for p in manifest_paths}
    path_to_name = {p.parent.resolve(): m["package"]["name"] for p, m in manifests.items()}

    crates = []
    for manifest_path, manifest in manifests.items():
        name = manifest["package"]["name"]
        members, external = crate_deps(
            manifest, manifest_path.parent, workspace_paths, path_to_name
        )
        crates.append(Crate(name, manifest_path, members, external))

    violations = [v for crate in crates for v in check(crate)]

    names = ", ".join(sorted(c.name for c in crates))
    print(f"checked {len(crates)} crate(s): {names}")

    if violations:
        print(f"\n{len(violations)} dependency-direction violation(s):")
        for v in violations:
            print(f"  - {v}")
        return 1

    print("dependency direction OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
