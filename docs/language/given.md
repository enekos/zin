---
title: Given constants and data files
parent: Language
nav_order: 8
---

# Given constants and data files

Some rules are about data that the specification does not own: the names on an
allow-list, the capabilities a role holds, the routes a gateway exposes. Write
the rules once and say what they are given.

```zin
system "Door"
type Role is one of guest, staff, admin

given may_open: set of Role
given may_open is set {staff, admin}

state
  open: boolean initially false
  last: Role or nothing initially nothing

action push(who: Role)
  only when who in may_open
  open becomes true
  last becomes who

never last is guest
can reach open
```

`given name: Type` declares a constant and `given name is value` gives its
value. `given limit: 0..5 is 3` does both. A given constant reads like a state
field of its type: index a map with `rank[who]`, test a set with `who in
may_open`, call `may_open.size()`, quantify with `every r in may_open
satisfies (...)`. No step can assign it, and it takes no room in the state, so
it adds nothing to the states explored or to what a test adapter observes.

## Rules for a value

- The value is a constant: literals, enum values, and the givens whose values
  are written above it. It reads no state.
- It is checked against the declared type before exploration. A value outside
  the type is [`given.value`](../errors/given.value.md); a value of another
  kind is [`type.mismatch`](../errors/type.mismatch.md); a type with no value
  is [`given.missing`](../errors/given.missing.md).
- One line may give a name's type and one its value. The same type may be
  declared again, for example by two components that read the constant.
- A value nothing asks for is ignored. One file of data can serve several
  specifications.
- A given constant holds a scalar, a set, a map, a record, a list or an
  optional value, like a field.

## A file of data

A file may consist of types and given values alone. Such a file has no
`system` heading, and it is where data extracted from somewhere else belongs:
a script writes it, the specification includes it.

`roles.zin`, generated:

```text
type Role is one of guest, staff, admin
given may_open is set {staff, admin}
```

`door.zin`, written by hand:

```text
include "roles.zin"
system "Door"
given may_open: set of Role
...
```

`zin check door.zin` checks the rules against that data. The data is source
like any included file: it has its own entry in `sources`, a change to it
changes the specification's fingerprint, and a plan, a certificate or a trace
made before the change no longer matches.

To check the same rules against several sets of data, turn the include around.
Each data file names the rules it instantiates and is the file you check:

```text
include "door.zin"
type Role is one of guest, staff, admin
given may_open is set {staff, admin}
```

```console
$ zin check sites/berlin.zin sites/bilbao.zin
```

A counterexample names the data's own values, so a failure reads in the terms
of the system the data came from.

## What a pass means

The check is about the model with this data. Whether the data matches the
system it was taken from is the extractor's claim, and whether the rules match
the code that enforces them is yours. Record the data file's fingerprint
beside the result.

## Limits

- Givens are declared at the top level of a system, not inside an action.
  In a composition, declare them in the system or in a component; every
  component can read them.
- A value cannot read a given whose value is written below it.
- A safety [certificate](../guides/certificates.md) covers scalar givens only,
  as it covers scalar state only.
- An interchangeable type's values cannot be named, so a given constant cannot
  single one out.
