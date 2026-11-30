# `type.mismatch`

A value of one type where another is needed.

Integers, booleans and each enumeration are distinct types, and the checker
rejects mixing them before anything runs, even in an action that is never
enabled. Conditions need booleans; arithmetic and ordering need integers;
`is` compares values of the same type.

## Example

```zin
system "Counter"
state
  count: 0..3 initially 0
  done: boolean initially false
action finish
  only when count
  done becomes true
```

```text
spec: line 6: 'count' must be true or false, but it is a number
  = see: zin explain type.mismatch
```

## Fix

Say which integers enable the action.

```zin
system "Counter"
state
  count: 0..3 initially 0
  done: boolean initially false
action finish
  only when count > 0
  done becomes true
```
