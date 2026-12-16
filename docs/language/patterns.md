---
title: Modeling patterns
parent: Language
nav_order: 8
---

# Modeling patterns
{: .no_toc }

Recipes for the questions every new specification raises: where does the
server go, how do I say "retry", how do I model time. Every example passes
`zin check`.

## Contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

## The environment is actions too

A system is rarely wrong about one call in isolation. It is wrong about
order: the answer that arrives after the user moved on, the second click
before the first one finished. So put the environment's moves into the
specification as actions next to the user's.

```zin
system "Autosave"

state
  draft: 0..2 initially 0
  saved: 0..2 initially 0
  sent: 0..2 initially 0
  status: one of idle, saving, failed initially idle

always
  status is saving or sent is saved

can reach
  status is failed
  saved is 2
  status is saving and draft is not sent

whenever status is saving
  must reach status is not saving

action edit
  only when draft < 2
  draft becomes draft + 1

action save
  only when status is not saving
  only when draft is not saved
  sent becomes draft
  status becomes saving

action server_ok
  assume each call eventually runs if it stays enabled
  only when status is saving
  saved becomes sent
  status becomes idle

action server_fails
  assume each call eventually runs if it stays enabled
  only when status is saving
  sent becomes saved
  status becomes failed
```

```console
$ zin check autosave.zin
ok Autosave: 13 states, 19 transitions, 5 properties, 0 scenarios
```

- `save` records **what was sent** (`sent`), because the server stores that,
  not whatever the draft is when the answer arrives. The `can reach status is
  saving and draft is not sent` line proves the race (an edit while saving)
  is reachable, so it is explored.
- `server_ok` and `server_fails` are the server's answers. The checker
  explores every interleaving with `edit` and `save`.
