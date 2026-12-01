---
title: Composition and includes
parent: Language
nav_order: 6
---

# Composition

Use one `system` for the contract and a `component` for each owner of state. Declare the participants and argument order of a synchronized action with `share`. A participant binds the arguments it uses in an `on` clause. Each participant must have exactly one handler. Local actions interleave independently, including same-named actions in different components.

```zin
system "Signal"
share send(value: boolean) between Sender and Receiver

component Sender
  state
    active: boolean initially false
  on send(value)
    active becomes value

component Receiver
  state
    active: boolean initially false
  on send(value)
    active becomes value

always Sender.active is Receiver.active
```

Every participating guard must hold and every participant's updates commit together. The strongest participating fairness assumption applies to the shared call. Component actions can read and write their own state. A whole-system rule can use qualified fields and a scenario can invoke a qualified local action. Whole-system plans qualify colliding local names. Unambiguous adapter keys retain their short names.

## Testing one component

`zin plan examples/request-reply.zin --component Client --out client.plan.json` checks the whole system, then derives tests for the client's interface. Other components serve as its environment. Their private guards do not restrict the isolated client. Only local arguments and fields appear at the adapter boundary.

## Source files

Start a file with `include "parts/client.zin"` directives. Include paths are relative to the including file and stay inside the entry directory. Each included file contributes its declarations once. Participating components can live in separate files. Cycles are errors and every contributing source participates in the plan fingerprint. Use `parse_file` in Rust to resolve includes.
