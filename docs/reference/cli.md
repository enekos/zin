---
title: Command line
parent: Reference
nav_order: 1
---

# Command line
{: .no_toc }

## Contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

```text
zin check <spec>... [--format json] [--symmetry on|off] [--inductive | --require-inductive] [--fix]
zin check <spec> --certificate FILE
zin verify <spec> <certificate> [--against REVISION]... [--out FILE] [--format text|json]
zin prove <spec> --backend lean [--format text|lean]
zin refine <abstract> <concrete> [--mode equivalence|inclusion] [--field old=new] [--action old=new] [--max-pairs N]
zin plan <spec> [--out FILE] [--cover transitions|states|actions|scenarios|pairs] [--max-steps N]
         [--step-budget N] [--pair-limit N] [--component NAME] [--observe FIELDS]
zin observe <spec> [--fields a,b] [--component NAME]
zin trace <spec> <events.jsonl|-> [--symmetry on|off]
zin linearize <spec> <history.jsonl|-> [--search-limit N] [--symmetry on|off]
zin audit <spec>
zin audit <spec> --assumptions [--max-subsets N] [--format text|json]
zin init <framework> <spec>
zin report <spec>
zin diagram <spec> [scenario]
zin explain [code]
zin --version
```

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | ok |
| `1` | the specification or the implementation is wrong: a property fails, a mutant survives, a trace diverges, two models disagree, states are blind |
| `2` | the input could not be used: a syntax or type error, a missing file, a bad flag, a limit |

Every command that takes a specification reads it with its `include` files. `-` in place of a path
reads one self-contained specification from standard input.

## `zin check`

Explores every reachable state of each specification and checks every property and scenario.

```console
$ zin check loan.zin
ok Library loan: 15 states, 26 transitions, 4 properties, 2 scenarios
```

