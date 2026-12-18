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
