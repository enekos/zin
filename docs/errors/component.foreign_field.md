# `component.foreign_field`

An action or initializer accesses another component’s state.

A shared call lets each participant update its own fields in the same step.

## Example

```zin
system "Messages"
share send(n: 0..3) between Sender and Receiver
component Sender
  state
    last: 0..3 initially 0
  on send(n)
    last becomes Receiver.got
component Receiver
  state
    got: 0..3 initially 0
  on send(n)
    got becomes n
```

```text
spec: line 7: Sender cannot access Receiver.got
  = see: zin explain component.foreign_field
```

## Fix

Use the call argument to update each component.

```zin
system "Messages"
share send(n: 0..3) between Sender and Receiver
component Sender
  state
    last: 0..3 initially 0
  on send(n)
    last becomes n
component Receiver
  state
    got: 0..3 initially 0
  on send(n)
    got becomes n
```
