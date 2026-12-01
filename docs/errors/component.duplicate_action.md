# `component.duplicate_action`

A component declares the same action twice.

Each private action has one declaration in its component.

## Example

```zin
system "Room"
component Lamp
  state
    on: boolean initially false
  action press
    on becomes not on
  action press
    on becomes false
```

```text
spec: line 7: duplicate action press in Lamp (first declared on line 5)
  = see: zin explain component.duplicate_action
```

## Fix

Combine both behaviors in one action.

```zin
system "Room"
component Lamp
  state
    on: boolean initially false
  action press
    on becomes not on
```
