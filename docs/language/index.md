---
title: Language
nav_order: 3
has_children: true
---

# The Zin language
{: .no_toc }

A Zin specification describes a system as a finite set of **states** and the
**calls** that move between them. The checker visits every reachable state,
proves your properties over all of them, and hands the result to the test
runners as a plan.

This section is the long-form guide: why each construct exists, a complete
example of each, the real `zin` output, and the mistakes you will make. The
[executable language cases](../language-cases.md) pair each rule with a
passing specification and a one-line change that breaks it.

## Contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

## A first look

```zin
system "Bank account"

state
  balance: 0..20 initially 0
  status: one of open, closed initially open

always
  status is closed implies balance is 0

action deposit(amount: 1..5)
  only when status is open
  only when balance + amount <= 20
  balance becomes balance + amount

action close
  only when status is open
  only when balance is 0
  status becomes closed
```

Read it aloud and it says what it means. That is the design goal: a
specification should be reviewable by someone who has never seen Zin.

## File anatomy

A source file declares one system. It may include files that declare its components, or files of [data](given.md) that hold types and given values. A component owns its state and handles its part of each shared call.

The pages below cover each declaration in turn; [diagnostics](diagnostics.md#limits) lists the exploration limits.
