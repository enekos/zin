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
| `A alone can reach P` | Some execution from the initial state that takes only A's actions reaches P. |
| `from any state A alone can reach P` | Every reachable state has a route to P through A's actions alone. |
| `A alone can never cause P` | Whenever P starts to hold, someone other than A has acted since P last held, or since the start. |
| `never take X, Y when P` | No reachable state where P holds takes a step of action X or Y. Without `when P`, no reachable state does. |
| `each step ensures P` | Every step from a reachable state satisfies P, which compares the state after the step with the state before it through `previous`. |
| `each step of X, Y ensures P` | Every step of action X or Y satisfies P. |
| `each step except X, Y ensures P` | Every step of an action other than X and Y satisfies P. |
| `known violation: <property>` | The property fails, as recorded. The check reports how, and fails once the property holds. |

## Actors

`by agent` after an action's signature names who takes it. An actor is any name; `agent`, `human`,
`operator` and `harness` are the usual cast of an agent harness. `A` in the rules above lists actors
joined by `and` or commas, such as `agent and harness alone can never cause sent`. Steps of actions
without an actor, or of other actors, do not count as A's.

```zin
system "Outbox"
state
  pending: boolean initially false
  approved: boolean initially false
  sent: boolean initially false
action draft by agent
  only when not pending
  pending becomes true
  sent becomes false
action approve by human
  only when pending
  approved becomes true
action send by harness
  only when pending and approved
  pending becomes false
  approved becomes false
  sent becomes true
agent and harness alone can never cause sent
from any state agent alone can reach pending
```

`can never cause` is about provenance, not reachability: `sent` is reachable, but only after a
person acted. Without `approved becomes false`, the first approval would license every later send
and the check fails with the run `draft, approve, send, draft, send`. A condition that stays true does
not start to hold again, so it is not caused again. `zin plan` records each action's actor, and
`zin trace` checks the `actor` an event names against the specification.

## Steps

`never take` is about steps rather than states: it rules out taking an action
where a condition holds. They say directly what a state property would need a ghost field for, such
as `ran` set by every action so that `never ran and agent is stopped` can see the last step.

```zin
never take run when risk is high and via is bulk
never take run, auto_run when agent is stopped
never take read, propose, finish when agent is stopped
```

The condition is read in the state the step leaves from. A failure shows the shortest run that ends
with a step it rules out.

## Each step

`each step ensures` relates two states: the one a step leaves from and the one it reaches. `previous`
reads the first, everything else the second. It states a rule about change directly, such as a total
that never falls, a status that never goes back, or a field only certain actions may touch:

```zin
each step of deposit ensures
  every c in Customer satisfies (balance[c] >= previous balance[c])
each step ensures previous frozen implies frozen
each step except deposit, withdraw ensures balance is previous balance
```

Inside a component, `of` and `except` use that component's local action names. If two components
have a local `tick`, put the rule in the component whose `tick` it describes. A counterexample
uses the qualified name, such as `Clock.tick`.

`previous` applies to the whole operand after it: `previous x[last]` reads both `x` and `last` before the
step. To read the old map at the key `last` has after the step, write `(previous x)[last]`:

```zin
each step ensures last is nothing or x[last] is (previous x)[last] + 1
```

`previous` appears only in these properties, does not nest, and cannot read a list item that a
quantifier outside it stands for. A field called `previous` is still read as a field. A failure
shows the shortest run that ends with a step breaking the condition. A step that leaves the state
unchanged is still a step: a condition such as `n > previous n` fails on it.

Under symmetry reduction each step is taken again from its representative, so the condition sees the
state the step actually reaches, not the renamed one exploration stored. `--inductive`, safety
certificates and `zin prove` cover state invariants only and leave these properties out.

## Known violations

A finding is a property that fails. Record it as one, so the check keeps proving it fails, prints
the shortest run that shows how, and fails the moment a fix makes it hold:

```zin
# Approve-all sends a message after the model read untrusted text.
known violation: never take approve_all when tainted and pending[egress] > 0
```

```text
ok Agent harness: 235 states, 1612 transitions, 8 properties, 4 known violations, 5 scenarios
  known violation: never take approve_all when tainted and pending[egress] > 0 fails: the last step is one it rules out
    run: send, read(untrusted), propose(egress, false), approve_all
  ...
```

A known violation is not assumed anywhere else: exploration does not stop at it, and `--inductive`
leaves it out. `known violation:` takes one property on its line; a `whenever` keeps its indented
`must reach`.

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

Removing the assumption lets `wait` run forever.

An actor can make the same promise as a whole, without saying which action:

```zin
assume human eventually acts if it stays enabled
```

The actor is enabled when one of its actions is, perhaps a different one from state to state. If it
stays enabled, it eventually takes one of them; `... if enabled infinitely often` is the strong form.
The wording is the per-call one, with the actor in place of `each call`. A person who answers a
proposal by approving or denying it is fair this way, though neither answer alone is promised. For a
model, `assume agent eventually acts ...` says it answers with some decision, which is weaker, and
truer, than promising that it calls `finish`. Approval is still reachable from every state. Weak fairness applies when a specific call stays enabled. Strong fairness is written `assume each call eventually runs if enabled infinitely often` and covers calls enabled repeatedly with interruptions. Arguments matter. Taking one worker's call does not satisfy another worker's fairness obligation.

A maximal execution ends when all calls are disabled or continues forever. A liveness failure reports a finite dead end or a path into a repeating loop. A safety failure includes a shortest path to the offending state.

```console
$ zin check examples/broken/stuck-job.zin
violation: examples/broken/stuck-job.zin:10:3: 'must reach status is succeeded' fails: the system can run forever without it happening
counterexample:
  start: status=queued
  then forever:
  1. start  ->  status=running
  2. crash  ->  status=queued
```

`succeed` is weakly fair, and a crash keeps disabling it. Declaring
`assume each call eventually runs if enabled infinitely often` on `succeed` (a call enabled again and
again is eventually taken) makes the property hold.

## Induction

`zin check --inductive` additionally tests whether every call preserves the conjunction of the safety properties from all well-typed states satisfying them. Its counterexample may be unreachable. Ordinary verification and the optional induction report answer different questions.
