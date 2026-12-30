# Executable language examples

Each specification below passes `zin check`. Replacing the line before a
`# fails:` comment with the text after it produces a counterexample or a
diagnostic. The language tests check both versions.

## Precedence, scope and short-circuiting

```zin
system "Work queue"
type worker is one of ann, ben
state
  load: map from worker to 0..2 initially map {each: 0, ben: 2}
always some w in worker satisfies (load[w] is 2) and 2 + 1 * 2 is 4
always every w in worker satisfies (load[w] is 0 or 2 / load[w] is 1) # fails: always every w in worker satisfies (2 / load[w] is 1)
```

## Rules about steps

```zin
system "Ratchet"
state
  n: 0..2 initially 0
  locked: boolean initially false
action up
  only when n < 2 and not locked
  n becomes n + 1
action lock
  locked becomes true
each step ensures previous n <= n and (previous locked implies locked)
each step except up ensures n is previous n # fails: each step except lock ensures n is previous n
```

## Simultaneous writes and map overrides

```zin
system "Swap"
type key is one of first, second
state
  values: map from key to 0..2 initially map {each: 1, second: 2}
action swap
  values[first] becomes values[second]
  values[second] becomes values[first]
scenario "One swap"
  swap
  expect values[first] is 2 and values[second] is 1 # fails: expect values[first] is 2 and values[second] is 2
```

## Fairness per call

```zin
system "Delivery"
type item is one of a, b
state
  sent: map from item to boolean initially map {each: false}
action send(i: item)
  assume each call eventually runs if it stays enabled # fails: only when true
  sent[i] becomes true
must reach every i in item satisfies (sent[i])
```

## Shared parameters

```zin
system "Message"
share send(value: boolean) between Client and Server
component Client
  state
    sent: boolean initially false
  on send(value)
    sent becomes value
component Server
  state
    received: boolean initially false
  on send(value) # fails: on send(unknown)
    received becomes value
always Client.sent is Server.received
```

## Records

```zin
system "Order"
state
  order: record(status: one of draft, paid, items: 0..2) initially {items: 0, status: draft}
action add
  only when order.status is draft and order.items < 2
  order.items becomes order.items + 1
action pay
  only when order.items > 0
  order becomes {status: paid, items: order.items}
scenario "Pay for one"
  add
  pay
  expect order is {status: paid, items: 1} # fails: expect order is {status: paid, items: 0}
```

## Optional values

```zin
system "Question"
state
  asked: 1..3 or nothing initially nothing
action ask(n: 1..3)
  only when asked is nothing
  asked becomes n
action answer
  only when asked is not nothing
  asked becomes nothing
always asked is nothing or asked > 0 # fails: always asked > 0
```

## Defaults for absent values

```zin
system "Lease"
type worker is one of ann, ben
state
  lease: record(holder: worker, left: 0..2) or nothing initially nothing
  ticks: 0..2 initially 0
action acquire(w: worker)
  only when lease is nothing
  lease becomes {holder: w, left: 2}
action tick
  ticks becomes lease.left or else 0 # fails: ticks becomes lease.left
```

## Sets

```zin
system "Room"
type worker is one of ann, ben, cid
state
  inside: set of worker initially set {}
action enter(w: worker)
  only when w not in inside and inside.size() < 2
  inside becomes inside.add(w)
action leave(w: worker)
  only when w in inside
  inside becomes inside.remove(w)
always inside.size() <= 2 # fails: always inside.size() <= 1
```

## Lists

```zin
system "Queue"
type message is one of ping, pong
state
  queue: list of at most 2 message initially []
action send(m: message)
  only when queue.size() < 2
  queue becomes queue.append(m)
action deliver
  only when queue is not []
  queue becomes queue.rest()
scenario "First in, first out"
  send(ping)
  send(pong)
  deliver
  expect queue is [pong] # fails: expect queue is [ping]
```

## Channels

```zin
system "Ledger"
type payment is one of p1, p2
state
  credited: 0..2 initially 0
  seen: set of payment initially set {}
channel payments of payment
  holds at most 2
  delivers each message at least once
action pay(p: payment)
  only when p not in seen and payments is []
  send p to payments
receive p from payments
  credited becomes if p in seen then credited else credited + 1 # fails: credited becomes credited + 1
  seen becomes seen.add(p)
always credited is seen.size()
```

## Enumeration values with members

```zin
system "Attempts"
state
  job: one of idle, running(attempt: 1..2) initially idle
action start
  only when job is idle
  job becomes running(attempt: 1)
action retry
  only when job matches running and job.attempt < 2
  job becomes running(attempt: job.attempt + 1)
action stop
  only when job matches running
  job becomes idle
always job is idle or job.attempt >= 1 # fails: always job.attempt >= 1
```

## Given constants

```zin
system "Door"
type Role is one of guest, staff, admin
given may_open: set of Role
given may_open is set {staff, admin} # fails: given may_open is set {guest, staff}
given rank: map from Role to 0..2 is map {each: 0, staff: 1, admin: 2}
state
  last: Role or nothing initially nothing
action push(who: Role)
  only when who in may_open and rank[who] > 0
  last becomes who
never last is guest
can reach last is admin
always every r in may_open satisfies (rank[r] > 0)
```
