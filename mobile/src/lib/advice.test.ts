/// <reference types="node" />
// Run with `npm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  adviceLook,
  adviceTitle,
  asksToWater,
  notAutomaticBecause,
  reasons,
  timeuuidTime,
  toDecisionSummary,
} from "./advice.ts";
import type { DecisionDetail, DecisionView } from "./api.ts";

const n = (x: number) => x.toLocaleString("en");

test("each action has its own icon, and only 'water now' asks to water", () => {
  const icons = new Set(
    (["irrigate", "auto", "wait"] as const).map((action) => adviceLook({ action }).icon)
  );
  assert.equal(icons.size, 3);
  assert.equal(adviceLook({ action: "wait" }).tone, "success");
  assert.equal(adviceLook({ kind: "pest" }).icon, "bug-outline", "older items: by kind");
  assert.equal(adviceLook({ action: "agronomist" }).label, "advice.action.agronomist");
  assert.equal(
    adviceLook({ action: "pruning" as never, kind: "pest" }).icon,
    "bug-outline",
    "an action this app does not know: by kind"
  );
  assert.equal(asksToWater({ action: "irrigate" }), true);
  assert.equal(asksToWater({ action: "auto" }), false);
  assert.equal(asksToWater({ action: "wait" }), false);
  assert.equal(asksToWater({}), true, "older irrigation items keep their button");
});

test("titles are in the farmer's language, older items keep the server's", () => {
  assert.deepEqual(adviceTitle({ action: "irrigate", litres: 1099.6, title: "x" }, n), {
    key: "advice.waterNow",
    params: { litres: "1,100" },
  });
  assert.deepEqual(adviceTitle({ action: "wait", title: "x" }, n), { key: "advice.noWater" });
  assert.equal(
    adviceTitle({ action: "agronomist", title: "Skip watering today" }, n),
    "Skip watering today"
  );
  assert.equal(adviceTitle({ title: "Water now: 900 L" }, n), "Water now: 900 L");
  assert.equal(
    adviceTitle({ action: "weather", title: "Heavy rain in 9 h" }, n),
    "Heavy rain in 9 h"
  );
});

test("severe weather has its own look and asks for no watering", () => {
  const look = adviceLook({ action: "weather" });
  assert.equal(look.label, "advice.action.weather");
  assert.equal(look.icon, "thunderstorm");
  assert.equal(asksToWater({ action: "weather" }), false);
});

test("a pest nearby has its own look, keeps the server's title and asks for no watering", () => {
  const look = adviceLook({ action: "outbreak" });
  assert.deepEqual(look, { icon: "bug", tone: "warning", label: "advice.action.outbreak" });
  assert.equal(
    adviceTitle({ action: "outbreak", title: "Stem borer reported nearby" }, String),
    "Stem borer reported nearby"
  );
  assert.equal(asksToWater({ action: "outbreak" }), false);
});

function detail(over: Partial<DecisionDetail> = {}): DecisionDetail {
  return {
    decision_id: "2351eb2a-ef83-11f1-a5de-ca053ee957ea",
    decided_at: "2026-12-04T01:36:33Z",
    kind: "irrigate",
    action: "irrigate",
    litres: 1100,
    confidence: 0.9,
    reason: "Soil is dry",
    model_version: "baseline-1",
    guard: "automation_off",
    checks_passed: ["daily_water_cap", "rain_forecast", "stale_data"],
    feedback: null,
    rain_12h_mm: 0.2,
    water_used_today: 0,
    field_id: "f1",
    title: "Water now: 1100 L",
    status: "new",
    target: { low: 25, high: 35 },
    moisture_24h: [
      { at: "2026-12-04T00:00:00Z", pct: 19 },
      { at: "2026-12-04T01:00:00Z", pct: 18.4 },
    ],
    ...over,
  };
}

test("reasons come from the decision's numbers", () => {
  assert.deepEqual(reasons(detail()), [
    {
      icon: "water-outline",
      tone: "danger",
      lead: { key: "advice.reason.moisture", params: { percent: 18 } },
      rest: { key: "advice.reason.target", params: { low: 25, high: 35 } },
    },
    { icon: "sunny-outline", tone: "warning", lead: { key: "advice.reason.noRain" } },
  ]);
  const wet = reasons(detail({ rain_12h_mm: 6, water_used_today: 450, moisture_24h: [] }));
  assert.equal(wet.length, 2, "no moisture line without readings");
  assert.deepEqual(wet[0]?.lead, { key: "advice.reason.rain", params: { mm: 6 } });
  assert.deepEqual(wet[1]?.lead, { key: "advice.reason.watered", params: { litres: 450 } });
});

test("why advice was not automatic", () => {
  assert.equal(notAutomaticBecause(detail()), "advice.notAuto.automation_off");
  assert.equal(notAutomaticBecause(detail({ action: "auto", guard: "automate" })), null);
  assert.equal(notAutomaticBecause(detail({ action: "wait", guard: "not_an_action" })), null);
});

test("history rows: status from the answer, time from the id", () => {
  const view: DecisionView = { ...detail(), decided_at: null };
  const row = toDecisionSummary(view, "Water now: 1,100 L");
  assert.equal(row.status, "waiting");
  assert.equal(row.decided_at, "2026-12-04T01:36:33.752Z");
  assert.equal(toDecisionSummary({ ...view, feedback: "reject" }, "").status, "dismissed");
  assert.equal(toDecisionSummary({ ...view, action: "auto" }, "").status, "done");
});

test("timeuuidTime reads the time in a version-1 UUID", () => {
  assert.equal(timeuuidTime("2351eb2a-ef83-11f1-a5de-ca053ee957ea"), "2026-12-04T01:36:33.752Z");
  assert.equal(timeuuidTime("4b1d7c3e-0f2a-4c55-9e21-7a6b5c4d3e2f"), null, "version 4");
  assert.equal(timeuuidTime("not an id"), null);
});
