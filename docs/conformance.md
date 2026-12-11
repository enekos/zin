# Conformance testing

`zin check` proves things about the model. Conformance testing connects the
model to your code: the implementation must accept exactly the calls the
specification accepts, refuse the ones it refuses, and (where you expose it)
end up in the same state.

## How it works

1. `zin plan spec.zin` verifies the specification and derives a **plan**: a
   set of call sequences, each starting from the initial state. Scenarios come
   first, then generated *tours*.
2. A binding for your test framework loads the plan and registers one test per
   sequence.
3. Each test builds a fresh implementation through your **adapter** and
   replays the sequence. After every step it compares:
   - **accept / reject**: did the implementation allow the call?
   - **state**: whatever your optional `observe` returns, against the model.
     A rejected call must leave the state unchanged.
4. On a mismatch the test fails with the steps taken and, when a shorter path
   to the same model state shows the same failure, that shortest reproduction.

With the default coverage the plan takes **every transition of the model**
(every enabled call in every reachable state) and tries **every rejected call
in every reachable state**. For a deterministic implementation whose
observable state matches the model, that is the whole behavior of the model.

## The adapter

An adapter says how to perform each action, how the implementation says no,
and, optionally, what state can be seen. [Bindings](bindings/index.md#the-adapter-answers-three-questions)
explains the three questions and how values are compared; each framework has
its own page: [Python](bindings/python.md), [JavaScript and TypeScript](bindings/javascript.md),
[Playwright and components](bindings/playwright.md), [Go](bindings/go.md),
[Rust](bindings/rust.md), [JUnit 5](bindings/junit.md).
`zin init <framework> <spec>` prints a skeleton.

## Where the plan comes from

A binding uses a plan file you name, a fresh sibling `<spec>.plan.json`, or
runs the `zin` binary, in that order; see
[where the plan comes from](bindings/index.md#where-the-plan-comes-from). The
Rust binding derives the plan in-process.

## Coverage

`--cover` (or `cover=`) trades thoroughness for time:

| Cover | The plan contains |
| --- | --- |
| `transitions` (default) | every transition, and every rejected call in every state |
| `states` | a visit to every reachable state |
| `actions` | every action accepted once and, where possible, rejected once |
| `scenarios` | only the scenarios you wrote |
| `pairs` | every pair of adjacent calls from every reachable state, including repeated and rejected calls |

`transitions` checks each call once per model state. An implementation that
keeps history the model does not, such as an `ack` that accepts the first
acknowledgement and rejects the second, passes it: the model is in the same
state both times. `pairs` makes each (state, first call, second call) an
obligation. A refusal leaves the model in place, so `ack, ack` and
`reject close, deposit(1)` count. Pairs are chained into tours like
transitions, so a pair plan costs roughly one step per pair, not a fresh
setup per pair. `--pair-limit N` selects a deterministic sample, repetitions
first. The summary reports covered and eligible pairs; covered counts every
distinct adjacent pair the plan exercises, setup included.

`--max-steps` (default 200) is a soft target for tour length. It does not
count the shortest setup to the state a tour has reached, so a deep model is
covered in one long tour instead of restarting from the initial state for
every few calls. A tour ends early only when restarting is cheaper than
walking on.

`--step-budget` is a hard ceiling on every emitted step: authored scenarios,
`can reach` witnesses, routes between obligations and refusals (default and
maximum 2,000,000). A plan that cannot fit exits with a limit error instead
of silently covering less. `scenarios` cover runs only authored scenarios, so
it skips generated witnesses too.

The number of steps is roughly `states × calls`. When that is too many for a
slow implementation (a database, a browser), shrink the model's ranges for
testing, use `states`, or run `transitions` nightly.

## What observe can tell apart

Two states with the same observation are told apart only by a later call.
[`zin observe` and `zin plan --observe`](guides/audit-and-observe.md#zin-observe-can-the-tests-see-the-state)
find the states a test run can never tell apart and add the tests that close
the gap.

## What it does and does not show

- It is exhaustive over the **model**, not over the implementation's code. An
  implementation that behaves differently for `amount = 6` when the model only
  goes to 5 is not exercised there.
- Each test drives the implementation **sequentially**. Concurrency is
  explored in the model (where interleavings are exhaustive); conformance then
  checks that each atomic step of the implementation matches. To check real
  concurrent runs, record when each call starts and returns and use
  `zin linearize` (see [below](#checking-concurrent-histories)).
- State the specification does not model is invisible, except that the report
  tells you when a failure depends on it ("the shortest path to the same
  specification state does not reproduce the original mismatch"). A shorter
  reproduction is only reported when it fails at the same call with the same
  mismatch.
- Liveness is proven about the model. A test cannot show that an
  implementation eventually does something.

## Checking recorded executions

`zin trace spec.zin events.jsonl` replays a linearized log of a real run
against the model. The format and the recorders are in
[checking recorded executions](guides/traces.md).

## Checking concurrent histories

`zin trace` needs a linearized log. A load test, two pods or a flaky
integration test only know when each call started and when it returned.
Log both, and `zin linearize spec.zin history.jsonl` searches for one order
that explains the run:

```json
{"call":1,"key":"app-7","action":"reject","args":["anna"]}
{"call":2,"key":"app-7","action":"reject","args":["ben"]}
{"return":2,"outcome":"accepted"}
{"return":1,"outcome":"rejected"}
{"final":{"emails":1},"key":"app-7"}
```

- `call`: an id (number or string), unique in the file, and the action with
  its `args`, as in a trace.
- `return`: the same id, with `outcome` `accepted`, `rejected` or `unknown`.
- A call that never returns (the process crashed, the request timed out), or
  returns `unknown`, may or may not have taken effect; the search tries both.
- `key`: optional. Calls with different keys belong to independent instances
  of the system (one application, one job) and are checked separately, each
  from the initial state. This is what keeps a large history cheap.
- `final`: optional, last, at most one per key: fields compared with the
  state after the chosen order.

The order must respect real time: a call that returned before another one
started takes effect first. Calls that overlap may take effect in either
order. Each call takes effect at one instant between its start and its
return, and must then have the outcome the implementation reported. A
history passes when some order works (it is **linearizable**); otherwise the
report shows the longest order that agrees and, for each call that could
come next, why it cannot.

```console
$ zin linearize reject.zin history.jsonl
violation: no order of the 2 calls agrees with the specification
longest order that agrees (1 of 2 calls):
  1. reject(ben) [call 2, line 2]
in state emails=1, rejected=true, no remaining call can come next:
  reject(anna) [call 1]: the implementation accepted it, but the specification rejects it
```

Check against the specification you want, not the one you have: a model in
which the check and the write are one atomic step rejects the history of an
implementation that reads, decides and then writes, the moment two calls
overlap and both succeed.

The search visits each pair of (calls not yet placed, model state) once.
`--search-limit N` bounds that number (default 1,000,000) and exits 2 when
it is reached. Keep keys small: thousands of calls spread over many keys are
fast; hundreds of mutually overlapping calls on one key are not.

### Producing histories by exploring interleavings

In JavaScript, `zin-verify/explore` produces these histories itself: it runs
several real calls at once, pauses each at the port calls you wrap and
chooses which goes next, at random or with probabilistic concurrency testing
(PCT). Every run is checked with `zin linearize`. See the
[binding's README](../bindings/js/README.md#exploring-real-interleavings).

## Auditing the specification

Conformance is only as strong as the specification. `zin audit` mutates it one
rule at a time and reports the changes nothing notices; see
[auditing and observability](guides/audit-and-observe.md#zin-audit-is-the-specification-pinned-down).

## CI

The gates (`zin check`, `zin audit`, your tests), JSON output and a complete
workflow are in [continuous integration](guides/ci.md).
