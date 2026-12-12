---
description: Author a Sonnet-ready implementation plan in docs/plans/ (run from a strong-model session)
argument-hint: <short-name of the change>
---

You are the planning half of this repo's model-routing workflow: strong model
plans and verifies, a weaker model implements. Write a plan for: $ARGUMENTS

First investigate until nothing in the plan would require the implementer to
re-derive anything: read the actual code paths, `docs/architecture.md`
(sync semantics, decisions, open questions), and CLAUDE.md's crate table;
verify any claim about an external tool or library (mpv's IPC commands and
events, a WebSocket crate's API) against its documentation or a live instance
rather than assumption. If the change would add a dependency edge, a new port,
a protocol message, or an external crate in `domain`/`app`/`protocol`, settle
that here (with the user if it's genuinely their call), not in the
implementer's lap.

Then write `docs/plans/NNN-<short-name>.md` (next free number, starting at
001) with exactly these sections. This is the contract the `plan-implementer`
agent and `/implement-plan` rely on:

- **Context / why**: the problem, the facts motivating it, and any
  non-obvious findings the implementer must not rediscover (cite
  architecture.md or external sources).
- **Files to touch (and nothing else)**: exact paths with their crate/layer and
  side (server/client/shared), plus an explicit list of what must NOT be
  modified. Name any new port, protocol message, or dependency edge explicitly;
  absence means "none allowed".
- **Steps**: ordered and concrete, one layer at a time (domain -> app ->
  protocol -> adapters -> bin, per the working agreement); include code sketches
  where the behavior is load-bearing (especially time arithmetic and threshold
  values), and "already handled, do not fix" notes for anything an implementer
  might be tempted to improvise around.
- **Acceptance checks**: exact commands and expected results. The full
  `/check` suite is always implied; list what's specific beyond it (doctests
  to add, boundary rows in sync tables, a two-client scenario to run).
- **Out of scope**: the adjacent work the implementer must not start.
- **Risks / notes for the implementer**: likely failure modes and what to
  check before concluding the approach is broken.
- **Routing log**: empty section, filled in at verification time.

A good test: could a competent engineer with no context on this repo execute
the plan without asking you anything? If not, the plan is not done.
