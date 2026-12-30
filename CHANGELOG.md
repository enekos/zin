# Changelog

## Unreleased

- `given name: Type` declares a constant and `given name is value` gives its
  value: a number, an enum value, a set, a map, a record or a list that rules
  read like a state field and no step can change. A file that holds only types
  and given values needs no `system` heading, so data extracted from another
  system can be included beside the rules written for it; it is part of the
  fingerprint like any include. New codes: `given.missing`, `given.value`.
  In Rust, `Spec::givens` holds them.

- `each step ensures P` states a rule about change. P reads the state before
  the step through `previous` and the state after it otherwise.
  `each step of X ensures P` and `each step except X ensures P` restrict it to
  some actions. `(previous m)[k]` reads the old map at the key `k` has after the
  step.
- In a component, step rules and `never take` now follow a local action even
  when a shared action elsewhere has the same name.
- In Rust, `Property::scope` says whose steps a property considers. It replaces
  `Property::actors` and `Property::actions`. Exhaustive matches must handle `PropertyKind::Step` and `Expr::Previous`.

- A quantifier over a set or a list now has the limits of one over a type: its
  variable cannot be named like a state field, which it used to hide, and
  nested quantifiers may visit at most 10 million combinations. Four nested
  over a large set could run without end.

- In Rust, `Graph::out`, `Graph::target` and `Verification::state` panic when
  the graph has no such state. They used to answer as if it had no steps and no
  values.

- `zin <command> --help` (or `-h`, or `zin help <command>`) prints that
  command's usage instead of `unknown option --help`.

- `zin linearize` needs far less memory when many calls never returned or
  returned `unknown`: 2,000 such calls took 4.7 GB and now take 4 MB. It also
  visits fewer states, so it can explain a wrong history on which it used to
  reach `--search-limit`.

## 0.10.1 — 2026-12-28

- The JavaScript runner and the page monitor reject an observed list or set
  with a missing element, such as `new Array(1)`. The empty slot used to
  match any expected value, so a broken implementation could pass.

- The compiler limits expressions to 64 nested operands after expanding
  definitions. It reports an error for deeper chains of definitions or
  operators that could overflow the stack.

- A property header such as `always` or `can reach` with no indented
  conditions below it is an error. It used to add zero properties, so a lost
  indent made the check pass without checking anything.

- `zin trace` and `zin linearize` exit 2 when the log holds no events or
  calls. An empty file from a broken recorder used to pass.

- A field named `assume` can be assigned with either `becomes` or
  `goes from … to …` alongside a fairness clause.

## 0.10.0 — 2026-12-22

- `zin refine OLD NEW` compares two finite models and prints the shortest
  sequence of calls on which their acceptance or observable state differs.
  `--field` and `--action` map renamed fields and actions.

- Fixed three checks that could pass a violated property: comparing a value
  with members to an enum-valued expression, `or else` around a quantifier over
  interchangeable values, and an enumeration case with members named after an
  interchangeable value (now refused).
- Exploration stops with a limit error once the reachable states hold 256
  million values in all. Nested quantifiers may visit at most 10 million
  combinations of values.

- JSON input is read strictly: repeated object keys, leading zeros, bare
  decimal points and raw control characters are errors. Whole numbers written
  as `1.0` or `1e3` are integers. A trace or history line may hold 16 MiB.
- A declared type may hold at most 4096 values and nest 64 levels deep.
- `zin init` refuses action and parameter names it cannot write as code,
  escapes the specification's file name in every framework and renames
  JavaScript reserved words in generated adapters.
- `zin check --fix --format json` keeps standard output to one JSON document.
- A field or parameter may be named `include`. Diagrams and reports escape
  `;`, `#`, backticks and line breaks in names.

- `zin verify SPEC FILE --against REVISION` checks changed obligations against
  a verified state set. `--out` issues a standalone certificate for the revision.
  `--format json` reports work per claim and action as `safety-report/1`.
