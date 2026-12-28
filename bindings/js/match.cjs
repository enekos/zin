"use strict";

// Whether an observation matches the specification's state. Shared by the
// runner, in Node, and the in-page monitor, which injects these functions'
// source into the document: keep each one self-contained (no imports, no
// module-level helpers) so its text runs on its own.

/** The plan type of one entry inside `type`: a map value, record member or variant case. */
function inner(type, key) {
  switch (type?.kind) {
    case "map":
      return type.value;
    case "record":
      return type.members?.find((member) => member.name === key)?.type;
    case "variant": {
      const found = type.cases?.find((item) => item.name === key);
      return found === undefined ? undefined : { kind: "record", members: found.members };
    }
    default:
      return undefined;
  }
}

/** Whether each observed item pairs with its own expected item: a bijection (sizes already equal). */
function paired(expected, observed) {
  const owner = new Array(expected.length).fill(-1);
  const assign = (at, seen) => {
    for (let index = 0; index < expected.length; index++) {
      if (seen[index] || !same(expected[index], observed[at])) continue;
      seen[index] = true;
      if (owner[index] < 0 || assign(owner[index], seen)) {
        owner[index] = at;
        return true;
      }
    }
    return false;
  };
  return observed.every((_, at) => assign(at, new Array(expected.length).fill(false)));
}

/**
 * Whether an observed value matches the model's. A reported value must be
 * complete: a map lists exactly the expected keys and a record exactly its
 * members, at every depth. A set matches in any order with each member once,
 * whether it is reported as a `Set` or, when `type` (the field's plan type)
 * says it is a set, as an array; a list matches in order.
 */
function same(expected, observed, type) {
  if (type?.kind === "optional") type = type.value;
  if (expected === null) return observed === null || observed === undefined;
  if (Array.isArray(expected)) {
    if (observed instanceof Set) {
      if (type?.kind === "list") return false;
      return observed.size === expected.length && paired(expected, [...observed]);
    }
    if (!Array.isArray(observed) || observed.length !== expected.length) return false;
    // Array.every skips holes. Each position must be present, even for an optional element.
    for (let i = 0; i < observed.length; i++) {
      if (!Object.hasOwn(observed, i)) return false;
    }
    if (type?.kind === "set") return paired(expected, observed);
    return observed.every((item, index) =>
      same(expected[index], item, type?.kind === "list" ? type.element : undefined),
    );
  }
  if (typeof expected === "object") {
    if (observed === null || typeof observed !== "object" || Array.isArray(observed) || observed instanceof Set) {
      return false;
    }
    const keys = Object.keys(observed);
    return (
      keys.length === Object.keys(expected).length &&
      keys.every((key) => Object.hasOwn(expected, key) && same(expected[key], observed[key], inner(type, key)))
    );
  }
  return expected === observed;
}

module.exports = { inner, paired, same };
