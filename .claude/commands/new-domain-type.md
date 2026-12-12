---
description: Add a type to `domain` test-first with its invariants enforced
argument-hint: <TypeName> [what it represents and its rules]
---

Add the domain type described by: $ARGUMENTS

Follow the `domain-modeling` and `testing-patterns` skills. Steps:

1. State the type's invariants in a sentence each. If any are unclear, ask.
2. Pick the shape (newtype / struct with identity / enum with per-variant data /
   plain data) and say why in one line. If it involves time, say which clock
   (`ServerInstant`, `LocalInstant`) or that it's a media position (`Millis`).
3. Write the failing **doctests** first, on the constructor and each public
   method: valid construction, each invariant violation (assert the exact error
   variant, in the `# Errors` section), and for mutating methods "state
   unchanged on error". Add a `compile_fail` doctest where a private field,
   missing constructor, or clock mix-up is the invariant. Use `#[cfg(test)]`
   tables for threshold boundaries.
4. Implement: private fields, validating constructor (`new`/`parse`), narrow
   accessors, a `thiserror` error enum deriving `Debug, Clone, PartialEq, Eq`.
   No serde, no I/O, no async, no clock reads, no generated ids.
5. Register the module in `crates/domain/src/lib.rs`. If the `domain` crate
   doesn't exist yet, create it (`crates/domain/Cargo.toml` with workspace
   package fields and `[lints] workspace = true`). When the first error enum
   needs `thiserror`, add `thiserror = "2"` to the root `[workspace.dependencies]`
   and `thiserror.workspace = true` to `domain`.
6. Run `/check`. Add a line to `docs/architecture.md` (Domain model, and
   Decisions if non-obvious; mark it [done]).
7. Summarize: type, invariants, error variants, tests added.
