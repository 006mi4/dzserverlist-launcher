import assert from "node:assert/strict";
import { test } from "node:test";
import { longVersion, shortVersion, versionGap } from "../src/version.ts";

test("version numbers as Steam sends them", () => {
  assert.equal(shortVersion(130164484), "1.30");
  assert.equal(longVersion(130164484), "1.30.164484");
  assert.equal(shortVersion(109000004), "1.09");
  for (const v of [0, 5, -1]) assert.equal(shortVersion(v), null);
});

test("only the first two parts decide", () => {
  assert.equal(versionGap({ version: 130164484 }, "1.30.164484"), null);
  assert.equal(versionGap({ version: 130164000 }, "1.30.164484"), null);
  assert.deepEqual(versionGap({ version: 129163047 }, "1.30.164484"), { server: "1.29", own: "1.30", serverNewer: false });
  assert.deepEqual(versionGap({ version: 131000001 }, "1.30.164484"), { server: "1.31", own: "1.30", serverNewer: true });
  // Unbekannt ist kein Grund zu warnen
  assert.equal(versionGap({ version: 0 }, "1.30.164484"), null);
  assert.equal(versionGap({ version: 130164484 }, null), null);
});
