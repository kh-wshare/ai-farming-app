/// <reference types="node" />
// Run with `npm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import { rainOutlook } from "./weather.ts";

test("the rain line says how long it stays dry, or when rain comes", () => {
  assert.deepEqual(rainOutlook({ dry_days: 2 }), {
    key: "weather.noRainDays",
    params: { days: 2 },
  });
  assert.deepEqual(rainOutlook({ dry_days: 1, rain_in_hours: 30 }), { key: "weather.noRainDay" });
  assert.deepEqual(rainOutlook({ dry_days: 0, rain_in_hours: 5 }), {
    key: "weather.rainIn",
    params: { hours: 5 },
  });
  assert.deepEqual(rainOutlook({ dry_days: 0, rain_in_hours: 0 }), { key: "weather.rainNow" });
  assert.deepEqual(
    rainOutlook({ dry_days: 0 }),
    { key: "weather.noRain" },
    "a short forecast with no rain in it"
  );
});
