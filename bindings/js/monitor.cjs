// This function runs in the document. MutationObserver samples at mutation
// delivery boundaries, including changes while the runner is waiting to settle.
// A sampled field must equal the state's value as strictly as observe() must:
// complete maps and records, lists in order, sets in any order but each once.
function install(read, types) {
  let allowed = [];
  let failure;
  function inner(type, key) {
    if (type?.kind === "map") return type.value;
    if (type?.kind === "record") return type.members?.find((member) => member.name === key)?.type;
    if (type?.kind === "variant") {
      const found = type.cases?.find((item) => item.name === key);
      return found && { kind: "record", members: found.members };
    }
    return undefined;
  }
  function same(expected, value, type) {
    if (type?.kind === "optional") type = type.value;
    if (expected === null) return value === null || value === undefined;
    if (Array.isArray(expected)) {
      if (!Array.isArray(value) || value.length !== expected.length) return false;
      if (type?.kind === "set") {
        const key = (item) => JSON.stringify(item);
        const wanted = new Set(expected.map(key));
        return new Set(value.map(key)).size === value.length && value.every((item) => wanted.has(key(item)));
      }
      return value.every((item, index) => same(expected[index], item, type?.kind === "list" ? type.element : undefined));
    }
    if (typeof expected === "object") {
      if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
      const keys = Object.keys(value);
      return keys.length === Object.keys(expected).length &&
        keys.every((key) => Object.hasOwn(expected, key) && same(expected[key], value[key], inner(type, key)));
    }
    return value === expected;
  }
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

// A navigation replaces the document and with it the observer.
const replaced = (error) => /context was destroyed|Target (page, context or browser )?(has been )?closed|navigat/i.test(String(error?.message ?? error));

/**
 * `read` is serialized into the page, so it cannot close over test variables.
 * After a navigation the monitor is installed again in the new document;
 * changes during the navigation itself are not sampled.
 */
async function monitor(page, read, fields = []) {
  const types = Object.fromEntries(fields.map((field) => [field.name, field.type ?? null]));
  const source = `(${install.toString()})((${read.toString()}), ${JSON.stringify(types)})`;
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

module.exports = { monitor };
