"use strict";

// Systematic exploration of real async code.
//
// A conformance plan drives an implementation one call at a time; races are
// explored in the model. `explore` runs several calls of the real
// implementation at once and decides the order in which their port calls
// (repository, ledger, publisher: any object you wrap) start. Each run picks
// a schedule, records when every call started and returned, and asks
// `zin linearize` whether some order of the calls explains what happened.
// A failing run prints its seed and schedule so it replays exactly.
//
// Strategies: "random" picks any paused call; "pct" is probabilistic
// concurrency testing (Burckhardt et al., ASPLOS 2010): random priorities
// with depth - 1 priority change points, which finds a bug that needs d
// ordering constraints with probability at least 1 / (n * k^(d-1)).

const { AsyncLocalStorage } = require("node:async_hooks");
const { execFileSync } = require("node:child_process");
const { fileURLToPath } = require("node:url");

class ExploreError extends Error {
  constructor(message, details) {
    super(message);
    this.name = "ExploreError";
    Object.assign(this, details);
  }
}

// mulberry32: small, seedable, good enough to pick schedules.
function rng(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// Thrown into a task at a paused port call to simulate its process dying
// there: the call never returns, and its effects so far stay.
class Crash extends Error {
  constructor() {
    super("crashed by the scheduler");
    this.name = "Crash";
  }
}

function specPath(spec) {
  if (spec instanceof URL) return fileURLToPath(spec);
  if (typeof spec === "string" && spec.startsWith("file:")) return fileURLToPath(spec);
  return spec;
}

function defaultRejects(error) {
  return Boolean(error && (error.name === "Refused" || error.refused === true));
}

// Decides which paused task runs next.
function strategy(options, seed, tasks, estimate) {
  const random = rng(seed);
  if (options.strategy === "random" || options.strategy === undefined) {
    return { choose: (enabled) => enabled[Math.floor(random() * enabled.length)] };
  }
  if (options.strategy !== "pct") throw new ExploreError(`unknown strategy ${options.strategy}`);
  const depth = options.depth ?? 2;
  // Distinct priorities depth .. depth + n - 1, highest runs first.
  const order = tasks.map((_, index) => index);
  for (let i = order.length - 1; i > 0; i -= 1) {
    const j = Math.floor(random() * (i + 1));
    [order[i], order[j]] = [order[j], order[i]];
  }
  const priority = new Map(order.map((task, rank) => [task, depth + rank]));
  const changes = new Map();
  for (let point = 1; point < depth; point += 1) {
    changes.set(1 + Math.floor(random() * Math.max(estimate, 1)), depth - point);
  }
  let step = 0;
  return {
    choose(enabled) {
      step += 1;
      let best = enabled[0];
      for (const task of enabled) if (priority.get(task) > priority.get(best)) best = task;
      if (changes.has(step)) priority.set(best, changes.get(step));
      return best;
    },
  };
}

// One run: start every call paused, then release one paused port call at a
// time and wait until its task pauses again, finishes, or blocks.
async function runOnce(options, seed, estimate, forced) {
  const storage = new AsyncLocalStorage();
  const tasks = options.calls.map((call, index) => ({
    index,
    call,
    status: "unstarted", // unstarted | paused | running | blocked | done
    resume: null,
    crash: null,
    crashed: false,
    point: "start",
  }));
  // One crash per run, at a random step, when asked for.
  const chance = rng((seed * 2654435761) ^ 0x5bd1e995);
  const probability = options.crash ? (options.crash.probability ?? 0.5) : 0;
  const crashStep = chance() < probability ? 1 + Math.floor(chance() * Math.max(estimate, 1)) : 0;
  let recovered = false;
  const history = [];
  const schedule = [];
  const errors = [];
  let wake = null;
  const notify = () => {
    if (wake) {
      const resolve = wake;
      wake = null;
      resolve();
    }
  };

  const gate = {
    // Every method of `target` (or only those named in `methods`) becomes a
    // point where the scheduler may pause the calling task. A wrapped method
    // always returns a promise.
    wrap(name, target, methods) {
      return new Proxy(target, {
        get(object, property, receiver) {
          const value = Reflect.get(object, property, receiver);
          if (typeof value !== "function") return value;
          if (methods && !methods.includes(property)) return value;
          return function scheduled(...args) {
            const task = storage.getStore();
            if (task === undefined) return value.apply(this === receiver ? object : this, args);
            return new Promise((resolve, reject) => {
              task.status = "paused";
              task.point = `${name}.${String(property)}`;
              task.resume = resolve;
              task.crash = reject;
              notify();
            }).then(() => value.apply(this === receiver ? object : this, args));
          };
        },
      });
    },
  };

  const world = await options.setup(gate);
  const pick = strategy(options, seed, tasks, estimate);
  const timeout = options.stepTimeout ?? 1000;

  const start = (task) => {
    const { call } = task;
    const line = { call: task.index, action: call.action };
    if (call.args !== undefined) line.args = call.args;
    if (call.key !== undefined) line.key = call.key;
    history.push(line);
    task.status = "running";
    storage.run(task, () => {
      Promise.resolve()
        .then(() => call.run(world))
        .then(
          () => {
            history.push({ return: task.index, outcome: "accepted" });
          },
          (error) => {
            const rejects = options.rejects ?? defaultRejects;
            if (error instanceof Crash) task.crashed = true;
            else if (rejects(error)) history.push({ return: task.index, outcome: "rejected" });
            else errors.push({ call: task.index, error });
          },
        )
        .finally(() => {
          task.status = "done";
          notify();
        });
    });
  };

  const settled = () =>
    new Promise((resolve) => {
      wake = resolve;
    });

  let step = 0;
  for (;;) {
    const enabled = tasks.filter((task) => task.status === "unstarted" || task.status === "paused");
    if (enabled.length === 0) {
      if (tasks.every((task) => task.status === "done")) {
        // After a crash, the world retries: redelivery, a cron tick.
        if (!recovered && options.recover && tasks.some((task) => task.crashed)) {
          recovered = true;
          for (const call of options.recover) {
            tasks.push({
              index: tasks.length,
              call,
              status: "unstarted",
              resume: null,
              crash: null,
              crashed: false,
              point: "start",
            });
          }
          continue;
        }
        break;
      }
      // Only blocked tasks left: wait for one of them to move.
      const moved = await Promise.race([
        settled().then(() => true),
        new Promise((resolve) => setTimeout(() => resolve(false), timeout * 10)),
      ]);
      if (!moved) {
        throw new ExploreError(
          `calls ${tasks
            .filter((task) => task.status !== "done")
            .map((task) => task.index)
            .join(", ")} made no progress for ${timeout * 10} ms (deadlock?)`,
          { seed, schedule, history },
        );
      }
      continue;
    }
    const indices = enabled.map((task) => task.index);
    const planned = forced && step < forced.length ? forced[step] : undefined;
    const chosen =
      planned === undefined ? pick.choose(indices) : typeof planned === "object" ? planned.call : planned;
    const task = tasks[chosen];
    if (!task || !indices.includes(chosen)) {
      throw new ExploreError(`schedule step ${step + 1} names call ${chosen}, which cannot run then`, {
        seed,
        schedule,
      });
    }
    const crashing =
      task.status === "paused" &&
      (planned === undefined ? step + 1 === crashStep : typeof planned === "object" && planned.crash === true);
    schedule.push(crashing ? { call: chosen, at: task.point, crash: true } : { call: chosen, at: task.point });
    step += 1;
    const waiting = settled();
    if (task.status === "unstarted") start(task);
    else if (crashing) {
      const crash = task.crash;
      task.resume = null;
      task.crash = null;
      task.status = "running";
      crash(new Crash());
    } else {
      const resume = task.resume;
      task.resume = null;
      task.crash = null;
      task.status = "running";
      resume();
    }
    // Wait until the released task pauses again or finishes; a task that
    // takes longer is waiting on something outside our control (a row lock
    // held by a paused task), so let the others run.
    const moved = await Promise.race([
      waiting.then(() => true),
      new Promise((resolve) => setTimeout(() => resolve(false), timeout)),
    ]);
    // A blocked task pauses or finishes later by itself: the port wrapper and
    // the completion handler update its status.
    if (!moved && task.status === "running") task.status = "blocked";
  }

  let final;
  if (options.observe) final = await options.observe(world);
  if (options.teardown) await options.teardown(world);
  return { history, schedule, errors, final, steps: step };
}

function linearize(options, lines) {
  const binary = options.bin || process.env.ZIN_BIN || "zin";
  const input = `${lines.map((line) => JSON.stringify(line)).join("\n")}\n`;
  try {
    const stdout = execFileSync(binary, ["linearize", specPath(options.spec), "-"], {
      input,
      encoding: "utf8",
      stdio: ["pipe", "pipe", "pipe"],
    });
    return { ok: true, report: stdout.trim() };
  } catch (error) {
    if (error.code === "ENOENT") {
      throw new ExploreError("the zin binary was not found. Install zin-spec or set ZIN_BIN");
    }
    if (error.status === 1) return { ok: false, report: String(error.stderr || error.stdout).trim() };
    throw new ExploreError(`zin linearize failed:\n${String(error.stderr || error.message).trim()}`);
  }
}

/**
 * Runs the calls concurrently under many schedules and checks each run's
 * history against the specification. Resolves with a summary; rejects with
 * an ExploreError naming the seed and schedule of the first failing run.
 */
async function explore(options) {
  if (!options || !options.spec) throw new ExploreError("explore needs a spec");
  if (!Array.isArray(options.calls) || options.calls.length < 1) {
    throw new ExploreError("explore needs at least one call");
  }
  if (typeof options.setup !== "function") throw new ExploreError("explore needs setup(gate)");
  const runs = options.schedule ? 1 : (options.runs ?? 100);
  const firstSeed = options.seed ?? 1;
  let estimate = options.calls.length * 4;
  const seen = new Set();
  for (let run = 0; run < runs; run += 1) {
    const seed = firstSeed + run;
    const result = await runOnce(options, seed, estimate, options.schedule);
    estimate = Math.max(estimate, result.steps);
    seen.add(replayable(result.schedule));
    if (result.errors.length > 0 && options.failOnError !== false) {
      const { call, error } = result.errors[0];
      throw new ExploreError(
        `call ${call} threw ${error && error.stack ? error.stack : String(error)}\n` +
          `seed ${seed}, schedule ${describe(result.schedule)}`,
        { seed, schedule: result.schedule, history: result.history },
      );
    }
    const lines = result.history.slice();
    if (result.final !== undefined) lines.push({ final: result.final });
    const verdict = linearize(options, lines);
    if (!verdict.ok) {
      throw new ExploreError(
        `run ${run + 1} (seed ${seed}) is not explained by any order the specification accepts\n` +
          `schedule: ${describe(result.schedule)}\n${verdict.report}\n` +
          `replay with { schedule: ${replayable(result.schedule)} }`,
        { seed, schedule: result.schedule, history: lines, report: verdict.report },
      );
    }
  }
  return { runs, distinctSchedules: seen.size };
}

function describe(schedule) {
  return schedule.map((step) => `${step.call}@${step.at}${step.crash ? " (crash)" : ""}`).join(" → ");
}

// The schedule as `explore` accepts it back: a call index per step, or
// `{ call, crash: true }` where that call crashed.
function replayable(schedule) {
  const steps = schedule.map((step) => (step.crash ? `{ call: ${step.call}, crash: true }` : String(step.call)));
  return `[${steps.join(", ")}]`;
}

module.exports = { explore, ExploreError, Crash };
