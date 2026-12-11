// Real async code, run concurrently under many schedules: the history of
// each run must be explained by the specification, in which rejecting is one
// atomic step.
import { test } from "node:test";
import assert from "node:assert/strict";
import { explore, ExploreError } from "../explore.js";

const spec = new URL("./reject.zin", import.meta.url);

class Refused extends Error {
  constructor(message) {
    super(message);
    this.name = "Refused";
  }
}

// An in-memory table with async access, like a repository.
function repository() {
  const rows = new Map([["app-1", { rejected: false }]]);
  return {
    async get(id) {
      return { ...rows.get(id) };
    },
    async update(id, patch) {
      rows.set(id, { ...rows.get(id), ...patch });
    },
    // UPDATE ... WHERE rejected = false RETURNING id
    async rejectIfOpen(id) {
      const row = rows.get(id);
      if (row.rejected) return false;
      rows.set(id, { ...row, rejected: true });
      return true;
    },
  };
}

function mailer() {
  const sent = [];
  return {
    sent,
    async send(to) {
      sent.push(to);
    },
  };
}

// Reads, decides, then writes: two recruiters can both reject.
const buggy = {
  async reject({ repo, mail }) {
    const app = await repo.get("app-1");
    if (app.rejected) throw new Refused("already rejected");
    await repo.update("app-1", { rejected: true });
    await mail.send("candidate");
  },
};

// The check and the write are one statement.
const fixed = {
  async reject({ repo, mail }) {
    if (!(await repo.rejectIfOpen("app-1"))) throw new Refused("already rejected");
    await mail.send("candidate");
  },
};

function options(service, extra = {}) {
  return {
    spec,
    setup: (gate) => ({
      repo: gate.wrap("repo", repository()),
      mail: gate.wrap("mail", mailer()),
    }),
    calls: ["anna", "ben"].map((who) => ({
      action: "reject",
      args: [who],
      run: (world) => service.reject(world),
    })),
    observe: async (world) => ({ emails: world.mail.sent.length }),
    ...extra,
  };
}

test("random schedules find the double rejection email", async () => {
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
  // Anna runs to completion before Ben starts: no race, no bug.
  await explore(options(buggy, { schedule: [0, 0, 0, 0, 1, 1] }));
});
