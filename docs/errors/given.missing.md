# `given.missing`

A given constant has a type and no value, or a value and no type.

`given name: Type` says the specification reads a constant. Its value comes
from `given name is value`, on the same line, elsewhere in the file or in an
included file of data. Both halves are needed before a rule can read the
name: the type says what the rules may do with it, and the value is what the
check is about. A value is read only once its type is declared, and it may
read only the givens whose values are written above it.

## Example

```zin
system "Door"
type Role is one of guest, staff, admin
given may_open: set of Role
state
  open: boolean initially false
action push(who: Role)
  only when who in may_open
  open becomes true
```

```text
spec: line 3: may_open is given no value; write 'given may_open is <value>' here or in an included file
  = see: zin explain given.missing
```

## Fix

Give the value, here or in the data file the specification includes.

```zin
system "Door"
type Role is one of guest, staff, admin
given may_open: set of Role
given may_open is set {staff, admin}
state
  open: boolean initially false
action push(who: Role)
  only when who in may_open
  open becomes true
```