- In the tests, the adapter *holds* the request and answers it when the plan
  says `server_ok`, so a race replays deterministically. See
  [Playwright and components](../bindings/playwright.md#the-server-as-actions-gate) for `gate`, which does this in
  Playwright.

The full version is
[`examples/editor.zin`](https://github.com/enekos/zin/blob/main/examples/editor.zin).

## Nondeterminism through parameters

Actions are deterministic. A choice the world makes becomes a parameter, and
the checker tries every value:

```zin
system "Payment"

state
  status: one of new, pending, paid, declined initially new
  tries: 0..2 initially 0

can reach
  status is paid
  status is declined

must reach
  status is paid or status is declined

action charge
  assume each call eventually runs if it stays enabled
  only when status is new and tries < 2
  status becomes pending
  tries becomes tries + 1

action answer(ok: boolean, retryable: boolean)
  assume each call eventually runs if it stays enabled
  only when status is pending
  status becomes if ok then paid else if retryable and tries < 2 then new else declined

may stop only when status is paid or status is declined
```

```console
$ zin check payment.zin
ok Payment: 8 states, 10 transitions, 3 properties, 0 scenarios
```

`answer(true, false)`, `answer(false, true)` and so on are separate calls.
The alternative, one action per outcome (`answer_ok`, `answer_retryable`,
`answer_declined`), reads better when outcomes change different fields.
Either way your test adapter drives the chosen outcome into a stub.

## Retries and strong fairness

A bounded retry needs no fairness: the attempt counter makes every loop
finite. An unbounded one does, and the kind matters:

```zin
system "Retry forever"

state
  status: one of waiting, sending, delivered initially waiting

must reach status is delivered

action send
  assume each call eventually runs if it stays enabled
  only when status is waiting
  status becomes sending

action drop
  only when status is sending
  status becomes waiting

action ack
  assume each call eventually runs if it stays enabled
  only when status is sending
  status becomes delivered
```

```console
$ zin check delivery.zin
violation: delivery.zin:6:1: 'must reach status is delivered' fails: the system can run forever without it happening
counterexample:
  start: status=waiting
  then forever:
  1. send  ->  status=sending
  2. drop  ->  status=waiting
```

`ack` is weakly fair, but every `drop` disables it, so it is never
continuously enabled. Promise that a message sent again and again is
eventually acknowledged with `assume each call eventually runs if enabled infinitely often` on `ack`:

```console
$ zin check delivery.zin
ok Retry forever: 3 states, 3 transitions, 1 property, 0 scenarios
```

Only make that promise if the real network keeps it. See
[fairness](properties.md#fairness).

## Queues and channels

A bounded list is a FIFO channel: append with `queue.append(m)`, read with `queue.first()`,
and remove the head with `queue.rest()`.

```zin
action send(m: message)
  only when queue.size() < 2
  queue becomes queue.append(m)

action deliver
  assume each call eventually runs if it stays enabled
  only when queue is not []
  received becomes received.append(queue.first())
  queue becomes queue.rest()
```

Guard every `queue.first()` / `queue.rest()` with `queue is not []`, and every append
with a length check; the checker reports a full list or an empty read as a
model fault otherwise. For a least-recently-used order,
`order.remove_all(k).append(k)` moves `k` to the end.

When the queue is a message broker, declare a [channel](channels.md)
instead: it writes these actions for you, plus the redeliveries, reorderings
and losses the broker allows.
See [`examples/channel.zin`](https://github.com/enekos/zin/blob/main/examples/channel.zin)
and [`examples/recency.zin`](https://github.com/enekos/zin/blob/main/examples/recency.zin).

## Locks and identical workers

Several identical actors are a map from an interchangeable type, and their
actions take the actor as a parameter:

```zin
interchangeable type worker is one of ann, ben, cid, dot
type phase is one of idle, waiting, critical

state
  at: map from worker to phase initially map {each: idle}
  holder: one of ann, ben, cid, dot, nobody initially nobody

never
  some a in worker satisfies (some b in worker satisfies (a is not b and at[a] is critical and at[b] is critical))

action enter(w: worker)
  only when at[w] is waiting and holder is nobody
  at[w] becomes critical
  holder becomes w
```

`interchangeable` lets the checker explore one state per arrangement up to
renaming: 9 states instead of 48 here. See
[interchangeable values](types.md#interchangeable-values) and
[`examples/mutex.zin`](https://github.com/enekos/zin/blob/main/examples/mutex.zin).

For a race between read and write, give each actor a program counter and a
local copy, and split the operation into steps. The checker finds the lost
update in
[`examples/broken/lost-update.zin`](https://github.com/enekos/zin/blob/main/examples/broken/lost-update.zin).

```console
$ zin check examples/broken/lost-update.zin
violation: examples/broken/lost-update.zin:15:3: 'always every w in worker satisfies (at[w] is done) implies counter is 2' is violated
counterexample:
  start: at={alice: idle, bob: idle}, counter=0, seen={alice: 0, bob: 0}
  1. read(alice)  ->  at={alice: holding, bob: idle}
  2. read(bob)  ->  at={alice: holding, bob: holding}
  3. write(alice)  ->  at={alice: done, bob: holding}, counter=1
  4. write(bob)  ->  at={alice: done, bob: done}
```

## Time as tick actions

Zin has no clocks. Model the passing of time as an action, and a timeout as
a counter that the tick advances:

```zin
system "Session with timeout"

type tick is 0..2

state
  session: one of signed_out, active(idle: tick) initially signed_out

always
  session is signed_out or session.idle <= 2
can reach
  session is active(idle: 2)
from any state can reach session is signed_out

action sign_in
  only when session is signed_out
  session becomes active(idle: 0)

action use
  only when session matches active
  session becomes active(idle: 0)

action tick
  only when session matches active
  session becomes if session.idle is 2 then signed_out else active(idle: session.idle + 1)

action sign_out
  only when session matches active
  session becomes signed_out

scenario "Three idle ticks sign you out"
  sign_in
  tick
  tick
  expect refusal of sign_in
  tick
  expect session is signed_out
  expect refusal of tick
```

```console
$ zin check session.zin
ok Session with timeout: 4 states, 10 transitions, 3 properties, 1 scenario
```

The model says nothing about how long a tick is; that is a property of your
implementation's clock. In the tests, the adapter's `tick` advances a fake
clock past one interval.

## Variants instead of stale side fields

A status enum with side fields lets the fields hold values that mean nothing:

```zin
state
  status: one of idle, running initially idle
  attempt: 0..2 initially 0      # meaningless while idle
```

Every stale combination is a distinct state, so the model is larger and the
tests compare values the implementation is free to forget. An enumeration
case with members ties the field to the case:

```zin
state
  job: one of idle, running(attempt: 1..2) initially idle
```

Now `job.attempt` exists only while running, and reading it in another
case is a fault the checker points at. See
[enumerations with members](types.md#enumerations-with-members). The same
goes for "no value yet": use `or nothing` rather than a sentinel `0` or
`nobody`.

## Keep ranges small

Every value in a range is a state the checker visits and the tests replay.
A cart counter from 0 to 100 against one from 0 to 3:

```console
$ zin plan cart.zin --out cart.plan.json
ok Cart: 101 states, 200 transitions, 0 properties, 0 scenarios
plan: 2 tests, 201 accepted steps, 2 rejected steps (cover: transitions) -> cart.plan.json
$ zin plan cart.zin --out cart.plan.json
ok Cart: 4 states, 6 transitions, 0 properties, 0 scenarios
plan: 1 tests, 6 accepted steps, 2 rejected steps (cover: transitions) -> cart.plan.json
```

Both find the same defects at the boundaries (empty, one, full). Choose the
smallest range that still has a "middle": usually 0 to 2 or 0 to 3. When the
real limit matters (a quota of 20), keep the real number in the
implementation and test a configurable copy with a small limit, or model the
quota as `below`, `at` and `over`.

The plan has roughly `states × calls` steps. For a slow implementation (a
browser, a database), small ranges are the difference between seconds and
an hour.

## `can reach` against vacuity

A specification that can do nothing satisfies every `always`. A typo in a
guard can make an important action impossible:

```zin
action close
  only when status is open and balance is 0 and balance > 0
  status becomes closed
```

The safety properties still pass. A `can reach` for each state you care
about catches it:

```console
$ zin check vacuous.zin
violation: vacuous.zin:8:1: 'can reach status is closed' fails: no reachable state satisfies it
```

`zin check` also notes actions that are never enabled. Write a `can reach` for
the full queue, the last retry, the failure path: each one also becomes a
`reaches:` test in the plan that drives the implementation there.

## `from any state can reach` for recovery

`from any state can reach c` says no state is a dead end with respect to `c`: from
anywhere, some run still gets back. It is the property for "the system can
always recover", "a user can always sign out", "the lock can always be
freed":

```zin
from any state can reach holder is nobody
from any state can reach session is signed_out
```

It holds even without fairness, because it asks whether a way back exists,
not whether it is taken. When you need the way back to be *taken*, use
`whenever p` with an indented `must reach q` with fairness on the recovering actions.

## Check the specification itself

- `zin audit spec.zin` drops and alters each rule in turn and reports the
  changes no property or scenario notices. A survivor is a missing property,
  a missing scenario line, or a redundant rule.
- `zin check --inductive spec.zin` asks whether the `always` properties
  explain themselves action by action. See
  [inductive invariants](properties.md#induction).
- `zin observe spec.zin --fields a,b` asks whether a test that observes only
  `a` and `b` can tell every state apart. See
  [what observe can tell apart](../guides/audit-and-observe.md#zin-observe-can-the-tests-see-the-state).
