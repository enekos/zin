"use strict";

// A Zin specification as a runtime guard: it runs beside live code, one call
// at a time, in a WebAssembly copy of the checker's monitor. Before a call it
// says whether the specification allows it; after it, it records what the
// code did. In "enforce" mode a call the specification refuses never runs. In
// "shadow" mode everything runs and divergences are reported.
//
// Written for agent harnesses, where the model is untrusted: wrap each tool,
// mask the tool list with allowed("agent"), and the harness cannot step
// outside the rules the specification proves.

const fs = require("node:fs");
const path = require("node:path");
const { fileURLToPath } = require("node:url");
const { GuardError, GuardRefusal } = require("./guard-errors.cjs");
const { PlanMachine } = require("./guard-plan.cjs");

const WASM = "zin_guard.wasm";

function wasmCandidates() {
  return [
    process.env.ZIN_GUARD_WASM,
    path.join(__dirname, WASM),
    path.join(__dirname, "..", "wasm", "target", "wasm32-unknown-unknown", "release", WASM),
  ].filter(Boolean);
}

function wasmBytes(option) {
  if (option instanceof Uint8Array || option instanceof ArrayBuffer) return option;
  const found = option ? [String(option instanceof URL ? fileURLToPath(option) : option)] : wasmCandidates();
  const file = found.find((candidate) => fs.existsSync(candidate));
  if (!file) {
    throw new GuardError(
      "usage",
      `cannot find ${WASM}; build it with bindings/wasm/build.sh or pass { wasm }`,
    );
  }
  return fs.readFileSync(file);
}

/** One instance of the WebAssembly module, speaking JSON both ways. */
class Engine {
  constructor(module) {
    this.exports = new WebAssembly.Instance(module, {}).exports;
  }

  call(request) {
    const { memory, zin_alloc, zin_call, zin_free } = this.exports;
    const bytes = Buffer.from(JSON.stringify(request), "utf8");
    const input = zin_alloc(bytes.length);
    new Uint8Array(memory.buffer, input, bytes.length).set(bytes);
    const packed = BigInt.asUintN(64, zin_call(input, bytes.length));
    zin_free(input, bytes.length);
    const address = Number(packed >> 32n);
    const length = Number(packed & 0xffffffffn);
    const text = Buffer.from(new Uint8Array(memory.buffer, address, length)).toString("utf8");
    zin_free(address, length);
    const response = JSON.parse(text);
    if (!response.ok) throw new GuardError(response.kind, response.error);
    return response;
  }
}

let shared;
function engine(option) {
  if (option === undefined && shared) return shared;
  const created = new Engine(new WebAssembly.Module(wasmBytes(option)));
  if (option === undefined) shared = created;
  return created;
}

const INCLUDE = /^include\s+("(?:[^"\\]|\\.)*")/gm;

/** The entry file and every file it includes, by path relative to the entry's directory. */
function sources(file) {
  const base = path.dirname(file);
  const files = {};
  const visit = (relative) => {
    if (relative in files) return;
    const text = fs.readFileSync(path.join(base, relative), "utf8");
    files[relative] = text;
    for (const match of text.matchAll(INCLUDE)) {
      visit(path.posix.normalize(path.posix.join(path.posix.dirname(relative), JSON.parse(match[1]))));
    }
  };
  const entry = path.basename(file);
  visit(entry);
  return { entry, files };
}

function openRequest(spec) {
  if (typeof spec === "object" && spec !== null && !(spec instanceof URL)) {
    if (typeof spec.source === "string") return { op: "open", source: spec.source };
    if (spec.entry && spec.files) return { op: "open", entry: spec.entry, files: spec.files };
  }
  const file = spec instanceof URL ? fileURLToPath(spec) : String(spec);
  return { op: "open", ...sources(file) };
}

/** The WebAssembly monitor of one specification. */
class WasmMachine {
  constructor(spec, wasm) {
    this.engine = engine(wasm);
    this.opened = this.engine.call(openRequest(spec));
  }

  request(body) {
    return this.engine.call({ ...body, monitor: this.opened.monitor });
  }
}

const isPlanFile = (spec) =>
  (typeof spec === "string" || spec instanceof URL) && String(spec instanceof URL ? spec.pathname : spec).endsWith(".json");

/** The machine a guard asks: a plan's step table, or the WebAssembly monitor. */
function machine(spec, options) {
  const plan = isPlanFile(spec) ? spec : spec?.plan;
  if (plan === undefined) return new WasmMachine(spec, options.wasm);
  if (typeof plan === "object" && !(plan instanceof URL)) return new PlanMachine(plan);
  const { loadPlan } = require("./index.cjs");
  try {
    return new PlanMachine(loadPlan(plan instanceof URL ? fileURLToPath(plan) : String(plan)));
  } catch (error) {
    throw error instanceof GuardError ? error : new GuardError("usage", error.message);
  }
}

const thenable = (value) => value !== null && typeof value?.then === "function";

