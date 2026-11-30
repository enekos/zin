---
title: Expressions
parent: Language
nav_order: 3
---

# Expressions

Read paths from left to right. `orders[c].status` selects a map entry and then a record member. `paid_on[c][tue]` takes two keys. Collection operations have parentheses, as in `queue.first()`. A bare name can denote a state field, a parameter, a bound variable, a named condition, or an enum literal.

## Operators and precedence

In increasing binding order, the operators are implication (`implies`), `or`, `and`, `not`, comparisons, addition and subtraction, multiplication and division, unary minus, and postfix selection. Implication associates to the right. Comparisons do not chain. Use `is`, `is not`, `<`, `<=`, `>`, and `>=`. Membership is `x in collection` or `x not in collection`. Integer division truncates toward zero.

`if P then X else Y` evaluates exactly one branch. `and`, `or`, and `implies` short-circuit from left to right. Ordering matters when a later expression could read an absent value or perform invalid arithmetic. A reachable fault produces a trace.

## Quantifiers

```zin
always every c in Customer satisfies (
  orders[c].status is draft or orders[c].items > 0
)
can reach some c in Customer satisfies (orders[c].status is shipped)
always count(w in Worker where phase[w] is critical) <= 1
```

A domain is a named scalar type, a set field, or a list field. The variable is local to the parenthesized predicate. `some` stops at its first witness and `every` at its first counterexample. `count` visits the entire domain.

## Named conditions

```zin
define settled as draft is saved and status is idle
from any state can reach settled
```

Definitions are pure boolean conditions. They can refer to other definitions and can be declared after their uses. The checker rejects cycles and type-checks unused definitions. An action parameter cannot capture a name inside a definition. Definitions add no state slots or adapter fields.

## Defaults with `or else`

A missing optional, an absent case member, or an empty-list read can supply a default. Write `(lease.left or else 0) + 1` when adding to the result, or `lease.left or else (limit - 1)` for a computed default. The checker evaluates the default only when needed. Arithmetic overflow, division by zero, and invalid map keys remain model faults.
