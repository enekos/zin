# `violation`

A property does not hold; the counterexample shows how.

`always` and `never` fail in a reachable state, `can reach` in none, `from any state can reach` from a state with no way back, and `must reach` on a run that
avoids its condition forever (the counterexample then ends with `then
forever:`). Either the specification allows something it should not, or the
property asks too much. Decide which, then add the missing `only when` or
correct the property.

## Example

```zin
system "Account"
state
  balance: 0..3 initially 0
  closed: boolean initially false
always closed implies balance is 0
action deposit
  only when not closed and balance < 3
  balance becomes balance + 1
action close
  closed becomes true
```

```text
violation: line 5: 'always closed implies balance is 0' is violated
counterexample:
  start: balance=0, closed=false
  1. deposit  ->  balance=1
  2. close  ->  closed=true
```

## Fix

Close only an empty account.

```zin
system "Account"
state
  balance: 0..3 initially 0
  closed: boolean initially false
always closed implies balance is 0
action deposit
  only when not closed and balance < 3
  balance becomes balance + 1
action close
  only when balance is 0
  closed becomes true
```
