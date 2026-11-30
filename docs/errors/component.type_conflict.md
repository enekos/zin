# `component.type_conflict`

Components declare the same type name with different definitions.

A type shared across the system must have the same definition everywhere.

## Example

```zin
system "Market"
type item is one of apple, pear
component Shop
  type item is one of apple, plum
  state
    featured: item initially pear
```

```text
spec: line 4: Shop declares type item differently; components that share a type must declare it the same way (first declared on line 2)
  = see: zin explain component.type_conflict
```

## Fix

Declare the shared type once at the system level.

```zin
system "Market"
type item is one of apple, pear
component Shop
  state
    featured: item initially pear
```
