const { readFileSync } = require("node:fs");
const { report } = require("./coverage.cjs");

// Playwright delivers the same attachments to a local reporter and merge-reports.
module.exports = class ZinReporter {
  constructor() { this.records = []; }
  onTestEnd(test, result) {
    // Count only a test's final attempt: a failure that a retry follows is not the outcome.
    const retried = result.status !== "passed" && result.status !== "skipped" && result.retry < test.retries;
    if (retried) return;
    for (const attachment of result.attachments) {
      if (attachment.name !== "zin-coverage") continue;
      const json = attachment.body ?? readFileSync(attachment.path);
      this.records.push({ source: test.parent.titlePath().slice(0, -1).join("/"), record: JSON.parse(json) });
    }
  }
  onEnd() { report(this.records); }
};
