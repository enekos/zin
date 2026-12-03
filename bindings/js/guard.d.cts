export type GuardValue = number | boolean | string;
export type GuardArgs = Record<string, GuardValue> | GuardValue[];

export interface GuardAction {
  name: string;
  params: string[];
  actor?: string;
}

export interface AllowedCall {
  action: string;
  args: GuardValue[];
  text: string;
}

export interface Divergence {
  kind: "refusal" | "outcome" | "state";
  action?: string;
  args?: unknown;
  message: string;
  mode: "enforce" | "shadow";
  system: string;
}

export interface GuardOptions {
  mode?: "enforce" | "shadow";
  classify?: (action: string, args: any) => GuardArgs;
  rejects?: (error: unknown) => boolean;
  onDivergence?: (divergence: Divergence) => void;
  unmodeled?: "refuse" | "pass";
  wasm?: Uint8Array | ArrayBuffer | string | URL;
}

/**
 * A specification file or URL, its text, or its files; or, with no
 * WebAssembly, a conformance plan covering transitions: `{ plan }` holds the
 * parsed plan or a path to a plan or a specification, and a `.json` path is a
 * plan.
 */
export type GuardSpec =
  | string
  | URL
  | { source: string }
  | { entry: string; files: Record<string, string> }
  | { plan: string | URL | object };

export declare class GuardRefusal extends Error {
  action: string;
  args: unknown;
}

export declare class GuardError extends Error {
  kind: string;
}

export declare class Guard {
  readonly mode: "enforce" | "shadow";
  readonly system: string;
  readonly actions: Map<string, GuardAction>;
  readonly state: Record<string, unknown>;
  allows(action: string, args?: unknown): { allowed: boolean; reason?: string };
  allowed(actor?: string): AllowedCall[];
  tools(actor?: string): string[];
  record(action: string, args?: unknown, accepted?: boolean): Divergence | undefined;
  confirm(observed: Record<string, unknown>): Divergence | undefined;
  run<A, R>(action: string, args: A, call: (args: A) => R): R;
  wrap<T extends Record<string, unknown>>(tools: T): T;
  reset(): void;
  close(): void;
}

export declare function guard(spec: GuardSpec, options?: GuardOptions): Guard;