- `zin prove SPEC --backend lean` checks state invariants over mathematical
  integers. Use `--format lean` to inspect and recheck the resulting theorems.
- `zin check SPEC --certificate FILE` and `zin verify SPEC FILE` produce
  and check finite safety certificates for scalar state invariants.
- A certificate whose header is rejected now says whether the format, the
  specification or the state count disagrees. `--certificate` and `--out`
  refuse an existing path before running the check.

- `zin audit <spec> --assumptions` shows which fairness promises each progress
  property needs, including alternative sufficient sets and the loops that
  appear when promises are removed. Use `--format json` for `assumptions/1`.

## 0.9.0 — 2026-12-11

- Channels: `channel <name> of <type>` declares a message broker's promise
  (`holds at most <n>`, `delivers each message exactly once | at least once |
  at most once`, `in order | in any order`). `send <message> to <channel>`
  publishes; `receive <message> from <channel>` is the handler. The checker
  explores every delivery the promise allows through generated actions
  (`deliver_<channel>`, `redeliver_<channel>`, `lose_<channel>`), so
  duplicate, reordered and lost messages are found like any other bug.
  Examples: `examples/ledger.zin`, `examples/status-events.zin`.
- `l.remove(x)` removes the first item of a list equal to `x`.
- Java support is removed: the JUnit 5 binding (`bindings/junit`), its
  Maven pilot, `zin init junit` and `Framework::Junit` are gone. Python,
  JavaScript/TypeScript, Go and Rust remain.
- `zin-verify/explore` runs real async calls concurrently, pauses each at its
  wrapped port calls, chooses the order (`random`, or `pct` with a depth),
  and checks every run's history with `zin linearize`. A failure names the
  seed and a replayable schedule. A call that stays busy past `stepTimeout`
  counts as blocked (a row lock held by a paused call), so `SELECT … FOR
  UPDATE` code is explored without deadlocking the scheduler. `crash`
  kills one call per run at a paused port call and `recover` runs the
  world's retries afterwards (redelivery, a cron tick), which finds
  commit-then-publish losses.
