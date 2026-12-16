import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, writeFileSync, appendFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { Divergence, PlanError, Recorder, Rejected, check, fingerprint, loadPlan, runTest, verify } from "../index.js";
import { Account, adapter } from "./bank.js";

const ACCOUNT = new URL("../../../examples/account.zin", import.meta.url);
const BROKEN = new URL("../../../examples/broken/lost-update.zin", import.meta.url);
const ZIN = process.env.ZIN_BIN || "zin";

const diverges = (pattern) => (error) => {
  assert.ok(error instanceof Divergence, String(error));
  assert.match(error.message, pattern);
  return true;
};

test("fingerprint matches the checker", () => {
  assert.equal(loadPlan(ACCOUNT).fingerprint, fingerprint(readFileSync(ACCOUNT)));
  assert.equal(fingerprint(new Uint8Array()), "cbf29ce484222325");
  assert.equal(fingerprint(new TextEncoder().encode("a")), "af63dc4c8601ec8c");
});

test("a correct implementation conforms", async () => {
  const summary = await check(ACCOUNT, adapter());
  assert.equal(summary.transitions, 182);
  await check(ACCOUNT, adapter(null, false));
  await check(ACCOUNT, adapter(), { cover: "states" });
});

test("an off-by-one is caught with or without observe", async () => {
  for (const observable of [true, false]) {
    await assert.rejects(
      check(ACCOUNT, adapter("cap", observable)),
      diverges(/accepted deposit\(\d\), but the specification rejects it[\s\S]*steps taken:/),
    );
  }
});

test("a missing guard is caught", async () => {
  await assert.rejects(check(ACCOUNT, adapter("close")), diverges(/the implementation accepted close/));
});

test("a wrong state is caught by observe", async () => {
  await assert.rejects(
    check(ACCOUNT, adapter("bonus")),
    diverges(/after reopen, balance is 1, but the specification says 0/),
  );
});

test("a deferred generator body never counts as an accepted call", async () => {
  const plan = loadPlan(new URL("../../fixtures/contract/latch.plan.json", import.meta.url));
  const trial = { ...plan.tests[0], steps: plan.tests[0].steps.slice(0, 1) };
  for (const lazy of [function* () { yield 1; }, async function* () { yield 1; }]) {
    const factory = () => ({ actions: { lock: lazy }, rejects: () => true });
    await assert.rejects(runTest(plan, trial, factory), error =>
      error instanceof PlanError && error.message.includes("lock returned a generator"));
  }
});

test("unexpected errors are errors, not rejections", async () => {
  const crashing = () => ({
    ...adapter()(),
    actions: new Proxy({}, { get: () => () => { throw new TypeError("boom"); } }),
  });
  await assert.rejects(check(ACCOUNT, crashing), TypeError);
});

test("returning false and throwing Rejected both reject; maps and teardown work", async () => {
  const plan = {
    zin: "plan/1",
    system: "Lights",
    actions: [{ name: "on", params: [{ name: "room" }] }, { name: "off", params: [{ name: "room" }] }],
    states: [{ lit: { hall: false } }, { lit: { hall: true } }],
    parents: [null, [0, 0]],
    calls: [
      { action: "on", args: ["hall"], text: "on(hall)" },
      { action: "off", args: ["hall"], text: "off(hall)" },
    ],
    tests: [{ name: "tour 1", kind: "tour", steps: [[1, -1], [0, 1], [0, -1], [1, 0]] }],
  };
  let torn = 0;
  const factory = async () => {
    const lit = new Map([["hall", false]]);
    return {
      actions: {
        on: ({ room }) => (lit.get(room) ? false : void lit.set(room, true)),
        off: ({ room }) => {
          if (!lit.get(room)) throw new Rejected();
          lit.set(room, false);
        },
      },
      observe: () => ({ lit }),
      teardown: () => void torn++,
    };
  };
  await runTest(plan, plan.tests[0], factory);
  assert.equal(torn, 1);

  const wrong = async () => ({ ...(await factory()), observe: () => ({ lit: { hall: 0 } }) });
  await assert.rejects(runTest(plan, plan.tests[0], wrong), diverges(/lit is \{hall: 0\}, but the specification says \{hall: false\}/));
});

