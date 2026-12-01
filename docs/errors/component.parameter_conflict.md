# `component.parameter_conflict`

A handler binds a parameter outside its shared signature.

Each participant chooses which of the declared parameters to bind.

## Example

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
  on send(amount)
    got becomes amount
```

```text
spec: line 11: unknown shared parameter amount (first declared on line 2)
  = see: zin explain component.parameter_conflict
```

## Fix

Bind the parameter declared in the share.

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