- `zin linearize spec.zin history.jsonl` checks a concurrent history: each
  call is logged when it starts (`{"call":id,"action":...}`) and when it
  returns (`{"return":id,"outcome":...}`), and the check searches for one
  order that respects real time and that the specification accepts with the
  reported outcomes (Wing–Gong search with Lowe's memoisation). Calls that
  never returned, or returned with `"outcome":"unknown"`, may or may not have
  taken effect. `"key"` splits a history into independent instances, one
  per entity; `{"final":{...}}` lines compare the end state. On failure it
  prints the longest order that agrees and why no remaining call fits.
  Rust: `check_history`, `check_history_reader`, `HistoryReport`.
- `zin check --require-inductive` exits 1 if a specification has no ordinary safety properties or their conjunction fails induction. Text and JSON include the induction result.

## 0.8.0 — 2026-12-03

- Agents: actors, actor-restricted properties and a runtime guard.
  - `action draft by agent` names who takes an action; plans record it and
    `zin trace` checks an event's `actor` against it.
  - `A alone can reach P`, `from any state A alone can reach P` and
    `A alone can never cause P`: whenever P starts to hold, someone other than
    A has acted since it last held. Unknown actors are `actor.unknown`.
  - Actor fairness: `assume human eventually acts if it stays enabled` (or
    `... if enabled infinitely often`) promises that the actor takes one of
    its enabled actions, not any particular one. Fairness is checked over
    groups of calls; a fair action is the one-call case.
  - Step properties: `never take X, Y when P` rules out actions in the states
    where P holds, with no ghost field to record the last step.
  - `known violation: <property>` records a finding: the check passes while
    the property fails, prints the shortest run that shows it (also
    `known_violations` in `check/1` JSON and a section in `zin report`), and
    fails once the property holds.
  - `zin-verify/guard` runs the monitor in WebAssembly beside live code:
    enforce or shadow mode, `wrap` for tool registries, `tools(actor)` to mask
    what the model is offered, `classify` for argument abstraction.
  - Rust: `Monitor` (`allows`, `record`, `allowed`, `confirm`) now backs
    `zin trace`; `parse_sources` loads a specification and its includes from
    memory; `value_json` is public.
  - `examples/agents/`: tool approvals with a kill switch and the lethal
    trifecta, and a subagent handoff.
  - The Zed grammar parses all of the above.
- One-line installer: `curl -fsSL https://raw.githubusercontent.com/enekos/zin/main/install.sh | sh`
  picks the right release archive, verifies it against `SHA256SUMS` and
  installs to `~/.local/bin` (`--version`, `--to`). Releases add static musl
  Linux builds, attach `install.sh`, run each native binary before
  publishing and install the published release on Linux and macOS.
- Browser verification (`zin-verify/playwright`):
  - `bind()` maps actions to accessible buttons and gated responses and
    fields to `role`, `testId`, `text(css)` or functions; CSS text fields are
    read in one browser command, and runs of refused calls are checked at once
    through `refusals()`.
  - `hermetic` fails a test on an ungated fetch, XHR, event stream or beacon
    from any page of its context (WebSockets with `webSockets: true`), seeds
    `Math.random` and turns off motion; `coverage` with
    `zin-verify/playwright-reporter` counts model operations across shards.
  - Channels for WebSocket frames, SSE, the clock, history, connectivity,
    actors, dialogs, permissions, visibility and window/BroadcastChannel
    messages; `monitor` samples DOM fields between observations and `onState`
    probes each canonical state.
  - Steps and divergence reports point at the action's declaration
    (`action_locations` in CLI plans).
- `zin types <spec>` emits TypeScript declarations for an adapter, covering
  records, optional values, sets, lists and variants.
- `zin plan --restore` starts tours at the states they cover for adapters
  with `restore(state)`. Such plans carry `restore: true` and declare
  `plan/2` when a test has `from`; a restored divergence is replayed from the
  initial state to tell a wrong `restore()` from a wrong implementation.
- `zin init playwright <spec> --url URL` scaffolds a binding from a live page,
  and `zin doctor <spec> --binding FILE` diagnoses one (exit 1 findings,
  2 setup problems).
- zin-verify is published to npm only after the release workflow succeeds.
- Breaking (Rust API): `PlanTest` has a new public field `from`, so struct
  literals need it; `PlanOptions` and `Plan` gain `restore`.

## 0.7.0 — 2026-11-30

- Breaking: a revised grammar replaces the original one; there is no
  compatibility mode, so 0.6 specifications need porting. The
  [language reference](docs/language.md) has every form, and the shipped
  examples and plans are migrated. The main changes:
  - Declarations: `balance: 0..20 initially 0` on one line; records and
    variants may put one member or case per line.
  - Expressions read left to right: `orders[c].status`, `p in inside`,
    `job matches running` (also on a plain `one of`), and methods
    `size() first() last() rest() add(x) remove(x) union(x) difference(x)
    append(x) remove_all(x)`. `has`, `with`, `without`, `X of Y`, `equals`
    and `==`/`!=`/`=`/`!` are gone; the operators say what to write instead.
  - Actions: `only when` replaces `requires`; `x goes from a to b` is a
    guarded transition; fairness is
    `assume each call eventually runs if it stays enabled` (or
    `... if enabled infinitely often`).
  - Properties: `can reach`, `from any state can reach` and `must reach`
    are distinct; `whenever ... must reach ...` is a response.
  - Scenarios: `expect refusal of call(...)` replaces `reject`.
  - Composition: one `system` with a `component` per owner of state;
    `share send(...) between A and B` declares a synchronized action and
    each participant binds its parameters in `on send(...)`. Private actions
    may reuse a name, whole-system plans qualify collisions and projected
    plans keep local names.
  - A field can no longer share a name with an enum case.
- Bindings emit refusal steps as `expect refusal of ...` in pasteable
  scenarios.
- Fix: a map literal keyed by an interchangeable type could give its keys
  different values (`load becomes {ann: 0, ben: 0, cid: 2}`), which singles
  values out. Symmetry reduction then explored the wrong representatives:
  `zin check` could pass a specification that `--symmetry off` rejects, or
  print a counterexample that was not a real run. Such literals are now a
  specification error, in `initially`, actions and properties alike.
- Breaking: a field an adapter observes must be complete. An observed map
  lists every key, a record every member, a variant its case and that case's
  members, at every depth; to observe less, leave the whole field out. Before,
  `observe()` returning `{}` for a map, record or variant matched any value, so
  an implementation that reported nothing passed. A native set now matches
  only with each member once (`zin.Set{"ann", "ann"}` no longer matches
  `[ann, ben]`) and is a mismatch for a list field. The same rule applies in
  every runner (Rust, Python, JavaScript, Go, JUnit) and in `zin trace`.
- Fix: a map literal whose entries have different types
  (`{ka: 1, kb: nothing}`, `{ka: idle, kb: run with {n: 2}}`) was laid out
  with each entry in its own width, so values landed in the wrong keys:
  assignments stored the wrong map, comparisons with it were wrong, and
  `initially` rejected valid values. Each entry now takes the map's value
  layout.
- A counterexample found on symmetry representatives that does not replay as
  a real run is no longer printed. The check is repeated on the full state
  space, with a note.

## 0.6.0 — 2026-11-26

- `zin check --inductive` asks whether the `always` and `never` properties
  together are an inductive invariant: whether every call from any
  well-typed state where they hold, reachable or not, leads to a state where
  they hold again. When they are not, it shows the first counterexample to
  induction (a state, a call and the property it breaks or the fault it
  raises), which points at the `always` that is missing. The result is
  informational: exit code 0 either way. `check/1` gains an `inductive`
  object. Rust: `check_induction`, `Induction`.
- Suggested fixes. An unknown name suggests the closest declared name of a
  kind that fits where it stands, and the text output shows the corrected
  line. This covers fields, maps, record members, parameters, enum values
  (quoted or not), `true`/`false`/`nothing`, named types, map keys in
  literals, and actions and parameters in scenarios. A missing `include`
  suggests the closest `.zin` file next to it. `zin check --fix` applies
  every suggestion that is the only one for its error. `check/1` errors gain
  a `fixes` list; Rust has `Error::fixes`, `Fix` and `Error::report`.
- `zin explain <code>` explains every diagnostic code with a failing
  specification, its exact output and a fix; `zin explain` lists the codes.
  The pages are `docs/errors/<code>.md`, and the test suite runs each
  example. Text output of an error with a code finer than its kind ends with
  `= see: zin explain <code>`. Rust: `explanation`, `explanations`.
- `read or else default`: the read, or the default where reading it finds no
  value: an optional that is nothing (`left of lease or else 0`), a case
  without the member (`attempt of job or else 0`) or an empty list (`first of
  queue or else ping`, `rest of queue or else []`). It binds more tightly than
  arithmetic, the default is evaluated only when used, and only absence falls
  back: overflow and division by zero still fault. A read that can never be
  absent is an error. Symmetry reduction stays on for quantifiers whose reads
  have defaults.
- `zin check` notes each read that can find no value and that no earlier
  condition guards (`lease is not nothing`, `job is running`, `queue is not
  []`, `length of queue > 0`, ...), with the guard and the default to write.
  `check/1` lists them under `unguarded_reads` with the code
  `read.unguarded`; Rust: `Verification::unguarded`.
- Rust API: `ast::Expr::OrElse`.
- One plan format, `plan/1`, for every specification. It carries records,
  nested maps, optional values, sets, lists and enumerations with members, and
  always records `sources`, `component`, the planning options and their
  `defaults`. Every runner accepts exactly `plan/1`, and the schema requires
  every key `zin plan` writes. Earlier releases are not listed here; their
  history lives in the git tags.
