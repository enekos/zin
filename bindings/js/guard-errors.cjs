"use strict";

/** A call the specification refuses, thrown before the call runs. */
class GuardRefusal extends Error {
  constructor(action, args, reason) {
    super(reason);
    this.name = "GuardRefusal";
    this.action = action;
    this.args = args;
  }
}

/** A request the monitor could not answer: an unknown action, a bad argument. */
class GuardError extends Error {
  constructor(kind, message) {
    super(message);
    this.name = "GuardError";
    this.kind = kind;
  }
}

module.exports = { GuardError, GuardRefusal };
