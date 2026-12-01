const { expect, test } = require("@playwright/test");
const { actors, eventStream, hermetic, navigation, connectivity, Rejected } = require("zin-verify/playwright");

test("native SSE events wait for release and keep their event name and lines", async ({ page }) => {
  const stream = await eventStream();
  try {
    const origin = new URL("/", stream.url).href;
    await page.route(origin, route => route.fulfill({ contentType: "text/html", body: "<title>SSE</title>" }));
    await page.goto(origin);
    await page.evaluate(url => new Promise(resolve => {
      const source = new EventSource(url);
      source.addEventListener("notice", event => window.notice = event.data);
      source.onopen = () => resolve();
    }), stream.url);
    stream.hold("first");
    stream.hold("two\nlines", "notice");
    stream.release(text => text.startsWith("two"));
    await expect.poll(() => page.evaluate(() => window.notice)).toBe("two\nlines");
    expect(stream.pending).toBe(1);
    expect(() => stream.release(() => false)).toThrow(Rejected);
  } finally { await stream.dispose(); }
});

test("history and connectivity actions refuse at the boundary", async ({ page }) => {
  await page.route("https://history.test/**", r => r.fulfill({ contentType: "text/html", body: "ok" }));
  await page.goto("https://history.test/");
  const nav = navigation(page);
  await page.evaluate(() => history.pushState({}, "", "/next"));
  await nav.back();
  expect(new URL(page.url()).pathname).toBe("/");
  await nav.forward();
  expect(new URL(page.url()).pathname).toBe("/next");
  await expect(nav.forward()).rejects.toThrow(Rejected);
  await nav.reload();
  const net = connectivity(page);
  await net.offline();
  await expect(net.offline()).rejects.toThrow(Rejected);
  await net.online();
});

test("an event stream passes a hermetic guard and refuses to release into a dropped connection", async ({ page }) => {
  const guard = await hermetic(page);
  const stream = await eventStream(page);
  try {
    const origin = new URL("/", stream.url).href;
    await page.route(origin, route => route.fulfill({ contentType: "text/html", body: "<title>SSE</title>" }));
    await page.goto(origin);
    await page.evaluate(url => new Promise(resolve => {
      window.source = new EventSource(url);
      window.source.onmessage = event => window.last = event.data;
      window.source.onopen = () => resolve();
    }), stream.url);
    stream.hold("kept");
    stream.release();
    await expect.poll(() => page.evaluate(() => window.last)).toBe("kept");
    stream.hold("lost");
    await page.evaluate(() => window.source.close());
    await expect.poll(() => stream.connected).toBe(0);
    expect(() => stream.release()).toThrow(/has disconnected/);
    expect(stream.pending).toBe(1);
  } finally {
    await stream.dispose();
  }
  await guard.dispose();
});

test("hermetic actors report an ungated request from their own contexts", async ({ browser }) => {
  const group = await actors(browser, ["ann", "ben"], { hermetic: true });
  const ann = group.page("ann");
  await ann.route("https://app.test/", route => route.fulfill({ contentType: "text/html", body: "ok" }));
  await ann.goto("https://app.test/");
  await ann.evaluate(() => fetch("https://api.test/whoami").catch(() => null));
  await expect(group.dispose()).rejects.toThrow("ungated API request: GET https://api.test/whoami");
});

test("message channels order native window and BroadcastChannel events", async ({ page }) => {
  const { messages } = require("zin-verify/playwright");
  const events = await messages(page, { windowMessages: true, broadcasts: ["changes"] });
  await page.route("https://messages.test/", r => r.fulfill({ contentType: "text/html", body: "<title>Messages</title>" }));
  await page.goto("https://messages.test/");
  await page.evaluate(() => {
    window.received = [];
    window.onmessage = e => received.push(e.data);
    window.receiver = new BroadcastChannel("changes");
    receiver.onmessage = e => received.push(e.data);
    window.postMessage("window", location.origin);
    new BroadcastChannel("changes").postMessage("broadcast");
  });
  await expect.poll(async () => (await events.pending()).length).toBe(2);
  const pending = await events.pending();
  await events.release(pending.indexOf("broadcast"));
  await events.release();
  expect(await page.evaluate(() => received)).toEqual(["broadcast", "window"]);
  await expect(events.release()).rejects.toThrow(Rejected);
});

test("dialog, visibility and permission changes are observable browser actions", async ({ page, context }) => {
  const { dialogs, permissions, visibility } = require("zin-verify/playwright");
  const origin = "https://events.test";
  await page.route(origin, r => r.fulfill({ contentType: "text/html", body: "<title>Events</title>" }));
  await page.goto(origin);
  const grants = permissions(context, origin);
  await grants.grant("geolocation");
  const permission = () => page.evaluate(async () => (await navigator.permissions.query({ name: "geolocation" })).state);
  expect(await permission()).toBe("granted");
  await grants.revoke("geolocation");
  expect(await permission()).not.toBe("granted");
  await grants.dispose();
  await visibility(page, true);
  expect(await page.evaluate(() => document.visibilityState)).toBe("hidden");
  await expect(visibility(page, true)).rejects.toThrow(Rejected);
  await visibility(page, false);

  const held = dialogs(page);
  const opened = page.waitForEvent("dialog");
  const answer = page.evaluate(() => prompt("name"));
  await opened;
  await held.accept("Alice");
  expect(await answer).toBe("Alice");
  await expect(held.dismiss()).rejects.toThrow(Rejected);
  await held.dispose();
  await grants.grant("geolocation");
  await grants.dispose();
  await grants.grant("geolocation");
  await Promise.all([grants.revoke("geolocation"), grants.grant("notifications")]);
  await grants.dispose();
});

test("a held dialog is observed without touching the blocked page, and the runner replays it", async ({ page }) => {
  const { runTest } = require("zin-verify");
  const { dialogs } = require("zin-verify/playwright");
  await page.setContent('<button onclick="document.querySelector(\'output\').textContent = confirm(\'Delete?\') ? \'deleted\' : \'kept\'">Delete</button><output>kept</output>');
  const plan = {
    system: "Delete", actions: [{ name: "ask", params: [] }, { name: "confirm", params: [] }],
    calls: [{ action: "ask", args: [], text: "ask" }, { action: "confirm", args: [], text: "confirm" }],
    fields: [{ name: "shown", type: { kind: "enum", values: ["kept", "asking", "deleted"] } }],
    states: [{ shown: "kept" }, { shown: "asking" }, { shown: "deleted" }], parents: [null, [0, 0], [1, 1]],
  };
  const held = dialogs(page);
  const factory = () => ({
    actions: {
      // Schedule the click: it would not return until the dialog is answered.
      ask: async () => {
        await page.evaluate(() => setTimeout(() => document.querySelector("button").click()));
        await expect.poll(() => held.pending).toBe(1);
      },
      confirm: () => held.accept(),
    },
    observe: held.observe(
      async () => ({ shown: await page.locator("output").textContent() }),
      (dialog) => ({ shown: dialog.message() === "Delete?" ? "asking" : dialog.message() }),
    ),
  });
  await runTest(plan, { name: "delete", steps: [[0, 1], [1, 2]] }, factory, { observeTimeout: 1000 });
  await held.dispose();
});
