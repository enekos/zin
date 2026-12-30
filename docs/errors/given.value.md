# `given.value`

The value given for a constant is outside its type.

A given constant is checked once, before any state is explored: every part of
its value must lie in the declared type, and computing it must not fault. A
number outside the range is the usual cause when the value is generated from
another system's data. A value of the wrong kind altogether, such as a set
where a number is needed, is reported as `type.mismatch`.

## Example

```zin
system "Retry"
given attempts: 1..3 is 5
state
  tried: 0..3 initially 0
action try
  only when tried < attempts
  tried becomes tried + 1
```

```text
spec: line 2: attempts is given 5, but it must be an integer from 1 to 3
  = see: zin explain given.value
```

## Fix

Give a value of the declared type, or widen the type the rules are written for.

```zin
system "Retry"
given attempts: 1..3 is 3
state
  tried: 0..3 initially 0
action try
  only when tried < attempts
  tried becomes tried + 1
```
