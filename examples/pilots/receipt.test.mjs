import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import test from "node:test";

const script = fileURLToPath(new URL("./receipt.mjs", import.meta.url));

function receipt(args, code, env = process.env) {
  const run = spawnSync(process.execPath, [script, ...args], { encoding: "utf8", env });
  assert.equal(run.status, code, run.stdout + run.stderr);
  const doc = JSON.parse(run.stdout);
  assert.equal(doc.exit_code, code);
  return doc;
}

test("the receipt binds the tested variant and plan to the actual observations", () => {
  const fixed = receipt(["fixed", "pairs"], 0);
  const broken = receipt(["faulty", "pairs"], 1);
  const shallow = receipt(["faulty", "transitions"], 0);
  assert.equal(fixed.model.result.properties.length, 0);
  assert.equal(fixed.replay.status, "matched");
  assert.deepEqual(fixed.replay.evidence.fields, ["acknowledged"]);
  assert.equal(broken.replay.status, "diverged");
  assert.match(broken.replay.evidence.mismatches[0], /rejected ack/);
  assert.equal(shallow.replay.evidence.plannedCalls, 1);
  assert.equal(new Set([fixed, broken, shallow].map(r => r.scope_sha256)).size, 3);
  assert.equal(receipt(["fixed", "pairs"], 0).scope_sha256, fixed.scope_sha256);
});

test("missing checker cannot yield a conformance verdict", () => {
  const doc = receipt([], 2, { ...process.env, ZIN_BIN: "" });
  assert.equal(doc.replay.status, "skipped");
  assert.equal(doc.scope_sha256, undefined);
});
