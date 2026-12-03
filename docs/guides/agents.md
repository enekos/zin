---
title: Verifying agents
parent: Guides
nav_order: 4
---

# Verifying agents
{: .no_toc }

A language model inside a harness is an adversary you cannot model: it may call any tool, with any
argument, in any order. Zin does not try to predict it. It proves that the harness around it keeps
its rules **whatever the model does**, tests that the harness's code is the harness the proof was
about, and guards the live process so a run cannot leave the specification.
{: .fs-5 .fw-300 }

1. TOC
{:toc}

## Three layers

| Layer | Claim | Tool |
| --- | --- | --- |
| Model | The harness's rules meet their goals for every sequence of tool calls | `zin check` |
| Code | The real harness accepts and refuses exactly what the specification does | `zin plan` and a binding, with a scripted model |
| Runtime | Live runs stay inside the specification, or are stopped before they leave it | `zin-verify/guard`, `zin trace` |

None of this says the model makes *good* choices. That is what evaluations are for. Zin bounds what a
bad choice can do.

## Write the harness, not the model

Give every action an actor. The model's actions are unguarded except by the harness's own rules, so
the checker explores every order the model could choose. Abstract arguments into the classes your
rules care about: a risk level, whether a call sends data out, whether content is trusted.

```zin
action propose(r: Risk, out: boolean) by agent
  only when agent is running and proposal is none and steps < 3
  proposal becomes pending
  risk becomes r
  egress becomes out

action approve by human
  only when agent is running and proposal is pending
  proposal becomes approved

action run by harness
  only when agent is running and proposal is approved
  proposal becomes none
  ran becomes true
```

Then say what must hold:

```zin
# Without a person, nothing risky or outbound ever runs.
agent and harness alone can never cause ran and (risk is high or egress)

# The operator can always stop the agent, whatever it is doing.
from any state operator alone can reach agent is stopped and proposal is none

# The model can always end its turn on its own.
from any state agent and harness alone can reach agent is stopped
```

Rules about what may happen at a step are clearest as steps:

```zin
# Bulk approval never runs a high-risk call, and a stopped agent does nothing.
never take run when risk is high and via is bulk
agent can never act when agent is stopped
```

## Promise what each actor does, not which action

Liveness needs fairness: without it, a person may never answer and a model may never return. Promise
it per actor:

```zin
assume human eventually acts if they can act all along
assume agent eventually acts if they can act all along
```

The person answers with approve or deny, and the model returns some decision; neither is pinned to
one action, so the check covers every answer they could give.

## Bound the check, not the agent

Budgets in a specification keep the check finite; the live harness may have none, or a larger one.
`or more` keeps the two apart: the check explores counts up to the top, and the guard lets a long
turn keep going.

```zin
state
  steps: 0..3 or more initially 0
```

Write `only when steps < 3` instead when the harness really stops at three.

## Record what you find

Writing the specification of a harness that already runs usually finds holes. Keep each as a
`known violation:` until it is fixed: the check stays green, prints the run that breaks the property,
and fails when the fix lands, which is the cue to drop the prefix and keep the property proven.

```zin
known violation: never take approve_all when tainted and pending[egress] > 0
```

[`examples/agents/approvals.zin`](https://github.com/enekos/zin/blob/main/examples/agents/approvals.zin)
is the whole harness: approvals, bulk approval that never covers high-risk calls, a step budget,
expiry, a kill switch, and the lethal trifecta (untrusted content in the context withdraws consent to
send data out). [`examples/agents/handoff.zin`](https://github.com/enekos/zin/blob/main/examples/agents/handoff.zin)
composes an orchestrator with a subagent that never holds more than its parent.

## Test the harness's code

The plan replays against the real harness with a scripted model: the adapter calls the harness
directly where the model would have chosen a tool. Every transition and every refusal is exercised,
including the calls a well-behaved model never makes. Use a binding as for any other system; see
[Conformance](../conformance.md).

## Guard the live process

`zin-verify/guard` runs the specification's monitor inside the process, compiled to WebAssembly.

```js
import { guard } from "zin-verify/guard";

const policy = guard(new URL("./approvals.zin", import.meta.url), {
  mode: "enforce", // or "shadow": run everything, report what diverges
  classify: (action, args) =>
    action === "propose" ? { r: riskOf(args.tool), out: sendsOut(args.tool) } : args,
});

const tools = policy.wrap({ propose, approve, run, read }); // each call is checked, then recorded
const offered = policy.tools("agent"); // the tools the model may use this turn
```

- **Enforce** refuses a call the specification refuses before it runs: `GuardRefusal`, or a rejected
  promise for an async tool. Actions the specification does not model are refused too, unless
  `unmodeled: "pass"`.
- **Shadow** runs everything and calls `onDivergence` for a refused call that ran, an outcome that
  differs, or a reported state (`confirm`) that differs. Start here on a live system.
- **`classify`** is the abstraction: the one place live arguments become the specification's finite
  ones. Share it between the conformance adapter and the guard so both are tested against the same
  mapping.
- **`tools(actor)`** masks the tool list. A model that is never offered a tool cannot be talked into
  calling it.
- **`reset()`** starts a new turn; `allows`, `record` and `state` serve harnesses that drive the calls
  themselves.

The module is built from `bindings/wasm` (`bindings/wasm/build.sh`) and ships in the npm package. In
a browser, pass the bytes as `{ wasm }` and the specification as `{ source }` or
`{ entry, files }`.

### Without WebAssembly

A conformance plan derived to cover transitions (the default) records what every call does in every
state the check explored, so it can stand in for the specification:

```js
const policy = guard({ plan: new URL("./approvals.plan.json", import.meta.url) });
```

`{ plan }` takes the parsed plan, a path to one, or a specification path, which is planned with the
`zin` binary. A `.json` path works directly. The answers are the monitor's, call for call, but a plan
has nothing to say past the top of an `or more` range, where the check stopped: the guard throws
there. Use the specification for counters that outgrow the check.

## Check recorded runs

Agent telemetry becomes a trace: one event per tool call or decision, with the actor that took it.

```json
{"action":"propose","actor":"agent","args":{"r":"high","out":true}}
{"action":"approve","actor":"human"}
{"action":"run","actor":"harness"}
```

`zin trace` fails on a step the specification refuses, and on an event whose actor is not the
action's. See [Checking recorded executions](traces.md).