class Guard {
  constructor(spec, options = {}) {
    this.mode = options.mode ?? "enforce";
    if (this.mode !== "enforce" && this.mode !== "shadow") {
      throw new GuardError("usage", `mode must be "enforce" or "shadow", not ${JSON.stringify(this.mode)}`);
    }
    this.classify = options.classify ?? ((_action, args) => args);
    this.rejects = options.rejects ?? (() => true);
    this.onDivergence =
      options.onDivergence ?? ((divergence) => console.warn(`zin guard (${this.mode}): ${divergence.message}`));
    this.unmodeled = options.unmodeled ?? (this.mode === "enforce" ? "refuse" : "pass");
    this.machine = machine(spec, options);
    const opened = this.machine.opened;
    this.system = opened.system;
    this.actions = new Map(opened.actions.map((action) => [action.name, action]));
  }

  /** The specification's current state. */
  get state() {
    return this.request({ op: "state" }).state;
  }

  /** Whether the specification allows the call now: `{ allowed, reason? }`. */
  allows(action, args = {}) {
    if (!this.actions.has(action)) return this.unmodeledVerdict(action);
    const { allowed, reason } = this.request({ op: "allows", action, args: this.classify(action, args) });
    return reason === undefined ? { allowed } : { allowed, reason };
  }

  /**
   * Every call the specification allows now, optionally only one actor's:
   * `allowed("agent")` is the tool list to offer the model this turn.
   */
  allowed(actor) {
    return this.request({ op: "allowed", actor: actor ?? null }).calls;
  }

  /** Names of the actions `actor` may take now, for masking a tool list. */
  tools(actor) {
    return [...new Set(this.allowed(actor).map((call) => call.action))];
  }

  /**
   * Records what the code did with a call it made outside `run`. Returns the
   * divergence, if any, after reporting it.
   */
  record(action, args = {}, accepted = true) {
    if (!this.actions.has(action)) return undefined;
    const response = this.request({ op: "record", action, args: this.classify(action, args), accepted });
    return response.divergence === undefined ? undefined : this.diverge("outcome", action, args, response.divergence);
  }

  /** Compares fields the code reports with the specification's state. */
  confirm(observed) {
    const response = this.request({ op: "confirm", state: observed });
    return response.divergence === undefined ? undefined : this.diverge("state", undefined, undefined, response.divergence);
  }

  /**
   * Runs `call` as `action(args)` under the guard. In enforce mode a call the
   * specification refuses throws GuardRefusal (an async `call` rejects with
   * it) and `call` never runs. An error
   * that `rejects` accepts counts as the code refusing the call.
   */
  run(action, args, call) {
    const verdict = this.allows(action, args);
    if (!verdict.allowed) {
      if (this.mode === "enforce") {
        if (this.actions.has(action)) this.record(action, args, false);
        const refusal = new GuardRefusal(action, args, verdict.reason);
        // An async tool refuses the way it fails: with a rejected promise.
        if (call?.constructor?.name === "AsyncFunction") return Promise.reject(refusal);
        throw refusal;
      }
      this.diverge("refusal", action, args, verdict.reason);
    }
    const settle = (accepted) => this.record(action, args, accepted);
    let result;
    try {
      result = call(args);
    } catch (error) {
      if (this.rejects(error)) settle(false);
      throw error;
    }
    if (!thenable(result)) {
      settle(true);
      return result;
    }
    return result.then(
      (value) => {
        settle(true);
        return value;
      },
      (error) => {
        if (this.rejects(error)) settle(false);
        throw error;
      },
    );
  }

  /** `tools` with every function wrapped in `run` under its own key. */
  wrap(tools) {
    return Object.fromEntries(
      Object.entries(tools).map(([name, tool]) => [
        name,
        typeof tool === "function" ? (args) => this.run(name, args, tool) : tool,
      ]),
    );
  }

  /** Starts a new run, such as a new agent turn, from the initial state. */
  reset() {
    this.request({ op: "reset" });
  }

  close() {
    this.request({ op: "close" });
  }

  request(body) {
    return this.machine.request(body);
  }

  unmodeledVerdict(action) {
    if (this.unmodeled === "pass") return { allowed: true };
    return { allowed: false, reason: `${action} is not an action of ${this.system}` };
  }

  diverge(kind, action, args, message) {
    const divergence = { kind, action, args, message, mode: this.mode, system: this.system };
    this.onDivergence(divergence);
    return divergence;
  }
}

/**
 * Opens a guard on a specification: a path or file URL (includes are read
 * too), `{ source }`, or `{ entry, files }`. A `.json` path or `{ plan }` (a
 * path or the parsed plan) guards from a conformance plan derived with
 * `--cover transitions` instead, with no WebAssembly.
 *
 * Options: `mode` ("enforce" | "shadow"), `classify(action, args)` mapping
 * live arguments onto the specification's finite ones, `rejects(error)`,
 * `onDivergence(divergence)`, `unmodeled` ("refuse" | "pass") for actions the
 * specification does not have, and `wasm` (bytes or a path) for the module.
 */
function guard(spec, options) {
  return new Guard(spec, options);
}

module.exports = { guard, Guard, GuardRefusal, GuardError };
