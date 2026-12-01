const { expect, test } = require("@playwright/test");
const { hermetic } = require("zin-verify/playwright");

const ORIGIN = "http://hermetic.test/";
const page = `<!doctype html><script>
  window.draws = [Math.random(), Math.random()];
</script>`;

const serve = (target) => target.route(ORIGIN, (route) => route.fulfill({ contentType: "text/html", body: page }));

test("an ungated fetch fails the guard, a gated or allowed one does not", async ({ page: tab }) => {
  await serve(tab);
  const guard = await hermetic(tab, { allow: ["http://allowed.test/"] });
  await tab.route("http://gated.test/**", (route) => route.fulfill({ json: { ok: true } }));
  await tab.context().route("http://allowed.test/**", (route) => route.fulfill({ json: { ok: true } }));
  await tab.goto(ORIGIN);
  expect(await tab.evaluate(() => fetch("http://gated.test/x").then((r) => r.ok))).toBe(true);
  expect(await tab.evaluate(() => fetch("http://allowed.test/x").then((r) => r.ok))).toBe(true);
  await guard.dispose();

  const strict = await hermetic(tab);
  await tab.evaluate(() => fetch("http://api.test/orders").catch(() => null));
  await expect(strict.dispose()).rejects.toThrow("ungated API request: GET http://api.test/orders");
});

test("popups, beacons and WebSockets are guarded too", async ({ page: tab }) => {
  await serve(tab.context());
  const guard = await hermetic(tab);
  await tab.goto(ORIGIN);
  const [popup] = await Promise.all([tab.waitForEvent("popup"), tab.evaluate((url) => window.open(url), ORIGIN)]);
  await popup.waitForLoadState();
  await popup.evaluate(() => fetch("http://api.test/from-popup").catch(() => null));
  await expect(guard.dispose()).rejects.toThrow("http://api.test/from-popup");

  const sockets = await hermetic(tab, { webSockets: true });
  await tab.evaluate(() => new Promise((done) => {
    const socket = new WebSocket("ws://socket.test/live");
    socket.onclose = socket.onerror = () => done();
  }));
  await expect(sockets.dispose()).rejects.toThrow("WebSocket ws://socket.test/live");
});

test("Math.random is seeded on every page and motion is reduced", async ({ page: tab }) => {
  await serve(tab.context());
  const guard = await hermetic(tab, { seed: 7 });
  await tab.goto(ORIGIN);
  const first = await tab.evaluate(() => window.draws);
  await tab.reload();
  expect(await tab.evaluate(() => window.draws)).toEqual(first);
  const other = await tab.context().newPage();
  await other.goto(ORIGIN);
  expect(await other.evaluate(() => window.draws)).toEqual(first);
  expect(await other.evaluate(() => matchMedia("(prefers-reduced-motion: reduce)").matches)).toBe(true);
  await guard.dispose();
});
