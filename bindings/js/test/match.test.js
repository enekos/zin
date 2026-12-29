// The runner and the in-page monitor share one matcher; both must agree
// with the cross-language observation contract and treat sets as sets.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { same } = require("../match.cjs");
const { script } = require("../monitor.cjs");

const cases = JSON.parse(
  readFileSync(new URL("../../fixtures/contract/observations.json", import.meta.url), "utf8"),
);

// Runs the monitor's page script in a bare context and asks whether one
// sampled observation lies within the allowed states.
function inPage(observed, states, fields = []) {
  const read = new Function(`return () => (${JSON.stringify(observed)});`)();
  const page = runInNewContext(script(read, fields), {
    document: {},
    MutationObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  return page.allow(states) === undefined;
}

test("both matchers follow the observation contract", () => {
  for (const { name, expected, observed, matches } of cases) {
    const runner = Object.keys(observed).every((field) => Object.hasOwn(expected, field) && same(expected[field], observed[field]));
    assert.equal(runner, matches, `runner: ${name}`);
    if (Object.keys(observed).length > 0) assert.equal(inPage(observed, [expected]), matches, `page: ${name}`);
  }
});

const sets = [{ name: "inside", type: { kind: "set" } }];

test("a set matches in any order, each member once", () => {
  assert.ok(same(["ann", "ben"], ["ben", "ann"], { kind: "set" }));
  assert.ok(same(["ann", "ben"], new Set(["ben", "ann"])));
  assert.ok(!same(["ann", "ben"], ["ann", "ann"], { kind: "set" }));
  assert.ok(!same(["ann", "ben"], ["ben", "ann"], { kind: "list" }));
  assert.ok(inPage({ inside: ["ben", "ann"] }, [{ inside: ["ann", "ben"] }], sets));
  assert.ok(!inPage({ inside: ["ann", "ann"] }, [{ inside: ["ann", "ben"] }], sets));
});

test("records inside a set match whatever their key order", () => {
  const expected = [{ who: "ann", points: 1 }];
  const observed = [{ points: 1, who: "ann" }];
  assert.ok(same(expected, observed, { kind: "set" }));
  assert.ok(inPage({ inside: observed }, [{ inside: expected }], sets));
});

test("a missing array slot cannot stand in for an observed element", () => {
  for (const kind of ["list", "set"]) {
    const type = { kind };
    assert.equal(same(["ping"], new Array(1), type), false);
    assert.equal(same(["ping", "pong"], [, "pong"], type), false);
    // Construct the hole inside the page. A JSON round trip would turn it into null.
    const page = runInNewContext(script(() => ({ inside: new Array(1) }), [{ name: "inside", type }]), {
      document: {},
      MutationObserver: class {
        observe() {}
        disconnect() {}
      },
    });
    assert.match(page.allow([{ inside: ["ping"] }]), /outside pre- and post-state/);
  }
  assert.equal(same([null], [undefined], { kind: "list" }), true);
  assert.equal(same([null], new Array(1), { kind: "list" }), false);
});
