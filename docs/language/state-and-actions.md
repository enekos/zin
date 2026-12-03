---
title: State and actions
parent: Language
nav_order: 2
---

# State and actions

Declare each field with its type and constant initial value. Place a long initializer on an indented line beginning with `initially`. Every scalar slot must receive a value.

```zin
system "Turnstile"
state
  locked: boolean initially true
  coins: 0..2 initially 0

action pay
  only when coins < 2
  locked goes from true to false
  coins becomes coins + 1

action pass
  locked goes from false to true

scenario "One coin buys one passage"
  expect refusal of pass
  pay
  pass
  expect refusal of pass
  expect coins is 1
```

An action is an external call. The checker tries every tuple of arguments in every reachable state. Parameters use the same `name: Type` notation as fields and must range over finite scalar types. Separate actions or parameters express choices the environment can make.

A guard occupies its written position in the list of requirements. A false guard refuses the call. `path goes from A to B` inserts an equality guard at that position and assigns the next value `B`. All right-hand sides read the state before the call. All updates commit together. Unassigned fields retain their values. A range error or two conflicting writes are faults in the model.

An action without updates can take a step that leaves the state unchanged. Such steps matter when checking progress.

`action draft(to: Contact) by agent` names who takes the action. Actors restrict [properties](properties.md#actors) such as `agent alone can never cause sent`, and a [guard](../guides/agents.md) can list what one actor may do next. A shared action names its actor on the `share` line.
