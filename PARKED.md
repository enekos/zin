# Parked: `or more` and the plan-backed guard

Both were built in #63 and left out when it was split into #64 → #65 → #66.
Neither had a user. Revive either one only when its trigger shows up.

## `or more` (commit 3ed2cee)

`steps: 0..3 or more` makes the top of a counter a bound for the check only.

- **Why parked:** no spec uses it. It also makes "proven" mean "proven up to
  the bound" without the property text saying so, and its handling is spread
  over six places (exploration, deadlocks, liveness, `from any state`, plans,
  scenarios). `zin audit`, `observe` and diagrams were never checked against it.
- **Revive when:** a live guard has to count past a bound the check needs.
  The likeliest first case is HRIS `agentPolicy.zin` tracking pending proposals.
  Consider a guard option (`bounds: "ignore"`) first; it needs no language
  change. If it is revived, `zin check` should print the bound ("proven for
  steps ≤ 3"), not only a note.

## Guard from a plan (commit 7af4f93)

`guard({ plan })` runs the guard off a transitions plan in plain JS.

- **Why parked:** it is a second implementation of the monitor. Its value
  matching for maps, sets and records (`same()` in `guard-plan.cjs`) has no
  test, it cannot follow `or more`, and WebAssembly runs wherever Node runs.
  It was a workaround for zin-verify's guard not being released.
- **Revive when:** a runtime that cannot load WebAssembly needs the guard. Add a
  differential test over a spec with maps, sets and records first.
