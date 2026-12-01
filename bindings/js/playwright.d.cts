import type {
  Browser,
  BrowserContext,
  Locator,
  Page,
  PlaywrightTestArgs,
  PlaywrightTestOptions,
  PlaywrightWorkerArgs,
  PlaywrightWorkerOptions,
  Request,
  Route,
  TestInfo,
  TestType,
} from "@playwright/test";
import type { Scalar, Observed, Adapter, Awaitable, Plan, PlanOptions } from "./index.cjs";

export { Rejected } from "./index.cjs";

type BuiltIn = PlaywrightTestArgs & PlaywrightTestOptions & PlaywrightWorkerArgs & PlaywrightWorkerOptions;

export interface HermeticOptions {
  /** Seed for `Math.random` (default 1). `crypto` and `Date` are not controlled; use `clock()` for time. */
  seed?: number;
  /** Requests that may reach the network: URL prefixes, patterns or predicates. */
  allow?: (string | RegExp | ((url: string) => boolean))[];
  /** Also fail on an ungated WebSocket (Playwright 1.48+). Off by default because dev servers keep their own sockets. */
  webSockets?: boolean;
}

/**
 * Guard a page's browser context, or a context, as `hermetic` does for the
 * generated tests: `dispose()` throws if an API request (fetch, XHR, event
 * stream or beacon, and WebSocket with `webSockets`) reached no gate and no `allow` rule.
 */
export function hermetic(target: Page | BrowserContext, options?: HermeticOptions): Promise<{ dispose(): Promise<void> }>;

export interface VerifyOptions<Fixtures> extends PlanOptions {
  /** The `test` to register with: yours when you extended it with fixtures. Defaults to the one from `@playwright/test`. */
  test?: TestType<any, any>;
  /** Fixtures the factory receives; default `["page"]`. */
  fixtures?: (keyof Fixtures & string)[];
  /** Run once per canonical state a test reaches, after the observation there matches (when the adapter observes). Not run again on divergence replays. */
  onState?: (state: Plan["states"][number], page: Page, info: { id: number; testInfo: TestInfo }) => Awaitable<void>;
  /**
   * Synchronous reader evaluated in the document at DOM mutation delivery
   * boundaries. It is serialized with `toString()`, so it cannot use
   * variables from the test. Return a plain object of state fields, in the
   * plan's JSON form (arrays for sets and lists, objects for maps and records).
   */
  monitor?: () => Record<string, unknown>;
  /** Attach operation coverage for zin-verify/playwright-reporter or a merged blob report. */
  coverage?: boolean;
  /** Fail a test on an ungated API request and seed `Math.random` on every page of the test's context. The suite blocks service workers. */
  hermetic?: boolean | HermeticOptions;
  /** The suite name. */
  name?: string;
  /** How long an observation may take to match the specification, in milliseconds (default 5000). */
  observeTimeout?: number;
  /** Pause between two observations, in milliseconds (default 20). */
  observeInterval?: number;
}

export function verify<Fixtures = BuiltIn>(
  spec: string | URL,
  factory: (fixtures: Fixtures, testInfo: TestInfo) => Awaitable<Adapter>,
  options?: VerifyOptions<Fixtures>,
): Plan;

export function actionable(locator: Locator): Promise<boolean>;
export function click(locator: Locator, options?: Parameters<Locator["click"]>[0]): Promise<void>;
export function fill(locator: Locator, value: string | number, options?: Parameters<Locator["fill"]>[1]): Promise<void>;

type Response = NonNullable<Parameters<Route["fulfill"]>[0]>;
type Match = (request: Request) => boolean;

export class Gate extends Channel<Route> {
  readonly pending: number;
  readonly requests: Request[];
  request<T>(action: () => Awaitable<T>): Promise<T>;
  fulfill(response?: Response | ((request: Request) => Awaitable<Response>), match?: Match): Promise<void>;
  abort(errorCode?: string, match?: Match): Promise<void>;
  continue(overrides?: Parameters<Route["continue"]>[0], match?: Match): Promise<void>;
  dispose(): Promise<void>;
}

export function gate(
  target: Page | BrowserContext,
  url: string | RegExp | ((url: URL) => boolean),
  options?: { timeout?: number },
): Promise<Gate>;

