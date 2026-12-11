// Real async code, run concurrently under many schedules: the history of
// each run must be explained by the specification, in which redeeming a
// coupon is one atomic step.
import { test } from "node:test";
import assert from "node:assert/strict";
import { explore, ExploreError } from "../explore.js";

const spec = new URL("./coupon.zin", import.meta.url);

class Refused extends Error {
  constructor(message) {
    super(message);
    this.name = "Refused";
  }
}

// An in-memory table with async access, like a repository.
function repository() {
  const rows = new Map([["coupon-1", { redeemed: false }]]);
  return {
    async get(id) {
      return { ...rows.get(id) };
    },
    async update(id, patch) {
      rows.set(id, { ...rows.get(id), ...patch });
    },
    // UPDATE ... WHERE redeemed = false RETURNING id
    async redeemIfUnused(id) {
      const row = rows.get(id);
      if (row.redeemed) return false;
      rows.set(id, { ...row, redeemed: true });
      return true;
    },
  };
}

function ledger() {
  const credits = [];
  return {
    credits,
    async credit(client) {
      credits.push(client);
    },
  };
}

// Reads, decides, then writes: two clients can both redeem.
const buggy = {
  async redeem({ repo, books }, client) {
    const coupon = await repo.get("coupon-1");
    if (coupon.redeemed) throw new Refused("already redeemed");
    await repo.update("coupon-1", { redeemed: true });
    await books.credit(client);
  },
};

// The check and the write are one statement.
const fixed = {
  async redeem({ repo, books }, client) {
    if (!(await repo.redeemIfUnused("coupon-1"))) throw new Refused("already redeemed");
    await books.credit(client);
  },
};

function options(service, extra = {}) {
  return {
    spec,
    setup: (gate) => ({
      repo: gate.wrap("repo", repository()),
      books: gate.wrap("books", ledger()),
    }),
    calls: ["alice", "bob"].map((client) => ({
      action: "redeem",
      args: [client],
      run: (world) => service.redeem(world, client),
    })),
    observe: async (world) => ({ credits: world.books.credits.length }),
    ...extra,
  };
}

test("random schedules find the coupon redeemed twice", async () => {
  await assert.rejects(explore(options(buggy, { runs: 50 })), (error) => {
    assert.ok(error instanceof ExploreError);
    assert.match(error.message, /not explained by any order the specification accepts/);
    assert.match(error.message, /replay with \{ schedule: \[/);
    return true;
  });
});

test("PCT finds it too", async () => {
  await assert.rejects(explore(options(buggy, { runs: 50, strategy: "pct", depth: 2 })), ExploreError);
});

test("the fixed implementation passes every schedule", async () => {
  const result = await explore(options(fixed, { runs: 60 }));
  assert.equal(result.runs, 60);
  assert.ok(result.distinctSchedules > 1, `${result.distinctSchedules} schedules`);
});

test("a reported schedule replays the failure", async () => {
  let schedule;
  await assert.rejects(explore(options(buggy, { runs: 50 })), (error) => {
    schedule = error.schedule.map((step) => step.call);
    return true;
  });
  await assert.rejects(explore(options(buggy, { schedule })), ExploreError);
});

test("a sequential schedule of the buggy code is explained", async () => {
  // Alice runs to completion before Bob starts: no race, no bug.
  await explore(options(buggy, { schedule: [0, 0, 0, 0, 1, 1] }));
});
