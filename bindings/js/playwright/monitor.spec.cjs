const { test, expect } = require("@playwright/test");
const { runTest } = require("zin-verify");
const { monitor } = require("../monitor.cjs");

test("a monitor catches a flicker between two matching observations", async ({ page }) => {
  const plan = {
    system: "Counter", actions: [{ name: "add", params: [] }],
    calls: [{ action: "add", args: [], text: "add" }],
    states: [{ count: 0 }, { count: 1 }], parents: [null, [0, 0]],
  };
  const item = { name: "counter", steps: [[0, 1]] };
  const read = () => ({ count: Number(document.querySelector("output").value) });
  const factory = async () => {
    await page.setContent("<output>0</output>");
    return { actions: { add: () => page.evaluate(async () => {
      const output = document.querySelector("output");
      output.value = 9;
      await new Promise(resolve => requestAnimationFrame(resolve));
      output.value = 1;
    }) }, observe: () => page.evaluate(read) };
  };
  await runTest(plan, item, factory);
  await expect(runTest(plan, item, factory, { monitor: () => monitor(page, read) }))
    .rejects.toThrow(/intermediate observation .*"count":9/);
});

test("a monitor compares fields as strictly as observe()", async ({ page }) => {
  const fields = [
    { name: "tags", type: { kind: "set", values: ["a", "b"] } },
    { name: "lit", type: { kind: "map", keys: ["hall", "room"], value: { kind: "boolean" } } },
  ];
  const state = { tags: ["a", "b"], lit: { hall: false, room: true } };
  const probe = async (body) => {
    await page.setContent(`<script>window.value = ${JSON.stringify(body)}</script><output></output>`);
    const watch = await monitor(page, () => window.value, fields);
    const message = await watch.allow([state]);
    await watch.dispose();
    return message;
  };
  expect(await probe({ tags: ["b", "a"], lit: { hall: false, room: true } })).toBeUndefined();
  expect(await probe({ tags: ["a"] })).toMatch(/outside pre- and post-state/);
  expect(await probe({ tags: ["a", "a"] })).toMatch(/outside pre- and post-state/);
  expect(await probe({ lit: { hall: false } })).toMatch(/outside pre- and post-state/);
  expect(await probe({ colour: "red" })).toMatch(/'colour' is not a state field/);
});

test("a monitor survives a navigation and samples the new document", async ({ page }) => {
  await page.route("http://app.test/**", (route) =>
    route.fulfill({ contentType: "text/html", body: `<output>${new URL(route.request().url()).searchParams.get("n")}</output>` }));
  await page.goto("http://app.test/?n=0");
  const fields = [{ name: "count", type: { kind: "integer", min: 0, max: 9 } }];
  const watch = await monitor(page, () => ({ count: Number(document.querySelector("output").textContent) }), fields);
  expect(await watch.allow([{ count: 0 }])).toBeUndefined();
  await page.goto("http://app.test/?n=1");
  expect(await watch.allow([{ count: 1 }])).toBeUndefined();
  await page.evaluate(() => { document.querySelector("output").textContent = "7"; });
  expect(await watch.allow([{ count: 1 }])).toMatch(/"count":7/);
  await page.goto("http://app.test/?n=2");
  await watch.dispose();
});
