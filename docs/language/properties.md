---
title: Properties
parent: Language
nav_order: 4
---

# Properties

A property on a heading can also introduce a block. Each indented condition then states a separate property.

| Rule | Meaning |
| --- | --- |
| `always P` | Every reachable state satisfies P. |
| `never P` | Every reachable state excludes P. |
| `can reach P` | Some execution from the initial state reaches P. |
| `from any state can reach P` | Every reachable state has a route to P. |
| `must reach P` | Every maximal execution from the initial state reaches P under the declared fairness assumptions. |
| `whenever P` with an indented `must reach Q` | Every execution starting in a reachable P state reaches Q, possibly immediately. |
| `may stop only when P` | Every state with no enabled calls satisfies P. A P state can have outgoing calls. |

## Fairness

```zin
system "Approval"
state
  approved: boolean initially false
action wait
  only when not approved
action approve
  assume each call eventually runs if it stays enabled
  approved goes from false to true
must reach approved
may stop only when approved
```

Removing the assumption lets `wait` run forever. Approval is still reachable from every state. Weak fairness applies when a specific call stays enabled. Strong fairness is written `assume each call eventually runs if enabled infinitely often` and covers calls enabled repeatedly with interruptions. Arguments matter. Taking one worker's call does not satisfy another worker's fairness obligation.

A maximal execution ends when all calls are disabled or continues forever. A liveness failure reports a finite dead end or a path into a repeating loop. A safety failure includes a shortest path to the offending state.

## Induction

`zin check --inductive` additionally tests whether every call preserves the conjunction of the safety properties from all well-typed states satisfying them. Its counterexample may be unreachable. Ordinary verification and the optional induction report answer different questions.