test("verify registers one test per plan test with any describe/test pair", async () => {
  const registered = [];
  const plan = verify(ACCOUNT, adapter("cap"), {
    describe: (name, body) => { registered.push(name); body(); },
    test: (name, body) => registered.push([name, body]),
  });
  assert.equal(registered[0], "Bank account conforms to account.zin");
  assert.equal(registered.length - 1, plan.tests.length);
  const outcomes = await Promise.allSettled(registered.slice(1).map(([, body]) => body()));
  assert.ok(outcomes.some((outcome) => outcome.status === "rejected"));
  assert.ok(outcomes.some((outcome) => outcome.status === "fulfilled"));
});

test("a committed plan is used without the binary", () => {
  const directory = mkdtempSync(join(tmpdir(), "zin-"));
  const spec = join(directory, "account.zin");
  copyFileSync(ACCOUNT, spec);
  writeFileSync(join(directory, "account.plan.json"), JSON.stringify(loadPlan(ACCOUNT)));
  assert.equal(loadPlan(spec, { bin: "/nonexistent/zin" }).system, "Bank account");

  appendFileSync(spec, "\n# edited\n");
  assert.throws(() => loadPlan(spec, { bin: "/nonexistent/zin" }), /different version[\s\S]*the zin binary was not found/);
  assert.throws(() => loadPlan(spec, { plan: join(directory, "account.plan.json") }), /different version/);
});

test("an invalid specification fails with the checker's message", () => {
  assert.throws(() => loadPlan(BROKEN), (error) => error instanceof PlanError && /counterexample/.test(error.message));
});

test("Recorder output is accepted by zin trace", async () => {
  const directory = mkdtempSync(join(tmpdir(), "zin-"));
  const log = join(directory, "events.jsonl");
  const account = new Account();
  const recorder = new Recorder(log);
  account.deposit(5);
  recorder.event("deposit", { amount: 5 }, { state: { balance: account.balance } });
  recorder.event("close", [], { accepted: false });
  await account.withdraw(5);
  recorder.event("withdraw", [5], { state: { status: account.status } });
  recorder.reset();
  recorder.event("close");
  assert.match(execFileSync(ZIN, ["trace", ACCOUNT.pathname, log], { encoding: "utf8" }), /4 events in 2 run\(s\)/);

  new Recorder(log).event("deposit", [5]);
  const bad = spawnSync(ZIN, ["trace", ACCOUNT.pathname, log], { encoding: "utf8" });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /trace line 6/);
});

