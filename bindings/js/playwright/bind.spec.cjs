const { join } = require("node:path");
const { expect, test } = require("@playwright/test");
const { check } = require("zin-verify");
const { bind, button, oneOf, response, role, text } = require("zin-verify/playwright");

const SPEC = join(__dirname, "../../../examples/editor.zin");
const ORIGIN = "http://bound.test/";
const PATIENCE = { observeTimeout: 300 };

const serve = (page) => page.route(`${ORIGIN}**`, (route) => route.fulfill({ path: join(__dirname, "editor.html") }));
const config = (fields) => ({
  url: ORIGIN, requests: "**/api/quantity",
  actions: {
    increase: button("More"), decrease: button("Less"), save: button("Save", { request: true }),
    server_ok: response(204), server_fails: response(500),
  },
  fields,
});

test("a binding reads CSS text fields together and conforms", async ({ page }) => {
  await serve(page);
  const evaluations = [];
  const counted = new Proxy(page, {
    get(target, key) {
      const value = Reflect.get(target, key);
      if (key === "evaluate") return (...args) => (evaluations.push(args[1]), value.apply(target, args));
      return typeof value === "function" ? value.bind(target) : value;
    },
  });
  const factory = bind(config({
    draft: text('[data-testid="draft"]', Number),
    saved: text('[data-testid="saved"]', Number),
    status: role("status", oneOf("idle", "saving", "failed")),
  }));
  await check(SPEC, () => factory({ page: counted }), PATIENCE);
  expect(evaluations.length).toBeGreaterThan(0);
  expect(evaluations.every((selectors) => Array.isArray(selectors) && selectors.length === 2)).toBe(true);
});

test("a text field that matches two elements is an error, a missing one waits for the locator", async ({ page }) => {
  await serve(page);
  const ambiguous = bind(config({ draft: text("output, span", Number) }));
  await expect(check(SPEC, () => ambiguous({ page }), PATIENCE)).rejects.toThrow(/ambiguous text field: output, span/);
  const missing = bind(config({ draft: text("#absent", Number) }));
  const adapter = await missing({ page });
  await page.evaluate(() => setTimeout(() => {
    const late = document.createElement("p");
    late.id = "absent";
    late.textContent = "0";
    document.body.append(late);
  }, 50));
  expect(await adapter.observe()).toEqual({ draft: 0 });
  await adapter.teardown();
});

test("a binding passes restore through with its scope", async ({ page }) => {
  await serve(page);
  const seen = [];
  const factory = bind({ ...config({ draft: text('[data-testid="draft"]', Number) }), restore: (state, scope) => {
    seen.push([state, scope.page === page, typeof scope.server?.fulfill]);
  } });
  const adapter = await factory({ page });
  await adapter.restore({ draft: 2, saved: 0, status: "idle" });
  expect(seen).toEqual([[{ draft: 2, saved: 0, status: "idle" }, true, "function"]]);
  await adapter.teardown();
  expect((await bind(config({}))({ page })).restore).toBeFalsy();
});
