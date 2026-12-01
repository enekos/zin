const { Channel } = require("./channels.cjs");
const { Rejected } = require("./index.cjs");

/**
 * Holds native dialogs until the test answers them. While one is open the
 * page's script is blocked, so anything that reads the page (evaluate,
 * locators) waits for the answer: wrap the adapter's observation with
 * `observe(read, whileOpen)` so it reports the open dialog instead.
 */
function dialogs(page) {
  const channel = new Channel("dialog");
  const hold = dialog => channel.hold(dialog);
  page.on("dialog", hold);
  return {
    get pending() { return channel.pending; },
    /** The oldest unanswered dialog, if any. */
    get current() { return channel.held[0]; },
    async accept(value) { await channel.take().accept(value); },
    async dismiss() { await channel.take().dismiss(); },
    observe(read, whileOpen) {
      return async () => (channel.pending ? whileOpen(channel.held[0]) : read());
    },
    async dispose() {
      page.off("dialog", hold);
      while (channel.pending) await channel.take().dismiss();
    },
  };
}

/** Own permission overrides for an isolated test context. */
function permissions(context, origin) {
  const granted = new Set();
  let queue = Promise.resolve();
  async function apply(name, enable) {
    if (granted.has(name) === enable) throw new Rejected();
    const next = new Set(granted);
    if (enable) next.add(name);
    else next.delete(name);
    // Start from the browser's defaults. Context overrides accumulate grants.
    await context.clearPermissions();
    try {
      await context.grantPermissions([...next], { origin });
    } catch (error) {
      await context.grantPermissions([...granted], { origin });
      throw error;
    }
    if (enable) granted.add(name);
    else granted.delete(name);
  }
  // One change at a time: each clears and regrants the whole set.
  const change = (name, enable) => {
    const result = queue.then(() => apply(name, enable));
    queue = result.catch(() => {});
    return result;
  };
  return {
    grant: name => change(name, true),
    revoke: name => change(name, false),
    dispose: () => {
      const result = queue.then(async () => {
        granted.clear();
        await context.clearPermissions();
      });
      queue = result.catch(() => {});
      return result;
    },
  };
}

/** Simulate the Page Visibility API in the current document. */
async function visibility(page, hidden) {
  const changed = await page.evaluate(hidden => {
    if (document.hidden === hidden) return false;
    Object.defineProperties(document, {
      hidden: { configurable: true, value: hidden },
      visibilityState: { configurable: true, value: hidden ? "hidden" : "visible" },
    });
    document.dispatchEvent(new Event("visibilitychange"));
    return true;
  }, hidden);
  if (!changed) throw new Rejected("document already has that visibility");
}

// Installed before application listeners. Retain the original receiver, source,
// origin and transferred ports when a held message is delivered.
function interceptMessages({ windowMessages, broadcasts, key }) {
  const queue = [];
  const released = new WeakSet();
  function hold(event) {
    if (released.has(event)) return;
    event.stopImmediatePropagation();
    queue.push([event.currentTarget, event]);
  }
  if (windowMessages) window.addEventListener("message", hold, true);
  if (broadcasts.length) {
    const Native = window.BroadcastChannel;
    window.BroadcastChannel = class extends Native {
      constructor(name) {
        super(name);
        if (broadcasts.includes(this.name)) this.addEventListener("message", hold, true);
      }
    };
  }
  window[key] = {
    inspect: () => queue.map(([, event]) => event.data),
    release(index) {
      if (index < 0 || index >= queue.length) return false;
      const [target, source] = queue.splice(index, 1)[0];
      const event = new MessageEvent("message", {
        data: source.data, origin: source.origin, source: source.source,
        ports: [...source.ports], lastEventId: source.lastEventId,
      });
      released.add(event);
      target.dispatchEvent(event);
      return true;
    },
  };
}

/**
 * Window messages are held only with `windowMessages: true`: libraries
 * schedule work through window.postMessage, and holding those stalls them.
 */
async function messages(page, { windowMessages = false, broadcasts = [] } = {}) {
  const key = "__zin_browser_messages__";
  await page.addInitScript(interceptMessages, { windowMessages, broadcasts, key });
  return {
    pending: () => page.evaluate(key => window[key].inspect(), key),
    async release(index = 0) {
      if (!Number.isInteger(index)) throw new TypeError("message index must be an integer");
      if (!await page.evaluate(([key, index]) => window[key].release(index), [key, index])) {
        throw new Rejected("no matching message is waiting");
      }
    },
  };
}

module.exports = { dialogs, permissions, visibility, messages };
