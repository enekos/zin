// The guard keeps a live agent harness inside its specification.
import { test } from "node:test";
import assert from "node:assert/strict";
import { guard, GuardRefusal, GuardError } from "../guard.js";

const APPROVALS = new URL("../../../examples/agents/approvals.zin", import.meta.url);

function harness(options = {}) {
  const ran = [];
  const divergences = [];
  const g = guard(APPROVALS, { onDivergence: (d) => divergences.push(d), ...options });
  const tools = g.wrap({
    read: () => ran.push("read"),
    propose: (args) => ran.push(`propose ${JSON.stringify(args)}`),
    approve: () => ran.push("approve"),
    auto_run: () => ran.push("auto_run"),
    run: async () => {
      ran.push("run");
      return "sent";
    },
  });
  return { g, tools, ran, divergences };
}

test("offers the model only the tools the specification allows now", () => {
  const { g, tools } = harness();
  assert.deepEqual(g.tools("agent"), ["read", "propose", "finish"]);
  tools.propose({ r: "high", out: true });
  assert.deepEqual(g.tools("agent"), ["read"]);
  assert.deepEqual(g.tools("human"), ["approve", "deny"]);
});

test("enforce: a refused call throws before it runs", async () => {
  const { g, tools, ran } = harness();
  tools.propose({ r: "high", out: true });
  assert.throws(() => tools.auto_run(), (error) => {
    assert.ok(error instanceof GuardRefusal);
    assert.equal(error.action, "auto_run");
    assert.match(error.message, /^the specification refuses auto_run in state .*proposal=pending/);
    return true;
  });
  assert.equal(await tools.run().catch((error) => error.name), "GuardRefusal");
  tools.approve();
  assert.equal(await tools.run(), "sent");
  assert.deepEqual(ran, ['propose {"r":"high","out":true}', "approve", "run"]);
  assert.equal(g.state.ran, true);
});

test("shadow: everything runs and each step outside the specification is reported", async () => {
  const { g, tools, ran, divergences } = harness({ mode: "shadow" });
  tools.propose({ r: "high", out: true });
  tools.auto_run();
  assert.deepEqual(ran, ['propose {"r":"high","out":true}', "auto_run"]);
  assert.deepEqual(
    divergences.map((d) => d.kind),
    ["refusal", "outcome"],
  );
  assert.match(divergences[1].message, /the implementation accepted auto_run, but the specification rejects it/);
  assert.equal(g.state.proposal, "pending");
});

test("classify maps live tool calls onto the specification's finite arguments", () => {
  const risky = new Set(["set_salary", "send_email"]);
  const g = guard(APPROVALS, {
    classify: (action, args) =>
      action === "propose" ? { r: risky.has(args.tool) ? "high" : "low", out: args.tool === "send_email" } : args,
  });
  g.run("propose", { tool: "send_email", to: "someone@example.com" }, () => {});
  assert.equal(g.state.risk, "high");
  assert.equal(g.state.egress, true);
});

test("an error the code throws counts as its refusal", () => {
  const { g, divergences } = harness();
  assert.throws(() => g.run("propose", { r: "low", out: false }, () => {
    throw new Error("rate limited");
  }), /rate limited/);
  assert.equal(divergences.length, 1);
  assert.match(divergences[0].message, /the implementation rejected propose\(low, false\), but the specification allows it/);
});

test("actions the specification does not model are refused in enforce mode unless passed", () => {
  const strict = guard(APPROVALS);
  assert.deepEqual(strict.allows("delete_everything"), {
    allowed: false,
    reason: "delete_everything is not an action of Agent tool approvals",
  });
  const lenient = guard(APPROVALS, { unmodeled: "pass" });
  assert.equal(lenient.run("delete_everything", {}, () => "done"), "done");
});

test("reset starts a new turn and confirm compares reported state", () => {
  const { g, tools, divergences } = harness();
  tools.read({ source: "untrusted" });
  assert.equal(g.state.tainted, true);
  assert.equal(g.confirm({ tainted: false }).kind, "state");
  g.reset();
  assert.equal(g.state.tainted, false);
  assert.equal(divergences.length, 1);
});

test("specifications load from source or from files with includes", () => {
  const files = {
    "agent.zin": 'include "parts/lamp.zin"\nsystem "Room"\nalways Light.on or not Light.on\n',
    "parts/lamp.zin": "component Light\n  state\n    on: boolean initially false\n  action flip by agent\n    on becomes not on\n",
  };
  assert.deepEqual(guard({ entry: "agent.zin", files }).tools("agent"), ["flip"]);
  const source = 'system "Tiny"\nstate\n  on: boolean initially false\naction flip by agent\n  on becomes not on\n';
  assert.equal(guard({ source }).system, "Tiny");
});

test("malformed calls are errors, not verdicts", () => {
  const g = guard(APPROVALS);
  assert.throws(() => g.allows("propose", { r: "medium", out: false }), GuardError);
  assert.throws(() => guard({ source: "system \"Broken\"\nstate\n  x: 0..1 initially 2\n" }), GuardError);
});

test("an 'or more' counter keeps counting past the top the check explored", () => {
  const source = [
    'system "Counter"',
    "state",
    "  steps: 0..2 or more initially 0",
    "action step by agent",
    "  steps becomes steps + 1",
    "",
  ].join("\n");
  const g = guard({ source });
  const tools = g.wrap({ step: () => "ok" });
  for (let i = 0; i < 5; i += 1) tools.step();
  assert.equal(g.state.steps, 5);
});

// The plan-backed guard answers exactly as the WebAssembly monitor does.
test("a guard from a plan agrees with the specification's monitor, call by call", () => {
  if (!process.env.ZIN_BIN) return; // deriving the plan needs the zin binary
  const fromSpec = guard(APPROVALS, { onDivergence: () => {} });
  const fromPlan = guard({ plan: APPROVALS }, { onDivergence: () => {} });
  assert.equal(fromPlan.system, fromSpec.system);
  assert.deepEqual([...fromPlan.actions.keys()], [...fromSpec.actions.keys()]);
  let seed = 7;
  const random = (bound) => {
    seed = (seed * 1103515245 + 12345) % 2 ** 31;
    return seed % bound;
  };
  const values = { r: ["low", "high"], out: [true, false], source: ["trusted", "untrusted"] };
  for (let step = 0; step < 400; step += 1) {
    for (const actor of [undefined, "agent", "human", "harness", "operator"]) {
      assert.deepEqual(fromPlan.allowed(actor), fromSpec.allowed(actor), `step ${step}, ${actor}`);
    }
    assert.deepEqual(fromPlan.state, fromSpec.state);
    const action = [...fromSpec.actions.values()][random(fromSpec.actions.size)];
    const args = Object.fromEntries(action.params.map((param) => [param, values[param][random(2)]]));
    assert.deepEqual(fromPlan.allows(action.name, args), fromSpec.allows(action.name, args));
    const accepted = random(5) !== 0 ? fromSpec.allows(action.name, args).allowed : random(2) === 0;
    assert.deepEqual(fromPlan.record(action.name, args, accepted), fromSpec.record(action.name, args, accepted));
    if (random(40) === 0) {
      fromSpec.reset();
      fromPlan.reset();
    }
  }
});

test("a guard from a plan needs one that covers transitions", () => {
  const plan = { zin: "plan/1", cover: "states", system: "S", actions: [], calls: [], states: [{}], tests: [], fields: [] };
  assert.throws(() => guard({ plan }), (error) => error instanceof GuardError && /covers transitions/.test(error.message));
});
