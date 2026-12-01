# `component.field_conflict`

A component declares the same state field twice.

Components can reuse a field name. Within a component each field needs a distinct name.

## Example

```zin
system "Room"
component Lamp
  state
    on: boolean initially true
    on: boolean initially false
```

```text
spec: line 5: on is already a state field of Lamp (first declared on line 4)
  = see: zin explain component.field_conflict
```

## Fix

Give the second field its own name.

```zin
system "Room"
component Lamp
  state
    on: boolean initially true
    muted: boolean initially false
```