type Scope = { page: Page; server?: Gate };
interface Button { kind: "button"; name: string; request?: boolean }
interface ResponseAction { kind: "response"; status: number }
export function button(name: string, options?: { request?: boolean }): Button;
export function oneOf<T extends string>(...values: T[]): (text: string) => T;
export function response(status: number): ResponseAction;
export function role(name: Parameters<Page["getByRole"]>[0]): (scope: Scope) => Promise<string>;
export function role<T>(name: Parameters<Page["getByRole"]>[0], parse: (text: string) => T): (scope: Scope) => Promise<T>;
export function text(selector: string): (scope: Scope) => Promise<string>;
export function text<T>(selector: string, parse: (text: string) => T): (scope: Scope) => Promise<T>;
export function testId(id: string): (scope: Scope) => Promise<string>;
export function testId<T>(id: string, parse: (text: string) => T): (scope: Scope) => Promise<T>;
export type Binding<A, S> = {
  restore?: (state: S, scope: Scope) => Awaitable<void>;
  url?: string;
  requests?: Parameters<typeof gate>[1];
  actions: { [K in keyof A]: Button | ResponseAction | ((scope: Scope, args: A[K] extends (args: infer P) => unknown ? P : never) => Awaitable<unknown>) };
  fields: { [K in keyof S]?: (scope: Scope) => Awaitable<S[K]> };
};
export function bind(config: {
  /** Put the page into a plan state for tests planned with `restore: true`. */
  restore?: { call(state: Plan["states"][number], scope: Scope): Awaitable<void> }["call"];
  url?: string;
  requests?: Parameters<typeof gate>[1];
  actions: Record<string, Button | ResponseAction | { call(scope: Scope, args: Record<string, Scalar>): Awaitable<unknown> }["call"]>;
  fields: Record<string, (scope: Scope) => Awaitable<Observed[string]>>;
}): ((fixtures: { page: Page }) => Promise<Adapter>) & { fields: string[] };

export class Channel<T> {
  constructor(name?: string);
  readonly pending: number;
  hold(value: T): void;
  take(match?: (value: T) => boolean): T;
}
export function socketFrames(page: Page, url: Parameters<Page["routeWebSocket"]>[0],
  reply?: (message: string | Buffer) => string | Buffer): Promise<{
    readonly pending: number;
    release(match?: (data: string | Buffer) => boolean): void;
  }>;
/** Pass the page or context that connects so the stream passes a hermetic guard. */
export function eventStream(target?: Page | BrowserContext): Promise<{
  readonly url: string;
  readonly pending: number;
  /** EventSource connections currently open. */
  readonly connected: number;
  hold(data: string, event?: string): void;
  release(match?: (data: string) => boolean): void;
  dispose(): Promise<void>;
}>;
/** The clock is the browser context's: every page of that context shares it. */
export function clock(page: Page, time?: Date): Promise<{ advance(milliseconds: number): Promise<void> }>;
export function navigation(page: Page): { back(): Promise<void>; forward(): Promise<void>; reload(): ReturnType<Page["reload"]> };
export function connectivity(page: Page): { offline(): Promise<void>; online(): Promise<void> };
export function actors<A extends string>(target: Browser | BrowserContext, values: Iterable<A>, options?: { hermetic?: boolean | HermeticOptions }): Promise<{
  page(actor: A): Page; dispose(): Promise<void>;
}>;

/** While a dialog is held the page's script is blocked: observe through `observe(read, whileOpen)`. */
export function dialogs(page: Page): {
  readonly pending: number;
  readonly current: Dialog | undefined;
  accept(value?: string): Promise<void>;
  dismiss(): Promise<void>;
  observe<T>(read: () => Awaitable<T>, whileOpen: (dialog: Dialog) => Awaitable<T>): () => Promise<T>;
  dispose(): Promise<void>;
};
export function permissions(context: BrowserContext, origin: string): {
  grant(name: string): Promise<void>; revoke(name: string): Promise<void>; dispose(): Promise<void>;
};
export function visibility(page: Page, hidden: boolean): Promise<void>;
/** Holds selected BroadcastChannel messages, and window messages when `windowMessages` is true (default false). */
export function messages(page: Page, options?: { windowMessages?: boolean; broadcasts?: string[] }): Promise<{
  pending(): Promise<unknown[]>; release(index?: number): Promise<void>;
}>;
