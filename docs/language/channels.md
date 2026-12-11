---
title: Channels
parent: Language
nav_order: 7
---

# Channels
{: .no_toc }

A message broker makes promises a handler is easy to misread. Pub/Sub, SQS,
Kafka consumers and webhook senders deliver each message **at least once**:
when an acknowledgement is lost, the message comes again. Messages on two
topics, or on one topic without an ordering key, arrive **in any order**.
A `channel` states those promises, and the checker plays out every delivery
they allow: duplicates, reorderings and, if you say so, losses.

## Contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

## A first look

```zin
system "Status events"

type event is one of happened

state
  account: one of open, closed initially open
  card: one of active, blocked initially active

channel closes of event
  holds at most 2
  delivers each message at least once
  in any order

channel reopens of event
  holds at most 2
  delivers each message at least once
  in any order

define settled as closes is [] and reopens is []

always
  settled implies (account is open implies card is active)

action close
  only when account is open
  account becomes closed
  send happened to closes

action reopen
  only when account is closed
  account becomes open
  send happened to reopens

receive e from closes
  card becomes blocked

receive e from reopens
  card becomes if account is open then active else card
```

The account publishes `closed` and `reopened` events on two topics, and a
card service blocks or unblocks the card. Each handler is right on its own.
Together they are not:

```console
$ zin check status.zin
violation: status.zin:22:3: 'always settled implies (account is open implies card is active)' is violated
counterexample:
  start: account=open, card=active, closes=[], reopens=[]
  1. close  ->  account=closed, closes=[happened]
  2. reopen  ->  account=open, reopens=[happened]
  3. deliver_reopens(happened)  ->  reopens=[]
  4. deliver_closes(happened)  ->  card=blocked, closes=[]
```

The reopen is handled before the close it follows, and an open account ends
up with a blocked card. The fix is for the close handler to read the
account's state when the message is handled, rather than trust the message:

```zin
receive e from closes
  card becomes if account is closed then blocked else card
```

```console
$ zin check status.zin
ok Status events: 30 states, 108 transitions, 1 property, 0 scenarios
```

## Declaring a channel

```zin
channel <name> of <type>
  holds at most <n>
  delivers each message exactly once | at least once | at most once
  in order | in any order
```

| Line | Meaning |
|:--|:--|
| `holds at most <n>` | Required. At most `n` messages are in flight; a `send` waits while the channel is full. Keep it small: 2 or 3 finds most ordering bugs. |
| `delivers each message exactly once` | Each message is handled once. Use it for the ideal you assume, and compare. |
| `delivers each message at least once` | A message can be handled again after it was handled: its acknowledgement was lost. Pub/Sub, SQS, Kafka consumers and most webhooks. |
| `delivers each message at most once` | A message can vanish before it is handled: it was acknowledged before the work, and the worker died. |
| `in order` | Messages are handled in the order they were sent, as with an ordering key or a single FIFO queue. |
| `in any order` | The default. Any message in flight can be handled next. |

The channel is a field: a `list of at most <n> <type>`, initially `[]`.
Properties read it like any list, as in `closes is []`, `p in payments`, or
`whenever payments is not [] must reach payments is []`. Only `send` and
`receive` change it; assigning to it is an error.

## Sending and receiving

`send <message> to <channel>` in an action appends the message to the channel.
An action may send several messages, to one channel or many.

`receive <message> from <channel>` is the channel's one handler. Its body is
an action body (`only when` guards, assignments, `send`, a fairness promise)
with `<message>` in scope. A handler that sends is how one service passes work
to the next.

## What the checker explores

Each handler becomes ordinary actions, named after the channel, that tests and
traces call like any other:

| Action | When | What happens |
|:--|:--|:--|
| `deliver_<channel>(m)` | always | The handler runs on `m` and `m` leaves the channel. |
| `redeliver_<channel>(m)` | at least once | The handler runs on `m` and `m` stays: it comes again. |
| `lose_<channel>(m)` | at most once | `m` leaves the channel and the handler never runs. |

`m` is any message in the channel, or only the first when the channel is
`in order`. The handler's `only when` guards apply to both `deliver` and
`redeliver`: a message the handler refuses waits in the channel.

`deliver` is weakly fair unless the handler states its own promise: a message
the handler keeps accepting is eventually acknowledged. `redeliver` and `lose`
promise nothing. They may happen, and need not.

A scenario drives the broker as it would any actor:

```zin
scenario "A duplicate is credited once"
  pay(p1)
  redeliver_payments(p1)
  expect credited is 1 and payments is [p1]
  deliver_payments(p1)
  expect settled and credited is 1
```

## Idempotent handlers

At-least-once delivery turns every handler with a side effect into a question:
what does the second run do? [`examples/ledger.zin`](https://github.com/enekos/zin/blob/main/examples/ledger.zin)
credits a payment once however many times it arrives, because the handler
records what it credited:

```zin
receive p from payments
  credited becomes if p in seen then credited else credited + 1
  seen becomes seen.add(p)
```

Drop the `seen` check and the checker finds the double credit in three
steps: `pay(p1)`, `redeliver_payments(p1)`, `deliver_payments(p1)`. A publisher that retries, written as
an action that sends the same message again, finds the same bug by another
route.

## Testing the real consumer

The generated actions are in the plan like any other, so an adapter can drive
the real consumer through them:

- `deliver_<channel>(m)`: call the handler with `m` and acknowledge.
- `redeliver_<channel>(m)`: call the handler with `m` and do not acknowledge,
  or call it a second time with the same message.
- `lose_<channel>(m)`: drop the message.

With `zin trace`, record a delivery as `deliver_<channel>` and a delivery
attempt that was not acknowledged as `redeliver_<channel>`.

## Limits

- A handler runs as one step. Two copies of a message handled at the same
  time, each reading before the other writes, are a race inside the handler:
  find those with [`zin-verify/explore`](../conformance.md#producing-histories-by-exploring-interleavings).
- Messages are values. Two equal messages in a channel are interchangeable;
  give messages an identity (a payment, an event number) when that matters.
- The channel bound is part of the model. A `send` that waits on a full
  channel stands for a run the checker did not explore, not a lost message.
