"use strict";

// A guard's monitor read off a conformance plan instead of run in
// WebAssembly. A plan derived to cover transitions takes every call in every
// state the check explored, accepted or refused, so replaying its tests fills
// a complete step table. The plan is the specification, frozen: no module to
// load and no source to parse, at the cost of a file that grows with the
// state space.
//
// It answers the same requests as the WebAssembly monitor (see
// bindings/wasm/src/lib.rs), so a Guard cannot tell the two apart.

const { GuardError } = require("./guard-errors.cjs");

const FORMATS = ["plan/1", "plan/2"];

class PlanMachine {
  constructor(plan) {
    if (plan === null || typeof plan !== "object" || !FORMATS.includes(plan.zin)) {
      throw new GuardError("usage", "a guard needs a plan/1 or plan/2 file");
    }
    if (plan.cover !== "transitions") {
      throw new GuardError(
        "usage",
        `a guard needs a plan that covers transitions, not ${plan.cover}: ` +
          "only then does it say what every call does in every state",
      );
    }
    this.plan = plan;
    this.actions = new Map(plan.actions.map((action) => [action.name, action]));
    this.calls = new Map(plan.calls.map((call, index) => [key(call.action, call.args), index]));
    this.steps = plan.states.map(() => new Map());
    for (const test of plan.tests) {
      let state = test.from ?? 0;
      for (const [call, to] of test.steps) {
        this.steps[state]?.set(call, to);
        if (to >= 0) state = to;
      }
    }
    this.current = 0;
    this.closed = false;
  }

  /** What `open` answers: the system, its actions and its fields. */
  get opened() {
    return {
      system: this.plan.system,
      actions: this.plan.actions.map((action) => ({
        name: action.name,
        params: action.params.map((param) => param.name),
        ...(action.actor === undefined ? {} : { actor: action.actor }),
      })),
      fields: this.plan.fields.map((field) => field.name),
    };
  }

  request(body) {
    if (this.closed) throw new GuardError("usage", "the guard is closed");
    switch (body.op) {
      case "state":
        return { state: this.state() };
      case "allows": {
        const call = this.resolve(body);
        const allowed = this.next(call) >= 0;
        return allowed ? { allowed } : { allowed, reason: this.refusal(call) };
      }
      case "record":
        return this.record(this.resolve(body), body.accepted ?? true);
      case "allowed":
        return { calls: this.allowed(body.actor ?? null) };
      case "confirm":
        return this.confirm(body.state ?? {});
      case "reset":
        this.current = 0;
        return { state: this.state() };
      case "close":
        this.closed = true;
        return {};
      default:
        throw new GuardError("usage", `unknown op ${body.op}`);
    }
  }

  state() {
    return this.plan.states[this.current];
  }

  /** The plan's index for the call a request names. */
  resolve({ action, args }) {
    const declared = this.actions.get(action);
    if (declared === undefined) {
      throw new GuardError("usage", `${this.plan.system} has no action ${action}`);
    }
    const names = declared.params.map((param) => param.name);
    let positional;
    if (Array.isArray(args)) {
      positional = args;
    } else {
      const given = args ?? {};
      const extra = Object.keys(given).find((name) => !names.includes(name));
      if (extra !== undefined) throw new GuardError("usage", `${action} has no parameter ${extra}`);
      const missing = names.find((name) => !(name in given));
      if (missing !== undefined) throw new GuardError("usage", `${action} needs ${missing}`);
      positional = names.map((name) => given[name]);
    }
    if (positional.length !== names.length) {
      throw new GuardError("usage", `${action} takes ${names.length} arguments, not ${positional.length}`);
    }
    const call = this.calls.get(key(action, positional));
    if (call === undefined) {
      throw new GuardError("usage", `${action}(${positional.join(", ")}) is not a call of ${this.plan.system}`);
    }
    return call;
  }

  /** The state `call` leads to, or -1 when the specification refuses it. */
  next(call) {
    const steps = this.steps[this.current];
    const to = steps.get(call);
    if (to !== undefined) return to;
    const why =
      steps.size === 0
        ? "the check stopped there, past the top of an 'or more' range; guard with the specification instead"
        : "the plan never takes it there";
    throw new GuardError(
      "limit",
      `the plan does not say what ${this.plan.calls[call].text} does in state ${display(this.state())}: ${why}`,
    );
  }

  refusal(call) {
    return `the specification refuses ${this.plan.calls[call].text} in state ${display(this.state())}`;
  }

  record(call, accepted) {
    const to = this.next(call);
    if (to >= 0 && accepted) {
      this.current = to;
      return { state: this.state() };
    }
    if (to < 0 && !accepted) return { state: this.state() };
    const [verb, spec] = accepted ? ["accepted", "rejects it"] : ["rejected", "allows it"];
    return {
      divergence:
        `the implementation ${verb} ${this.plan.calls[call].text}, ` +
        `but the specification ${spec} in state ${display(this.state())}`,
    };
  }

  allowed(actor) {
    const calls = [];
    for (const [call, to] of this.steps[this.current]) {
      const { action, args, text } = this.plan.calls[call];
      if (to < 0 || (actor !== null && this.actions.get(action).actor !== actor)) continue;
      calls.push({ index: call, action, args, text });
    }
    return calls.sort((a, b) => a.index - b.index).map(({ index: _, ...call }) => call);
  }

  confirm(observed) {
    const expected = this.state();
    for (const [field, actual] of Object.entries(observed)) {
      const declared = this.plan.fields.find((candidate) => candidate.name === field);
      if (declared === undefined) throw new GuardError("usage", `'${field}' is not a state field`);
      if (!same(declared.type, expected[field], actual)) {
        return {
          divergence: `${field} is ${JSON.stringify(actual)}, but the specification says ${JSON.stringify(expected[field])}`,
        };
      }
    }
    return {};
  }
}

const key = (action, args) => JSON.stringify([action, args]);

/** Whether an observed value is the specification's, by the field's type. */
function same(type, wanted, actual) {
  switch (type.kind) {
    case "set":
      return (
        Array.isArray(actual) &&
        actual.length === wanted.length &&
        new Set(actual).size === actual.length &&
        actual.every((member) => wanted.includes(member))
      );
    case "map":
      return members(wanted, actual, () => type.value);
    case "record":
      return members(wanted, actual, (name) => type.members.find((member) => member.name === name)?.type);
    case "optional":
      return wanted === null ? actual === null : actual !== null && same(type.value, wanted, actual);
    case "list":
      return (
        Array.isArray(actual) &&
        actual.length === wanted.length &&
        actual.every((item, index) => same(type.element, wanted[index], item))
      );
    default:
      return JSON.stringify(wanted) === JSON.stringify(actual);
  }
}

function members(wanted, actual, typeOf) {
  if (actual === null || typeof actual !== "object" || Array.isArray(actual)) return false;
  const names = Object.keys(wanted);
  return (
    Object.keys(actual).length === names.length &&
    names.every((name) => name in actual && same(typeOf(name) ?? {}, wanted[name], actual[name]))
  );
}

/** A state as zin prints it: `name=value, ...` in name order. */
function display(state) {
  return Object.keys(state)
    .sort()
    .map((name) => `${name}=${source(state[name])}`)
    .join(", ");
}

function source(value) {
  if (value === null) return "nothing";
  if (Array.isArray(value)) return `[${value.map(source).join(", ")}]`;
  if (typeof value === "object") {
    return `{${Object.entries(value)
      .map(([name, item]) => `${name}: ${source(item)}`)
      .join(", ")}}`;
  }
  return String(value);
}

module.exports = { PlanMachine };
