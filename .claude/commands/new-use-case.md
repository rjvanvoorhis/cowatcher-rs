---
description: Add a server or client use case to `app` test-first, with any new ports and in-memory fakes
argument-hint: <server|client> <UseCaseName> [short description of the behavior]
---

Add the use case described by: $ARGUMENTS

Follow the `ports-and-adapters` and `testing-patterns` skills. Steps:

1. Read `docs/architecture.md` to see whether this use case already has a place
   in the model (which side? which ports? which sync rule?). If the side isn't
   given and isn't obvious, or its behavior would change a crate boundary, a
   domain invariant, or the wire protocol, ask before building.
2. List the domain rules involved. Any decision logic (ordering, echo
   detection, drift correction, membership checks) goes into a **pure function
   in `domain`** first (test-first, per `domain-modeling`).
3. Identify the ports it needs, from that side's module (`app::server` or
   `app::client`) or the shared root. Reuse existing ones; add a new port only
   for something that varies or must be faked.
4. Write the failing tests first against in-memory fakes in `app::testing`
   (`ManualClock`, `FakePlayer`, ...): a doctest on the use case for the happy
   path, and `#[cfg(test)]` cases for each port-error path.
5. Implement the use case as a struct holding its ports (generics by default),
   in the right side's module.
6. Run `/check`. Update `docs/architecture.md` (Behaviors table, Ports).
7. Summarize: files touched per layer, any new port, dependency edge, or
   protocol message implied, and any open questions you hit.

Do not add an adapter or a protocol message in this command; list which adapter
and protocol work remains.
