const { inner, paired, same } = require("./match.cjs");

// This function runs in the document. MutationObserver samples at mutation
// delivery boundaries, including changes while the runner is waiting to settle.
// A sampled field must equal the state's value as strictly as observe() must,
// so the page gets the runner's own matcher (match.cjs) as source text.
function install(read, types) {
  let allowed = [];
  let failure;
  function matches(actual, state) {
    return Object.keys(actual).every((field) =>
      Object.hasOwn(state, field) && same(state[field], actual[field], types[field]));
  }
  function sample() {
    if (failure || !allowed.length) return;
    try {
      const actual = read();
      if (!actual || Object.getPrototypeOf(actual) !== Object.prototype || !Object.keys(actual).length) {
        throw new Error("monitor must return a nonempty plain object of state fields");
      }
      const known = Object.keys(types).length > 0;
      const unknown = known ? Object.keys(actual).find((field) => !Object.hasOwn(types, field)) : undefined;
      if (unknown !== undefined) throw new Error(`'${unknown}' is not a state field of the specification`);
      if (!allowed.some((state) => matches(actual, state))) {
        failure = `intermediate observation ${JSON.stringify(actual)} outside pre- and post-state`;
      }
    } catch (error) { failure = `monitor: ${error.message}`; }
  }
  const observer = new MutationObserver(sample);
  observer.observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
  return {
    allow(states) {
      sample();
      allowed = states;
      sample();
      return failure;
    },
    stop() { observer.disconnect(); },
  };
}

/** The expression that installs the monitor in a document, matcher included. */
function script(read, fields = []) {
  const types = Object.fromEntries(fields.map((field) => [field.name, field.type ?? null]));
  const matcher = [inner, paired, same].map(String).join("\n");
  return `(() => { ${matcher}\nreturn (${install.toString()})((${read.toString()}), ${JSON.stringify(types)}); })()`;
}

// A navigation replaces the document and with it the observer.
const replaced = (error) => /context was destroyed|Target (page, context or browser )?(has been )?closed|navigat/i.test(String(error?.message ?? error));

/**
 * `read` is serialized into the page, so it cannot close over test variables.
 * After a navigation the monitor is installed again in the new document;
 * changes during the navigation itself are not sampled.
 */
async function monitor(page, read, fields = []) {
  const source = script(read, fields);
  let handle = await page.evaluateHandle(source);
  return {
    async allow(states) {
      try {
        return await handle.evaluate((observer, states) => observer.allow(states), states);
      } catch (error) {
        if (!replaced(error)) throw error;
        await handle.dispose().catch(() => {});
        await page.waitForLoadState("domcontentloaded");
        handle = await page.evaluateHandle(source);
        return handle.evaluate((observer, states) => observer.allow(states), states);
      }
    },
    async dispose() {
      try {
        await handle.evaluate((observer) => observer.stop());
      } catch (error) {
        if (!replaced(error)) throw error;
      } finally {
        await handle.dispose().catch(() => {});
      }
    },
  };
}

module.exports = { monitor, script };
