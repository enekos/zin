---
title: Scenarios
parent: Language
nav_order: 5
---

# Scenarios

Each scenario begins in the initial state. A bare call must be accepted, `expect refusal of` must be refused, and `expect` checks an observation at that step. Refusals leave the state untouched. Scenarios are checked against the model and seed generated conformance tests.

```zin
scenario "A paid order can ship only once"
  expect refusal of ship(ann)
  add(ann)
  pay(c: ann, d: tue)
  ship(ann)
  expect orders[ann].status is shipped
  expect refusal of ship(ann)
```

Use bare names for calls without arguments and parentheses for positional or named arguments. Named arguments can be reordered. Use the parameter names from the declaration. A replay divergence prints a scenario you can paste into the spec.
