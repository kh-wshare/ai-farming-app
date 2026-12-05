/// <reference types="node" />
// Run with `npm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import { alertCategory } from "./alerts.ts";

test("valve alerts are device alerts; advice is left to the feed", () => {
  assert.equal(alertCategory({ kind: "valve", severity: "severe" }), "devices");
  assert.equal(alertCategory({ kind: "advice", severity: "normal" }), null);
  assert.equal(alertCategory({ kind: "", severity: "severe" }), "devices", "sent before V011");
  assert.equal(alertCategory({ kind: "", severity: "normal" }), null, "advice before V011");
  assert.equal(alertCategory({ kind: "outbreak", severity: "normal" }), "fields", "a newer kind");
});

test("severe weather alerts go under Weather", () => {
  assert.equal(alertCategory({ kind: "weather", severity: "severe" }), "weather");
  assert.equal(alertCategory({ kind: "outbreak", severity: "normal" }), "fields");
});
