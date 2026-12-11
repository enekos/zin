export type ExploreValue = number | boolean | string;

/** Wraps objects whose methods are scheduling points. */
export interface Gate {
  /**
   * Every method of `target` (or only those named in `methods`) becomes a
   * point where the scheduler may pause the calling task. A wrapped method
   * always returns a promise. Calls made outside a task pass straight through.
   */
  wrap<T extends object>(name: string, target: T, methods?: (keyof T)[]): T;
}

export interface ExploreCall<World> {
  /** The specification's action this call implements. */
  action: string;
  args?: ExploreValue[] | Record<string, ExploreValue>;
  /** Independent instance of the system this call belongs to. */
  key?: string | number;
  /** Runs the real call; resolves when accepted, rejects when refused. */
  run: (world: World) => Promise<unknown> | unknown;
}

export interface ExploreOptions<World> {
  /** The specification the histories are checked against. */
  spec: string | URL;
  /** A fresh system for each run; wrap its ports with `gate`. */
  setup: (gate: Gate) => Promise<World> | World;
  /** The calls to run concurrently. */
  calls: ExploreCall<World>[];
  /** State fields compared with the specification after the run. */
  observe?: (world: World) => Promise<Record<string, unknown>> | Record<string, unknown>;
  teardown?: (world: World) => Promise<void> | void;
  /** Whether an error means the specification refused the call (default: name "Refused" or `refused: true`). */
  rejects?: (error: unknown) => boolean;
  /** Runs to try (default 100). */
  runs?: number;
  /** "random" (default) or "pct". */
  strategy?: "random" | "pct";
  /** PCT depth: how many ordering constraints a bug may need (default 2). */
  depth?: number;
  /** First seed (default 1); run i uses seed + i. */
  seed?: number;
  /** Replay one schedule: the call released at each step, `{ call, crash: true }` where it crashed. */
  schedule?: (number | { call: number; crash?: boolean })[];
  /**
   * Crash one call per run at a random paused port call (with this
   * probability per run, default 0.5): it never returns, its effects so far stay.
   */
  crash?: { probability?: number };
  /** Calls run after a crash, once every other call is done: redelivery, a cron tick. */
  recover?: ExploreCall<World>[];
  /** Milliseconds after which a released call counts as blocked (default 1000). */
  stepTimeout?: number;
  /** Whether an error that is not a refusal fails the run (default true). */
  failOnError?: boolean;
  /** The zin binary (default $ZIN_BIN or zin on PATH). */
  bin?: string;
}

export interface ExploreSummary {
  runs: number;
  distinctSchedules: number;
}

export interface ScheduleStep {
  call: number;
  at: string;
  crash?: boolean;
}

/** Thrown into a call at a paused port call when the scheduler crashes it. */
export declare class Crash extends Error {}

export declare class ExploreError extends Error {
  seed?: number;
  schedule?: ScheduleStep[];
  history?: unknown[];
  report?: string;
}

export declare function explore<World>(options: ExploreOptions<World>): Promise<ExploreSummary>;
