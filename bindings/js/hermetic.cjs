// Install before the adapter navigates or registers gates. The guard is a
// context route, and Playwright consults page routes before context routes,
// so requests a gate handles never reach it. Every page of the context is
// covered, including popups and pages the adapter opens later.
const API = new Set(["fetch", "xhr", "eventsource", "ping"]);

function allowed(allow, url) {
  return allow.some((rule) =>
    typeof rule === "function" ? rule(url) : rule instanceof RegExp ? rule.test(url) : url.startsWith(rule),
  );
}

function prepare(initial) {
  let value = initial >>> 0;
  Math.random = () => {
    value = (Math.imul(value, 1664525) + 1013904223) >>> 0;
    return value / 2 ** 32;
  };
  const sheet = new CSSStyleSheet();
  sheet.replaceSync("*, *::before, *::after { animation: none !important; transition: none !important; }");
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}

/**
 * Fails the test on any API request (fetch, XHR, event stream or beacon, and
 * WebSocket with `webSockets: true`) that no gate or `allow` rule handles, seeds `Math.random`, and
 * turns off CSS animations, transitions and motion. Takes a page or a
 * browser context.
 */
async function hermetic(target, options = {}) {
  if (!target) throw new Error("hermetic replay needs the page fixture or a browser context");
  const seed = options.seed ?? 1;
  if (!Number.isSafeInteger(seed)) throw new Error("hermetic seed must be an integer");
  const allow = options.allow ?? [];
  if (!Array.isArray(allow)) throw new Error("hermetic allow must be an array of URL prefixes, RegExps or predicates");
  const context = typeof target.context === "function" ? target.context() : target;
  let unexpected;
  const guard = async (route) => {
    const request = route.request();
    if (!API.has(request.resourceType()) || allowed(allow, request.url())) return route.fallback();
    unexpected ??= `${request.method()} ${request.url()}`;
    await route.abort("blockedbyclient");
  };
  const sockets = async (socket) => {
    if (allowed(allow, socket.url())) return socket.connectToServer();
    unexpected ??= `WebSocket ${socket.url()}`;
    await socket.close({ code: 1008, reason: "ungated WebSocket" });
  };
  const motion = (page) => page.emulateMedia({ reducedMotion: "reduce" }).catch(() => {});
  await context.addInitScript(prepare, seed);
  await Promise.all(context.pages().map(motion));
  context.on("page", motion);
  await context.route("**/*", guard);
  // Dev servers keep their own sockets (Vite's HMR, for one), so WebSockets are guarded only on request.
  if (options.webSockets) {
    if (typeof context.routeWebSocket !== "function") throw new Error("hermetic webSockets needs Playwright 1.48 or later");
    await context.routeWebSocket(/.*/, sockets);
  }
  return {
    async dispose() {
      context.off("page", motion);
      await context.unroute("**/*", guard).catch(() => {});
      if (unexpected) throw new Error(`ungated API request: ${unexpected}`);
    },
  };
}

module.exports = { hermetic };
