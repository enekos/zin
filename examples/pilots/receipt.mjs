// Run from any directory. The sole stdout document is the result of this invocation.
import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, realpathSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const dir = dirname(fileURLToPath(import.meta.url));
const root = resolve(dir, "../..");
const spec = "examples/pilots/ack.zin";
const hash = data => createHash("sha256").update(data).digest("hex");
const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
const [variant = "fixed", cover = "pairs", ...extra] = process.argv.slice(2);
const receipt = {
  schema: "zin/pilot-receipt/1",
  pilot: "duplicate acknowledgement",
  model: { status: "skipped" },
  replay: { status: "skipped" },
};
let code = 2;

function inputHashes(paths) {
  const inputs = {};
  for (const path of [...new Set(paths)].sort()) {
    git("ls-files", "--error-unmatch", "--", path);
    inputs[path] = hash(readFileSync(join(root, path)));
  }
  return inputs;
}

function cleanRevision() {
  if (git("status", "--porcelain", "--untracked-files=no")) {
    throw new Error("the pilot requires a clean tracked working tree");
  }
  return git("rev-parse", "HEAD");
}

function run(binary, args) {
  const result = spawnSync(binary, args, { cwd: root, encoding: "utf8", maxBuffer: 8 * 1024 * 1024 });
  if (result.error) throw result.error;
  if (result.status === null) throw new Error(`zin stopped on ${result.signal}`);
  return result;
}

try {
  if (!["fixed", "faulty"].includes(variant) || !["pairs", "transitions"].includes(cover) || extra.length) {
    throw new Error("usage: node receipt.mjs [fixed|faulty] [pairs|transitions]");
  }
  if (!process.env.ZIN_BIN) throw new Error("set ZIN_BIN to the binary to measure");
  const bin = realpathSync(resolve(process.env.ZIN_BIN));
  const revision = cleanRevision();
  const version = run(bin, ["--version"]);
  if (version.status) throw new Error("cannot read the checker version");
  const tool = { version: version.stdout.trim(), sha256: hash(readFileSync(bin)) };
  Object.assign(receipt, { revision, tool, runtime: { node: process.version, os: process.platform, arch: process.arch } });

  const checkArgs = ["check", spec, "--format", "json", "--symmetry", "off"];
  const checked = run(bin, checkArgs);
  const check = JSON.parse(checked.stdout);
  if (check.zin !== "check/1" || check.results?.length !== 1) throw new Error("unexpected check format");
  const result = check.results[0];
  const modelStatus = checked.status === 0 && result.ok === true ? "checked"
    : checked.status === 1 && result.ok === false ? "failed" : "inconclusive";
  receipt.model = { status: modelStatus, command: ["zin", ...checkArgs], result };
  if (modelStatus === "failed") {
    code = 1;
  } else if (modelStatus === "checked") {
    const planArgs = ["plan", spec, "--cover", cover];
    const planned = run(bin, planArgs);
    if (planned.status !== 0) throw new Error(planned.stderr.trim() || "plan generation failed");
    const plan = JSON.parse(planned.stdout);
    if (plan.zin !== "plan/1" || !plan.tests?.length || !plan.tests.some(t => t.steps.length)) {
      throw new Error("the pilot requires a nonempty executable plan");
    }
    const observed = ["acknowledged"];
    const sources = Object.keys(plan.sources).map(path => relative(root, resolve(dir, path)));
    const binding = resolve(dir, "../../bindings/js");
    if (realpathSync(resolve(dir, "node_modules/zin-verify")) !== realpathSync(binding)) {
      throw new Error("run npm ci in examples/pilots to link the checkout's binding");
    }
    const files = [spec, ...sources,
      "examples/pilots/acknowledgment.mjs", "examples/pilots/measure.mjs", "examples/pilots/receipt.mjs",
      "examples/pilots/package.json", "examples/pilots/package-lock.json",
      "bindings/js/package.json", "bindings/js/index.js", "bindings/js/index.cjs", "bindings/js/recorder.cjs"];
    const scope = {
      revision, tool, runtime: receipt.runtime, spec, inputs: inputHashes(files),
      check: checkArgs, plan: planArgs, plan_sha256: hash(planned.stdout), fingerprint: plan.fingerprint,
      variant, observed, assumptions: ["Each tour starts from a fresh adapter.", "Calls execute sequentially."],
    };
    receipt.scope = scope;
    const { measure } = await import("./measure.mjs");
    const { acknowledgment } = await import("./acknowledgment.mjs");
    const evidence = await measure(plan, plan.tests, () => {
      const adapter = acknowledgment(variant === "faulty");
      return { ...adapter, observe() {
        const state = adapter.observe();
        if (JSON.stringify(Object.keys(state).sort()) !== JSON.stringify(observed)) throw new Error("pilot observation fields changed");
        return state;
      } };
    });
    if (cleanRevision() !== revision || hash(readFileSync(bin)) !== tool.sha256
        || JSON.stringify(inputHashes(files)) !== JSON.stringify(scope.inputs)) {
      throw new Error("verification inputs changed during the run");
    }
    receipt.scope_sha256 = hash(JSON.stringify(scope));
    const status = evidence.mismatches.length ? "diverged" : "matched";
    receipt.replay = { status, evidence, calls: plan.calls, tours: plan.tests };
    code = status === "matched" ? 0 : 1;
  }
} catch (error) {
  receipt.error = error.message;
  code = 2;
}
receipt.exit_code = code;
console.log(JSON.stringify(receipt, null, 2));
process.exitCode = code;
