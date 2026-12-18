---
title: Checking safety certificates
parent: Guides
nav_order: 8
---

# Checking safety certificates

A reviewer can check every ordinary `always` and `never` claim of a scalar model
without running graph search. The author supplies the specification and a finite
set of states called a *cover*. Use a fresh path for each certificate.

```sh
zin check examples/editor.zin --certificate editor.proof
zin verify examples/editor.zin editor.proof
```

The first command performs the full check, including scenarios and progress.
It disables symmetry, collects the reachable states and checks the certificate
before publishing it. The second command reads the source again. In the editor
it checks one state invariant on 36 states and tries 180 calls. It says nothing
about how long a save can stay pending. For that, use
[the fairness audit](audit-and-observe.md#which-fairness-promises-does-a-property-need).

## What convinces the reviewer?

1. The cover contains the initial state.
2. All rows have the declared types and satisfy every ordinary state invariant.
3. For each row and each action, try every combination of parameter values. When
   the guards permit a call, evaluate all updates against the old state. Its
   successor must also be in the cover. An evaluation fault fails the check.

By induction on the number of steps, every reachable state belongs to this
set. Extra unreachable rows are harmless if they meet the same obligations.
The certificate establishes safety even when the invariants alone would be
too weak to prove their own preservation.

## Scope and trust

The checker shares Zin's source loader, parser, static checks and value types.
It discards the compiled model and uses a separate scalar evaluator, separate
parameter enumeration and the supplied set. It uses no graph edges or verdicts
from the producer. The [Lean lemma](https://github.com/enekos/zin/blob/main/tests/oracles/Cover.lean)
proves the induction argument. Correctness of the Rust translation and evaluator
still depends on implementation and tests.

Use a single system with integer ranges, Booleans or plain enumerations, including
named scalar types. Guards, definitions and simultaneous updates can use scalar
expressions, conditionals and checked integer arithmetic. Compound types,
quantifiers and composed systems are unsupported. At least one ordinary
`always` or `never` claim is required. Known violations, step restrictions,
reachability, termination, progress, scenarios and implementation conformance
are outside the certificate.

## Portable format and limits

`safety/1` uses UTF-8 JSON Lines with LF after every line. The compact header
contains `zin`, the combined source `fingerprint`, `fields` in declaration order,
`invariants` in source order and the `states` count. The fingerprint detects
stale inputs, including changes to includes. It provides no authentication.
Even a matching header requires checking every obligation against the source.

Each subsequent line is a compact array of integer, Boolean or string values
in field order. Rows are distinct and in ascending lexicographic value order
(numeric integers, false before true and lexical symbol names). The reader
rejects noncanonical encoding, extra rows and unknown versions.

A file may contain at most 16 MiB, 64 KiB per row, 100,000 rows and 500,000
cells. The model's state limit also applies. Checking allows at most 20 million
call attempts and 100 million expression evaluations. The scalar translation
allows 100,000 expression nodes and a nesting depth of 64. Exceeding a limit
exits 2. A larger state space may be better served by an inductive argument.

A file contains model state and invariant text. Treat it as sensitive whenever
the underlying specification is sensitive.

## Rechecking a change

Suppose the account starts refusing deposits that would bring the balance to 20.
The new guard preserves all three ordinary invariants. It also breaks a scenario
that deposits the last unit. This is a useful way to see the boundary of the proof.

```sh
zin check examples/account.zin --certificate base.proof
sed 's/balance + amount <= 20/balance + amount <= 19/' examples/account.zin > revised.zin
zin verify examples/account.zin base.proof --against revised.zin --out revised.proof
zin verify revised.zin revised.proof
zin check revised.zin
```

The last command intentionally exits 1 on the scenario “The balance is capped”.
Keep `zin check` in CI for the full model. The two `verify` commands establish
safety for the revised source. The second can run on a different machine with
just `revised.zin` and `revised.proof`.

| Work | Calls evaluated | Call checks reused |
| --- | ---: | ---: |
| Check the supplied baseline | 264 | 0 |
| Check the revision against that baseline | 110 | 154 |
| Check the new certificate on its own | 264 | 0 |

The baseline is checked once per invocation. Use repeated `--against` arguments
for several candidates to amortize that cost. Comparing a single revision can
cost more than checking one existing certificate on its own. Reuse avoids a new
graph search and only repeats the obligations that changed.

1. Field names, order and resolved types must still match. Every revision must
   admit the same state set under its limits and contain its initial state in it.
2. Compare each invariant and action with the one in its original position.
   Compare the actual expressions after expanding definitions and resolving field
   and parameter references. For actions, include the name, parameter domains,
   guards, assignments and target fields. Moving an item may cause extra work.
3. Recheck changed and new claims on every row. Try every argument tuple of
   every changed and new action. Unchanged obligations are valid because the set
   of states, domains and expressions they depend on are identical. Reused work
   still counts toward standalone verification limits.
4. Only the revision's own ordinary invariants are certified. Review the list
   for removed or weakened requirements. No persistent cache is trusted.

A rejected cover can include old states that are now unreachable. Try a full
`zin check` and a fresh certificate before treating the rejection as a model bug.

## Proofs over mathematical integers

The [transfer example](https://github.com/enekos/zin/blob/main/examples/proofs/transfer.zin)
moves funds between two balances. Zin checks the finite version with transfers of
one to four units. Lean can also check conservation for **any** integer amount
meeting the guards, starting from any nonnegative balances with the stated total.

With a trusted `lean` executable on PATH (CI uses Lean 4.36.0 and its standard library),
run both checks. The last two commands produce a source file and recheck it separately.

```sh
zin check examples/proofs/transfer.zin
zin prove examples/proofs/transfer.zin --backend lean
zin prove examples/proofs/transfer.zin --backend lean --format lean > Transfer.lean
lean -DwarningAsError=true Transfer.lean
```

Read the generated `Invariant` and `Run` definitions. The fields `x0`, `x1`, `x2`
are the left balance, right balance and total. `step0` models send, `step1` models
refund, and `p0` is the amount. Names are assigned by declaration order. The
`preserves` theorem covers any finite run from an invariant state. `safety` also
checks the specified initial state. The proof uses induction and Lean's `omega`
tactic. Zin's translation of the model into those definitions remains trusted.

### Why run both checks?

- Remove the sign guards. The bounded check still passes because the declared
  parameter range excludes negative amounts. In the unbounded interpretation a
  negative transfer can overdraw the destination.
- A counter starting at zero and incrementing forever stays nonnegative over
  mathematical integers. With a declared range of `0..1`, the second increment
  is a model fault. The Lean proof does not check finite ranges or overflow.

The input must pass Zin's static checks, including the finite call-domain limits.
Use integer state fields and parameters, linear arithmetic, comparisons and
logical connectives. Multiplication requires an integer literal on one side.
Division, conditionals, compound values and quantifiers are unsupported. The
backend limits generated source to 256 KiB and runs Lean with a 1 GiB memory
limit and a per-task allocation budget. Solver limits and unsuccessful induction
leave the property unproved. Strengthening the invariant may help.
