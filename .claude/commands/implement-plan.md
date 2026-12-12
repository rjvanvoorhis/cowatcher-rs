---
description: Route a docs/plans/ plan to the cheaper implementer model, then verify the result here
argument-hint: docs/plans/<plan-file>.md
---

You are the planning/verification model in this repo's routing workflow. The
plan at $ARGUMENTS gets implemented by the cheaper `plan-implementer` agent;
you verify its work. Do not implement the plan yourself.

0. **Gate the tree.** `git status --short` must be clean, so that afterwards
   `git diff` is exactly the implementer's work. If it isn't, ask the user
   whether to commit the pending changes first; don't dispatch onto a dirty
   tree.

1. **Gate the plan.** Read $ARGUMENTS. If any contract section (Context,
   Skills to load, Files to touch, Steps, Acceptance checks, Out of scope, Risks, Routing log)
   is missing or too vague to execute without questions, fix the plan first.
   A weak plan wastes the cheap model's run.

2. **Dispatch.** Spawn the `plan-implementer` agent (Agent tool,
   `subagent_type: plan-implementer`) with the plan path and a reminder to use
   its required final report format.

3. **Verify adversarially, at this model.** When the agent reports back:
   - Read the full diff yourself (`git diff` plus `git status --short` for
     new files); check every changed hunk
     against the plan step it claims to implement, and confirm nothing outside
     "Files to touch" changed.
   - Mechanical checks are already done by `scripts/check.sh`: dependency
     edges and external crates (`check-deps.py`), clock reads, I/O, env and
     threads in `domain`/`app` (`clippy.toml` bans), and unwrap/expect
     outside tests. Don't re-read the diff for those; do look for any new
     `#[allow]`/`#[expect]` that switches one of them off.
   - Spend the review on what tools can't see: domain types in `protocol`,
     use cases on the wrong side, business rules in an adapter instead of
     `domain`, mixed clocks (`ServerInstant` vs `LocalInstant` arithmetic
     without an offset), `f64` seconds outside the player adapter,
     thresholds named and tested at their boundaries.
   - Look for improvisation: scope creep, "improvements" the plan didn't ask
     for, and workarounds where the agent should have stopped.
   - Re-run `scripts/check.sh` yourself rather than trusting reported
     results, plus the plan's own acceptance checks.

4. **Iterate or close.** For fixable gaps, send a follow-up to the SAME agent
   via SendMessage (it keeps its context) rather than spawning fresh or fixing
   it yourself; reserve hand-fixing for trivia smaller than a round-trip.

5. **Log the routing outcome.** Fill in the plan's "## Routing log" section:
   implementer model, number of round-trips, the implementer's token use
   (from the Agent tool result) if available, deviations found in verification,
   which checks passed/failed. This log is the evidence for whether the
   routing pattern is paying off. If the work settled a durable design
   decision, record it in `docs/architecture.md`'s Decisions section too.