| Flag | |
| --- | --- |
| `--format json` | one [`check/1`](../plan-format.md#check1) document for all files: counts, properties with spans, notes, and for failures the error `kind`, `code`, `span`, `related`, `message`, `trace` and `fixes` |
| `--symmetry on\|off` | reduce [interchangeable values](../language/types.md) (default `on`) |
| `--inductive` | also ask whether the `always`/`never` properties are inductive: whether every call from any well-typed state satisfying them keeps them. A non-inductive result is a note, not a failure. See [properties](../language/properties.md) |
| `--require-inductive` | run the same check and require at least one ordinary safety property and an inductive conjunction. Exit 1 for an empty set or a counterexample to induction, 2 for an input or exploration limit. Use on models whose invariants are intended to be closed under every enabled step. |
| `--fix` | apply each fix a diagnostic is sure of, re-check, and repeat until the specification checks or an error has no single fix |

```console
$ zin check typo.zin
spec: typo.zin:23:18: unknown name mm; declare it or use a quoted enum value
  hint: did you mean `m`?
    23 |   holder becomes m
       |                  ^
  = see: zin explain name.unknown

$ zin check --fix typo.zin
fixed typo.zin:23:18: mm -> m
fixed typo.zin:29:13: renewal -> renewals
ok Library loan: 15 states, 26 transitions, 4 properties, 2 scenarios
```

After a successful check, `zin check` also prints notes: actions never enabled in any reachable state,
reads that can find no value and that nothing guards, and why symmetry reduction was not used. See
[diagnostics](../language/diagnostics.md).

## `zin verify`

`zin check SPEC --certificate FILE` writes a new [finite safety certificate](../guides/certificates.md)
after a successful check of one model. It requires a filesystem supporting hard links,
refuses an existing path before checking and cannot be combined with `--fix` or `--symmetry on`.

`zin verify SPEC FILE` independently checks the cover for ordinary `always` and `never`
claims. One input may be `-` for standard input. Exit 0 means the cover proves these
state invariants. Exit 1 means an obligation failed. Invalid artifacts, unsupported
features and limits exit 2.

Use `--against REVISION` to [check a change](../guides/certificates.md#rechecking-a-change).
Each revision is compared with the same freshly verified baseline. The first
failure stops the batch. With exactly one revision, `--out FILE` issues a new
standalone certificate after success, with the same file creation rules.

`--format json` returns `safety-report/1` with `ok` and `results` in input order,
starting with the baseline. Each result names the file, fingerprint, scope and
cover size. It reports `checked_calls` and `reused_calls`, with a `reused` flag
on each invariant and action. On verification failure `ok` is false and `file`
and `error` identify the failing input. Invalid command options go to stderr.

## `zin prove`

`zin prove SPEC --backend lean` asks a local Lean 4 installation to prove the
[unbounded integer interpretation](../guides/certificates.md#proofs-over-mathematical-integers)
of the ordinary state invariants. All integer field and parameter bounds disappear.
The original finite model and its other properties still need `zin check`.

`--format lean` writes the checked Lean source to stdout on success. A missing
backend, unsupported expression or unproved obligation exits 2. Failure to find a
proof does not establish a counterexample.

## `zin refine`

Use `zin refine old.zin new.zin` to check a model change against an existing contract.
Both specifications can pass `zin check` even when the new one refuses a call that used to work.

For example, reduce the channel capacity in the ledger example from two payments to one.
Both versions pass their properties and scenarios. After the first payment, the second is
now refused. From the repository root, try the change without editing the file.

```console
$ sed 's/holds at most 2/holds at most 1/' examples/ledger.zin | zin refine examples/ledger.zin -
violation: concrete rejects pay(p2), but abstract accepts pay(p2)
paired witness (abstract | concrete):
  initially credited=0, paid=[], payments=[], retried=[], seen=[] | credited=0, paid=[], payments=[], retried=[], seen=[]
  pay(p1) | pay(p1)  ->  paid=[p1], payments=[p1] | paid=[p1], payments=[p1]
```

The left side is the old (abstract) contract. The right side is the new (concrete) model.
Zin checks each model independently, then compares their full graphs starting at the initial states.

| Flag | Meaning |
| --- | --- |
| `--mode inclusion` | Let the new model refuse calls the old one accepts. The default, `equivalence`, requires both to accept and refuse the same calls. |
| `--field balance=credit` | Read the new field `credit` as the old `balance`. |
| `--field 'balance=credit - debit'` | Compute the old `balance` from the new state. The expression may read fields and definitions of the new specification, and its value must have the old field's kind: a number, true/false value or enum value. |
| `--action deposit=add` | Compare `deposit` with `add`. Both must have the same actor and accept the same argument names and domains. Parameter order may differ. |
| `--max-pairs N` | Compare up to `N` distinct reachable state pairs, including the initial pair. The default is 1,000,000. Each model's own exploration limits still apply. |

Repeat a mapping flag for each rename. All other names match by identity. Every old field
and action needs its own distinct target. At each pair, the old fields must agree, with sets
compared by membership and lists by position. By default both models must accept and refuse the same
mapped calls. Extra fields are hidden. Extra actions can change hidden state, but must preserve
the visible fields and all future call outcomes. The witness marks these private steps as `(stutter)`
on the left.

With `--mode inclusion`, every call the new model accepts must be one the old model accepts,
with the same visible fields afterwards; the new model may refuse more. This is the check for an
implementation model that does less than its contract: a smaller queue, a stricter guard, a step
split in two by a private action. Both models are deterministic, so each new run has exactly one
old run to match, and comparing reachable pairs decides it exactly.

An account holds up to four, and a ledger implementing it holds up to three:

```zin
system "Account"
state
  balance: 0..4 initially 0
action deposit
  only when balance < 4
  balance becomes balance + 1
action withdraw
  only when balance > 0
  balance becomes balance - 1
```

```zin
system "Ledger"
state
  credit: 0..4 initially 0
  debit: 0..4 initially 0
action deposit
  only when credit - debit < 3 and credit < 4
  credit becomes credit + 1
action withdraw
  only when credit > debit
  debit becomes debit + 1
```

The default mode reports the fourth deposit the ledger refuses. Inclusion accepts it:

```console
$ zin refine account.zin ledger.zin --mode inclusion --field 'balance=credit - debit'
ok ledger.zin refines account.zin by trace inclusion: 14 reachable state pairs
```

A computed field is checked in every reachable pair. A value outside the old field's type, such as
`-1` for `0..4`, or a fault such as division by zero, is a mapping error that names the new state.
Numeric and boolean constants such as `--field balance=0` are expressions too. An enum value
must be one the new specification declares. Quote a standalone enum value as in
`--field 'status="open"'` to distinguish it from a field name.

A call or field mismatch exits `1` with a shortest distinguishing sequence, counting private steps.
The first line names the difference. For a refusal, the paired steps show how to reach the
state where the call differs. An invalid mapping or an exhausted limit exits `2`.

### Progress carries over

Agreeing on every step is not enough: a new model that refuses every call, or loops on a
private action, never takes a wrong step. So in both modes, after the steps agree, the old
model's progress rules must also hold on the new model:

- each `must reach` and `whenever ... must reach` rule, read through the field mapping and
  checked under the **new** model's fairness assumptions;
- `may stop only when`, at every new state where nothing is enabled.

The old model's own fairness assumptions are not borrowed. If the old model proves
`must reach on` because `light` is fair, the new model must say how its own implementation
of `light` is fair too.

This contract promises that once the light is on, the work gets done:

```zin
system "Contract"
state
  on: boolean initially false
  done: boolean initially false
action light
  only when not on
  on becomes true
action finish
  assume each call eventually runs if it stays enabled
  only when on and not done
  done becomes true
whenever on
  must reach done
```

The new model adds a private `poll` and drops the promise on `finish`:

```zin
system "Concrete"
state
  on: boolean initially false
  done: boolean initially false
  phase: boolean initially false
action light
  only when not on
  on becomes true
action finish
  only when on and not done
  done becomes true
action poll
  phase becomes not phase
```

```console
$ zin refine contract.zin concrete.zin --mode inclusion
violation: concrete breaks abstract 'whenever on must reach done': the concrete system can run forever without it happening, under its own fairness assumptions
counterexample:
  start: done=false, on=false, phase=false
  1. light  ->  on=true
  then forever:
  2. poll  ->  phase=true
  3. poll  ->  phase=false
```

Here the old model assumes `finish` eventually runs. The new one makes no such promise, so it may
`poll` forever. Add `assume each call eventually runs if it stays enabled` to the new `finish`
and the check passes, reporting the rule it kept:

```console
ok concrete.zin refines contract.zin by trace inclusion: 6 reachable state pairs, 1 progress rule kept
```

A progress failure shows a concrete run that stops or loops. The checker does not minimize
the loop. In inclusion mode a model that refuses everything can pass when the old model
promises no progress.
`can reach` and `from any state can reach` are not carried: a new model may remove a path to a
state on purpose. Check them on the new model itself.

## `zin plan`

Checks the specification, then derives the conformance [plan](../plan-format.md#plan1) as one line of
JSON.

```console
$ zin plan loan.zin --out loan.plan.json
ok Library loan: 15 states, 26 transitions, 4 properties, 2 scenarios
plan: 4 tests, 52 accepted steps, 64 rejected steps (cover: transitions) -> loan.plan.json
```

| Flag | Default | |
| --- | --- | --- |
| `--out FILE` | standard output | where to write the plan |
| `--cover` | `transitions` | `transitions`: every transition and every refusal in every state; `states`: every state; `actions`: every action accepted and refused once; `scenarios`: only yours; `pairs`: every adjacent pair of calls from every state |
| `--max-steps N` | `200` | soft target for tour length, not counting the setup to the state a tour reached |
| `--step-budget N` | `2000000` (also the maximum) | hard ceiling on every emitted step; a plan that does not fit is a limit error |
| `--pair-limit N` | none | with `--cover pairs`, a deterministic sample of N pairs, repetitions first |
| `--component NAME` | whole system | test one `component` of a composition, the others becoming its environment |
| `--observe FIELDS` | none | add *identify* tests that confirm each state reached when `observe` returns exactly these comma-separated fields; `''` for an adapter without `observe` |

```console
$ zin plan loan.zin --cover pairs --pair-limit 20 --out loan.pairs.json
ok Library loan: 15 states, 26 transitions, 4 properties, 2 scenarios
plan: 4 tests, 37 accepted steps, 41 rejected steps (cover: pairs, 68 of 540 pairs) -> loan.pairs.json
```

The covered count includes every distinct adjacent pair the plan exercises, setup included.

## `zin observe`

Which states a test run can tell apart when `observe` returns the given fields. Without `--fields`,
for an adapter with no `observe`. Exits `1` when some states can never be told apart.

| Flag | |
| --- | --- |
| `--fields a,b` | the fields `observe` returns |
| `--component NAME` | for an adapter of one component of a composition |

See [auditing and observability](../guides/audit-and-observe.md#zin-observe-can-the-tests-see-the-state).

## `zin trace`

Checks a JSON-lines log of a real execution. `-` reads the log from standard input.

```console
$ zin trace loan.zin events.jsonl
ok Library loan: 7 events in 1 run(s) conform to the specification
```

See [checking recorded executions](../guides/traces.md) for the format.

## `zin linearize`

Checks a concurrent history, in which each call has a start and a return, by searching for an order of
effect that respects real time and that the specification accepts. `-` reads the history from
standard input.

| Flag | Default | |
| --- | --- | --- |
| `--search-limit N` | `1000000` | how many (calls not yet placed, model state) pairs the search may visit; exit `2` when reached |
| `--symmetry on\|off` | `on` | reduce [interchangeable values](../language/types.md) |

See [checking concurrent histories](../conformance.md#checking-concurrent-histories) for the format.

## `zin audit`

Mutates the specification one rule at a time and reports the changes no property or scenario notices.
Exits `1` when a mutant survives. At most 500 mutants per run. See
[auditing](../guides/audit-and-observe.md#zin-audit-is-the-specification-pinned-down).

### Fairness assumptions

`--assumptions` checks the original specification first, then asks which explicit fairness
clauses each progress property needs. It reuses the full reachable graph with symmetry off.
Each trial changes only which infinite paths count as fair. Guards, terminal states and
implicit broker delivery promises stay fixed. See the [editor example](../guides/audit-and-observe.md#which-fairness-promises-does-a-property-need).

`--max-subsets N` allows 1 to 4096 trials **per progress property** (default 256). The
baseline already covers the full set. Keeping more promises never breaks progress, so a
set that contains a sufficient set is sufficient and a set inside a failing set fails.
Zin tries the empty set, then each single omission in source order. After that it picks
a subset no trial has settled, shrinks it to a minimal sufficient set or grows it to a
largest failing set, and repeats until every subset is settled. A property that needs no
explicit fairness takes one trial. Otherwise expect about `n` trials for the omissions
plus up to `n` for each minimal sufficient set and each largest failing set, where `n`
is the number of explicit clauses.

The audit supports up to 62 explicit clauses. A comparison is incomplete when it runs
out of trials, when the report's 100,000 trace steps are used up, or when a property
has too many alternative sets to enumerate. The model's state limit still applies.
Before reporting a loop, Zin replays it on the graph: every step is a real transition,
the loop closes, the goal is never reached after the trigger, and the loop honors every
promise that remains.

| Exit | Meaning with `--assumptions` |
| --- | --- |
| `0` | Complete report. A dependency is informational, even when removing it produces a loop. |
| `1` | An unexpected violation or model fault, including a failed baseline. |
| `2` | Invalid input, a limit, or an incomplete comparison. |

#### Reading `assumptions/1`

`--format json` prints one document. `version`, `fingerprint`, `state_limit` and
`max_subsets` identify the run. `baseline` is the per-file check result, including any
expected violations. A failed baseline stops the audit. On a check or audit error, read
`phase` (`baseline` or `audit`) and `error`. Invalid command options go to standard error.

- `clauses` lists explicit assumptions with one-based IDs, source spans, names, fairness
  kinds, scopes and expanded calls. Removing a clause removes all its promises together.
  `fixed` lists implicit assumptions that remain in every trial.
- `properties` gives each passing property's text, span and kind. Safety, reachability
  and vacuous claims have `comparison: null`. Known violations stay in `baseline`.
- For progress, `comparison.required` lists IDs whose individual omission caused a
  failure. `minimal_sets` lists all inclusion-minimal sufficient sets, smallest first.
  `[[1],[2]]` means either clause alone suffices. `[[]]` means no explicit clause is
  needed. In a complete comparison a subset holds exactly when it contains one of them.
- `trials` lists only the subsets Zin checked, in the order it tried them. Each entry
  records `kept`, `removed`, `holds` and `trace`. A failing trace gives the initial
  state, calls and resulting states. `loop_from` is the zero-based index of the first
  repeating step. The text report prints a loop only for failing trials whose `removed`
  set contains no smaller failing removal. In a complete comparison those are all the
  smallest removals that break the property.
- If a comparison stops early, `complete` is false for the comparison and the report.
  `stopped` is `max-subsets`, `trace-steps` or `search-space` (`null` when complete),
  `untested_omissions` names single omissions that were not reached and `minimal_sets`
  is `null`. The tested trials remain available.

## `zin init`

Prints a conformance test skeleton with one entry per action, for:

| Framework | Binding |
| --- | --- |
| `pytest`, `unittest` | [Python](../bindings/python.md) |
| `jest`, `vitest`, `node` | [JavaScript](../bindings/javascript.md) (Mocha uses the Jest skeleton) |
| `playwright`, `testing-library` | [Playwright and components](../bindings/playwright.md) |
| `go` | [Go](../bindings/go.md) |
| `rust` | [Rust](../bindings/rust.md) |

```console
$ zin init pytest loan.zin > test_loan.py
```

## `zin report`

A Markdown report: the counts, every proven property, the plan's size, and a Mermaid state diagram.

```console
$ zin report loan.zin
# Library loan

Every reachable state was explored: **15 states**, **26 transitions**, 0 terminal.

## Proven properties

- `always holder is nothing implies renewals is 0`
- `always holder is nothing or holder not in waiting`
- `can reach renewals is 2`
- `whenever waiting is not set {} must reach holder is nothing`

## Conformance plan

`zin plan` derives 4 tests, 52 accepted steps, 64 rejected steps (cover: transitions) that together exercise every transition and every refusal.
...
```

## `zin diagram`

A Mermaid state diagram of the reachable graph, or, with a scenario's name, its sequence diagram:

```console
$ zin diagram loan.zin "A reservation blocks renewal"
sequenceDiagram
    participant Client
    participant System as Library loan
    Note over System: holder=nothing, renewals=0, waiting=[]
    Client->>System: borrow(ana)
    Note over System: holder=ana, renewals=0, waiting=[]
    Client->>System: renew
    Note over System: holder=ana, renewals=1, waiting=[]
    Client->>System: reserve(ben)
    Note over System: holder=ana, renewals=1, waiting=[ben]
    Client-xSystem: renew (rejected)
    Note right of System: expect renewals is 1
```

GitHub renders Mermaid in Markdown, so `zin report spec.zin > SPEC.md` is a readable page.

## `zin explain`

Without a code, lists every diagnostic code. With one, prints what it means, a specification that gets
it, the exact output and the fix. The same pages are under [diagnostic codes](../errors/README.md).

```console
$ zin explain
spec                          The specification cannot be read: a syntax error or a rule of the language it breaks.
usage                         The command line or a file it names cannot be used.
model.fault                   Some reachable step leaves a declared range, divides by zero or reads a value that is not there.
violation                     A property does not hold; the counterexample shows how.
limit                         Exploration stopped at a limit before it could decide.
...
```

## Environment

| Variable | Read by | |
| --- | --- | --- |
| `ZIN_BIN` | the Python, JavaScript and Go bindings | path of the `zin` binary to run `zin plan` with; otherwise `zin` on `PATH` |

## Limits

Exploration stops with an error, never a partial answer, at the declared state limit
(`explore at most N states`, default 1,000,000) or at 20 million transitions. A specification may have
at most 100,000 distinct calls (action × arguments) and 4,096 scalar slots; nesting depth is limited
to 64; `include` allows 1,024 files, 64 levels deep, 4 MiB in total.