test("zin-verify/recorder runs without Node.js and matches its CommonJS twin", async () => {
  // Everything between the header comment and the export line.
  const body = (file) => {
    const source = readFileSync(new URL(file, import.meta.url), "utf8");
    return source.slice(source.indexOf("/** A value that was observed"), source.lastIndexOf("\n", source.length - 2));
  };
  assert.equal(body("../recorder.js"), body("../recorder.cjs"));
  assert.doesNotMatch(readFileSync(new URL("../recorder.js", import.meta.url), "utf8"), /require\(|from "|node:/);

  const { Recorder: Plain } = await import("zin-verify/recorder");
  const recorder = new Plain();
  recorder.event("deposit", { amount: 5 }, { state: { balance: 5, owners: new Map([["a", 1]]) } });
  recorder.event("close", [], { accepted: false });
  recorder.reset();
  assert.equal(recorder.lines.length, 3);
  assert.equal(
    recorder.text(),
    '{"action":"deposit","args":{"amount":5},"outcome":"accepted","state":{"balance":5,"owners":{"a":1}}}\n' +
      '{"action":"close","args":[],"outcome":"rejected"}\n{"reset":true}\n',
  );
  assert.throws(
    () => recorder.event("deposit", [5], { state: { order: Promise.resolve(1) } }),
    /the deposit event got a promise for state\.order; await it/,
  );
  const streamed = [];
  new Plain((line) => streamed.push(line)).event("close");
  assert.equal(streamed.length, 1);
  const kept = new Recorder();
  kept.event("close");
  assert.equal(kept.text(), '{"action":"close","args":[],"outcome":"accepted"}\n');
});

// A light that takes a moment to change, as a rendered interface does.
const LIGHT = {
  zin: "plan/1",
  system: "Light",
  actions: [{ name: "toggle", params: [] }, { name: "smash", params: [] }],
  states: [{ lit: false }, { lit: true }],
  parents: [null, [0, 0]],
  calls: [
    { action: "toggle", args: [], text: "toggle" },
    { action: "smash", args: [], text: "smash" },
  ],
  tests: [{ name: "tour 1", kind: "tour", steps: [[0, 1], [1, -1], [0, 0]] }],
};

const slowLight = (delay, extra = {}) => () => {
  let lit = false;
  return {
    actions: {
      toggle: () => void setTimeout(() => { lit = !lit; }, delay),
      smash: () => false,
    },
    observe: () => ({ lit }),
    ...extra,
  };
};

test("observeTimeout waits for an implementation that settles later", async () => {
  await assert.rejects(runTest(LIGHT, LIGHT.tests[0], slowLight(30)), diverges(/after toggle, lit is false/));
  await runTest(LIGHT, LIGHT.tests[0], slowLight(30), { observeTimeout: 2000, observeInterval: 5 });
  await assert.rejects(
    runTest(LIGHT, LIGHT.tests[0], slowLight(10_000), { observeTimeout: 60, observeInterval: 5 }),
    diverges(/lit is false, but the specification says true \(waited 60 ms\)/),
  );
});

test("a malformed observation fails at once instead of waiting", async () => {
  const started = Date.now();
  await assert.rejects(
    runTest(LIGHT, LIGHT.tests[0], slowLight(0, { observe: () => ({ glow: 1 }) }), { observeTimeout: 5000 }),
    diverges(/'glow', which is not a state field/),
  );
  assert.ok(Date.now() - started < 2000);
});

// One model state, observed once before any action.
const observing = (state, observed, fields = []) => {
  const plan = { system: "Shape", fields, actions: [], calls: [], states: [state], parents: [null], tests: [{ name: "t", steps: [] }] };
  return runTest(plan, plan.tests[0], () => ({ actions: {}, observe: () => observed }));
};

test("an observation that is not a settled object of fields fails as an adapter error", async () => {
  await assert.rejects(observing({ order: { items: 2 } }, { order: Promise.resolve({ items: 2 }) }), diverges(/observe\(\) returned a promise for order; await it/));
  await assert.rejects(observing({ order: [1] }, { order: [{ then() {} }] }), diverges(/a promise for order\[0\]; await it/));
  await assert.rejects(observing({ count: 0 }, []), diverges(/must return an object of state fields, not an array/));
  await assert.rejects(observing({ count: 0 }, [0]), diverges(/not an array/));
  for (const field of ["constructor", "toString", "hasOwnProperty"]) {
    await assert.rejects(observing({ count: 0 }, { [field]: 1 }), diverges(new RegExp(`'${field}', which is not a state field`)));
  }
  await assert.rejects(observing({ m: { a: 1 } }, { m: { a: 1, constructor: 1 } }), diverges(/m is \{a: 1, constructor: 1\}/));
});

test("a reported value must be complete; a set never stands in for a list", async () => {
  class Order {
    constructor() {
      this.items = 2;
      this.status = "paid";
    }
  }
  await observing({ order: { status: "paid", items: 2 } }, { order: new Order() });
  await assert.rejects(observing({ order: { status: "paid" } }, { order: new (class {})() }), diverges(/order is \{\}/));
  await observing({ lit: { hall: false, porch: true } }, { lit: new Map([["porch", true], ["hall", false]]) });
  await assert.rejects(observing({ lit: { hall: false, porch: true } }, { lit: new Map([["hall", false]]) }), Divergence);

  const queue = { name: "queue", type: { kind: "list", capacity: 2, element: { kind: "enum", values: ["ann", "ben"] } } };
  await assert.rejects(observing({ queue: ["ann", "ben"] }, { queue: new Set(["ann", "ben"]) }, [queue]), Divergence);
  await observing({ queue: ["ann", "ben"] }, { queue: new Set(["ben", "ann"]) });
  const nested = {
    name: "rows",
    type: { kind: "map", keys: ["a"], value: { kind: "record", members: [{ name: "q", type: queue.type }] } },
  };
  await assert.rejects(observing({ rows: { a: { q: ["ann"] } } }, { rows: { a: { q: new Set(["ann"]) } } }, [nested]), Divergence);
  await observing({ rows: { a: { q: ["ann"] } } }, { rows: { a: { q: ["ann"] } } }, [nested]);
  const held = { name: "held", type: { kind: "optional", value: { kind: "set", values: ["ann", "ben"] } } };
  await observing({ held: ["ann", "ben"] }, { held: new Set(["ben", "ann"]) }, [held]);
});

test("settle runs after every action and step wraps every step", async () => {
  let settled = 0;
  const steps = [];
  const settling = slowLight(20, { settle: () => new Promise((resolve) => setTimeout(() => resolve(void settled++), 40)) });
  await runTest(LIGHT, LIGHT.tests[0], settling, {
    step: async (text, body) => {
      steps.push(text);
      return body();
    },
  });
  assert.equal(settled, 3);
  assert.deepEqual(steps, ["toggle", "reject smash", "toggle"]);
});

test("maxSteps shortens the generated tours", () => {
  const longest = (plan) => Math.max(...plan.tests.map((item) => item.steps.length));
  // A soft target: a tour may run past it by at most the setup to its current state.
  const full = longest(loadPlan(ACCOUNT));
  assert.ok(full >= 200 && full < 240, String(full));
  assert.ok(longest(loadPlan(ACCOUNT, { maxSteps: 40 })) < 60);
  assert.throws(() => loadPlan(ACCOUNT, { maxSteps: 0 }), PlanError);
  assert.throws(() => loadPlan(ACCOUNT, { maxSteps: 40, bin: "/nonexistent/zin" }), /--max-steps 40/);
});

test("refusals() checks a run of refused calls at once and falls back when it declines", async () => {
  const plan = loadPlan(ACCOUNT);
  const batched = [];
  const declined = [];
  const titles = [];
  const options = {
    step: (text, body) => {
      titles.push(text);
      return body();
    },
  };
  for (const planTest of plan.tests) {
    await runTest(plan, planTest, () => ({ ...adapter()(), refusals: async (calls) => (batched.push(calls.length), true) }), options);
    await runTest(plan, planTest, () => ({ ...adapter()(), refusals: async (calls) => (declined.push(calls.length), false) }));
  }
  assert.ok(batched.length > 0 && batched.some((size) => size > 1), "no run of refusals was batched");
  assert.deepEqual(declined, batched);
  assert.ok(titles.some((title) => title.startsWith("reject ") && title.includes(", reject ")));
  await assert.rejects(
    check(ACCOUNT, () => ({ ...adapter("cap")(), refusals: async () => false })),
    diverges(/accepted deposit\(\d\), but the specification rejects it/),
  );
});

test("a failed batch of refusals is located at its first call", async () => {
  const plan = loadPlan(ACCOUNT);
  const planTest = plan.tests.find((candidate) => candidate.steps.some(([, to]) => to < 0));
  const first = planTest.steps.findIndex(([, to]) => to < 0);
  const action = plan.calls[planTest.steps[first][0]].action;
  const located = [];
  const lying = () => {
    const real = adapter()();
    let checked = false;
    return {
      ...real,
      refusals: async () => ((checked = true), true),
      observe: () => (checked ? { ...real.observe(), balance: -1 } : real.observe()),
    };
  };
  await assert.rejects(
    runTest(plan, planTest, lying, {
      location: (name) => ({ file: "account.zin", line: name.length, column: 1, name }),
      step: (text, body, location) => (location && located.push([text, location.name]), body()),
    }),
    diverges(/after checking refusals/),
  );
  assert.ok(located.some(([text, name]) => text.startsWith("reject ") && name === action), JSON.stringify(located));
});

test("the Playwright coverage reporter counts final attempts and names repeated suites", async () => {
  const { coverageModel, coverageRecord } = await import("../coverage.cjs");
  const { default: ZinReporter } = await import("../playwright-reporter.cjs");
  const plan = loadPlan(ACCOUNT);
  const model = coverageModel(plan, "Bank");
  const [first] = plan.tests;
  const record = (attempted, matched) =>
    Buffer.from(JSON.stringify(coverageRecord(model, first, { attempted, matched, fields: new Set(["balance"]) })));
  const result = (status, retry, attempted, matched) => ({
    status, retry, attachments: [{ name: "zin-coverage", body: record(attempted, matched) }],
  });
  const test = (project) => ({ retries: 1, parent: { titlePath: () => ["", project, "a.spec.ts", "Bank", first.name] } });
  const reporter = new ZinReporter();
  reporter.onTestEnd(test("chromium"), result("failed", 0, 1, 0));
  reporter.onTestEnd(test("chromium"), result("passed", 1, first.steps.length, first.steps.length));
  reporter.onTestEnd(test("firefox"), result("passed", 0, 1, 1));
  const lines = [];
  const log = console.log;
  console.log = (line) => lines.push(line);
  try {
    reporter.onEnd();
  } finally {
    console.log = log;
  }
  assert.equal(lines.length, 2, lines.join("\n"));
  assert.match(lines.find((line) => line.includes("chromium")), /, 0 failed/);
  assert.ok(lines.every((line) => /^Zin Bank \[/.test(line)), lines.join("\n"));
});

test("restore seeds the requested model state and compares it before any action", async () => {
  const plan = loadPlan(ACCOUNT, { restore: true, maxSteps: 2 });
  const item = plan.tests.find(test => test.from > 0);
  assert.ok(item);
  await assert.rejects(runTest(plan, item, adapter()), /needs adapter.restore/);
  let restored;
  await assert.rejects(runTest(plan, item, () => ({
    actions: {}, restore(state) { restored = state; }, observe: () => ({ balance: -100 }),
  })), /after restoring state, balance/);
  assert.deepEqual(restored, plan.states[item.from]);
});

test("restored tests pass with a faithful restore() and blame a wrong one", async () => {
  const plan = loadPlan(ACCOUNT, { restore: true });
  assert.equal(plan.zin, "plan/2");
  assert.equal(plan.restore, true);
  const restored = plan.tests.filter((item) => item.from > 0);
  assert.ok(restored.length > 0);
  const restoring = (faithful) => () => {
    let account = new Account();
    return {
      actions: {
        deposit: ({ amount }) => account.deposit(amount),
        withdraw: ({ amount }) => account.withdraw(amount),
        close: () => account.close(),
        reopen: () => account.reopen(),
      },
      rejects: (error) => error instanceof RangeError,
      restore(state) {
        account = new Account();
        if (faithful) Object.assign(account, state);
      },
      observe: () => ({ balance: account.balance, status: account.status }),
    };
  };
  for (const item of restored) await runTest(plan, item, restoring(true));
  await assert.rejects(
    runTest(plan, restored.find((item) => plan.states[item.from].balance !== 0), restoring(false)),
    diverges(/after restoring state[\s\S]*suspect adapter\.restore\(\)/),
  );
  await assert.rejects(
    runTest(plan, restored[0], () => ({ ...restoring(true)(), observe: undefined })),
    /needs adapter\.observe\(\)/,
  );
});

test("restore options are checked and a plan without restored tests stays plan/1", () => {
  assert.throws(() => loadPlan(ACCOUNT, { restore: "false" }), /restore must be true or false/);
  const scenarios = loadPlan(ACCOUNT, { restore: true, cover: "scenarios" });
  assert.equal(scenarios.zin, "plan/1");
  assert.equal(scenarios.restore, true);
  assert.ok(scenarios.tests.every((item) => item.from === undefined));
  assert.equal(loadPlan(ACCOUNT).restore, undefined);
});

test("a planned field observed through a Map counts as observed", async () => {
  const plan = loadPlan(ACCOUNT, { observe: ["balance"] });
  const viaMap = () => {
    const base = adapter()();
    return { ...base, observe: () => new Map([["balance", base.observe().balance]]) };
  };
  await runTest(plan, plan.tests[0], viaMap);
});
