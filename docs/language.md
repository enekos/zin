# The Zin language

A spec describes a finite system, the calls it accepts, and the properties its executions must satisfy. Indent block bodies with spaces. A comment starts with `#`. Expressions can span lines inside delimiters.

```zin
system "Latch"

state
  locked: boolean initially false

action lock
  locked goes from false to true

action unlock
  locked goes from true to false

from any state can reach not locked

scenario "Lock twice"
  lock
  expect refusal of lock
  unlock
  expect not locked
```

| Subject | Forms |
| --- | --- |
| [Types and initial values](language/types.md) | Inclusive integer ranges, booleans, enums, records, total maps, optionals, sets, bounded lists, payload cases, interchangeable values |
| [State and actions](language/state-and-actions.md) | `field: Type initially value`, `action name(parameter: Type)`, `only when`, `becomes`, `goes from … to …` |
| [Expressions](language/expressions.md) | Paths, pure collection methods, comparisons, arithmetic, short-circuit logic, conditionals, quantified predicates, counting, lazy defaults, named conditions |
| [Properties](language/properties.md) | Safety, reachability, recovery, progress, responses, allowed stopping states, weak and strong fairness, induction |
| [Scenarios](language/scenarios.md) | Accepted calls, expected refusals, state assertions, named and positional arguments |
| [Composition and source files](language/composition.md) | Components, shared action signatures, participant handlers, qualified paths, includes and component plans |
| [Diagnostics](language/diagnostics.md) | Source locations, suggested fixes, model faults, counterexamples and unguarded reads |

## Exploration limits

`explore at most 100000 states` sets a spec's state limit. The default is one million states. Exploration also limits transitions to 20 million, distinct calls to 100,000, and scalar slots to 4,096. Reaching a limit ends the check with an error.

[Executable language cases](language-cases.md) give passing examples with one-line changes that produce a fault, diagnostic or counterexample.
