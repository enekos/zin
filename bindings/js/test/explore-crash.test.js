// Crash injection: a request dies at a port call, the broker redelivers it.
// Deleting first and publishing second loses the event when the process
// dies in between, unless the retry publishes again.
import { test } from "node:test";
import assert from "node:assert/strict";
import { explore, ExploreError } from "../explore.js";

const spec = new URL("./account.zin", import.meta.url);

class Refused extends Error {
  constructor(message) {
    super(message);
    this.name = "Refused";
  }
}

function world(gate) {
  const rows = new Set(["account-1"]);
  const published = [];
  return {
    rows,
    published,
    repo: gate.wrap("repo", {
      async delete(id) {
        return rows.delete(id);
      },
    }),
    bus: gate.wrap("bus", {
      async publish(event) {
        published.push(event);
      },
    }),
  };
}

// The retry finds nothing to delete, calls it done, and acks.
async function buggy({ repo, bus }) {
  if (!(await repo.delete("account-1"))) throw new Refused("not found");
  await bus.publish("account-deleted");
}

// The retry publishes again: the event carries the id, not the row.
async function fixed({ repo, bus }) {
  await repo.delete("account-1");
  await bus.publish("account-deleted");
}

function options(handler, extra = {}) {
  const remove = { action: "delete_account", run: (w) => handler(w) };
  return {
    spec,
    setup: world,
    calls: [remove],
    recover: [remove],
    crash: { probability: 1 },
    observe: (w) => ({ stored: w.rows.has("account-1"), announced: w.published.length > 0 }),
    runs: 40,
    ...extra,
  };
}

test("a crash between delete and publish loses the event", async () => {
  await assert.rejects(explore(options(buggy)), (error) => {
    assert.ok(error instanceof ExploreError);
    assert.match(error.message, /\(crash\)/);
    assert.match(error.message, /crash: true/);
    return true;
  });
});

test("publishing again on retry survives every crash point", async () => {
  const result = await explore(options(fixed));
  assert.ok(result.distinctSchedules >= 2, `${result.distinctSchedules} schedules`);
});

test("a crash schedule replays", async () => {
  // Start, delete, then crash at the publish; the retry starts and is refused.
  await assert.rejects(
    explore(options(buggy, { schedule: [0, 0, { call: 0, crash: true }, 1, 1] })),
    ExploreError,
  );
});
