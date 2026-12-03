# `actor.unknown`

A property names an actor that takes no action.

An `<actors> alone` property restricts the check to the steps of the named
actors, and `by <actor>` on an action says who takes it. An actor that no
action names is usually a typo; checked as written, the property would
consider no step at all.

## Example

```zin
system "Assistant"
state
  sent: boolean initially false
action send by agent
  sent becomes true
action undo by human
  sent becomes false
agnet alone can reach sent
```

```text
spec: line 8: no action is taken by agnet; mark actions with 'by agnet'
  hint: did you mean `agent`?
    8 | agent alone can reach sent
      | ^^^^^
  = see: zin explain actor.unknown
```

## Fix

Name an actor that takes an action.

```zin
system "Assistant"
state
  sent: boolean initially false
action send by agent
  sent becomes true
action undo by human
  sent becomes false
agent alone can reach sent
```
