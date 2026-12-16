---
title: Types
parent: Language
nav_order: 1
---

# Types

Every type has finitely many values. Pick bounds that distinguish the behaviors you care about. A larger bound can multiply the number of states to explore and replay.

| Value | Declaration |
| --- | --- |
| Integer, including both endpoints | `0..20`, `-2..2` |
| Boolean | `boolean` |
| Enumeration | `one of draft, paid, shipped` |
| Named type | `type Customer is one of ann, ben` |
| Map | `map from Customer to Order` |
| Record | `type Order is a record` followed by indented fields |
| Optional | `Order or nothing` |
| Set | `set of Customer` |
| Bounded ordered list | `list of at most 3 Order` |
| Enumeration with payloads | `type Job is one of` followed by indented cases |

## Records

```zin
type Order is a record
  status: one of draft, paid, shipped
  items: 0..2
```

Read and update the same path, such as `orders[c].items`. Construct a whole record with `{status: draft, items: 0}`. Members may appear in any order. Nested records can also be declared inline as `record(status: Stage, items: 0..2)`.

## Maps

Keys range over a named finite scalar type. Every key has a value. Values can themselves be maps, records or other compound types. Use brackets for each key, as in `paid_on[c][day]`. Initialize all keys with `map {each: false}`, name every entry explicitly, or override a default with individual keys, as in `map {each: false, tue: true}`. A quoted key `"each"` names the literal enum value.

In an action, `orders[each].status becomes draft` updates the member for every key. A specific entry can refine a bulk update. A bulk path may use `each` once, with constant keys elsewhere on that path. Other overlapping writes are errors.

## Enumerations with members

```zin
type Job is one of
  queued
  running(attempt: 1..3)
  succeeded
  failed(reason: one of crashed, timed_out)
```

`job matches running` checks the case. `job is running(attempt: 2)` compares the whole value. `job.attempt` reads the payload and faults in a case without it. Set the entire value with `job becomes running(attempt: 2)`. Plain enum values can be quoted to distinguish a literal from a keyword or a name in scope.

## Optional values

`Worker or nothing` holds a worker or the absent value. Compare an optional with `nothing` or with a present value. Assign a whole optional record. A member read on an absent record faults. Guard the read, or supply a lazy fallback such as `(lease.left or else 0) + 1`.

## Sets

`set {}` and `set {ann, ben}` are set literals. Use `w in inside`, `w not in inside`, and `inside.size()`. The pure operations `add(w)`, `remove(w)`, `union(others)`, and `difference(others)` return the resulting set. For example, `inside becomes inside.add(w)` records the update. Conformance observations may list set members in any order.

## Lists

`[]` and `[ping, pong]` preserve order and duplicates. `append(m)` places one item at the end. `remove(m)` removes the first equal item, and `remove_all(m)` every one. `first()`, `last()`, and `rest()` require a nonempty list. `size()` counts items. Appending to a full list faults. Each operation returns a value, so `order.remove_all(k).append(k)` moves a key to the end.

## Interchangeable values

```zin
interchangeable type Worker is one of ann, ben, cid
```

The checker can explore representatives under renaming. Initializers, properties, and actions must treat these values alike. Scenarios can use concrete names. Any overlapping enumeration contains either all interchangeable values of the type or none. The combined limit is eight interchangeable values.

Plans and traces use concrete states. Fair liveness or potentially faulting short-circuit quantification over interchangeable values can require full exploration. `zin check --symmetry off` selects it explicitly.
