/// <reference types="node" />
// Run with `npm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import type { Field } from "./api.ts";
import {
  addCorner,
  parseDeviceQr,
  plantingDate,
  type Point,
  ringAreaHa,
  toDevice,
  toFieldSummary,
} from "./field-setup.ts";

/** About 100 m × 100 m near Phnom Penh: 1 ha, as in farm-api's geo tests. */
function hectare(): Point[] {
  const [lon, lat] = [104.92, 11.56];
  const dlat = 100 / 111_195;
  const dlon = dlat / Math.cos((lat * Math.PI) / 180);
  return [
    [lon, lat],
    [lon + dlon, lat],
    [lon + dlon, lat + dlat],
    [lon, lat + dlat],
  ];
}

test("ringAreaHa matches farm-api's area for a hectare, either way round", () => {
  assert.ok(Math.abs(ringAreaHa(hectare()) - 1) < 0.01);
  assert.ok(Math.abs(ringAreaHa(hectare().reverse()) - 1) < 0.01);
  assert.equal(ringAreaHa(hectare().slice(0, 2)), 0);
});

test("addCorner skips a corner within 3 m of the last one", () => {
  const [a, b] = hectare();
  let corners = addCorner([], a);
  corners = addCorner(corners, [a[0] + 0.00001, a[1]]); // about 1 m away
  assert.equal(corners.length, 1);
  corners = addCorner(corners, b);
  assert.deepEqual(corners, [a, b]);
});

test("parseDeviceQr reads JSON, links and bare ids", () => {
  const id = "4B1D7C3E-0F2A-4C55-9E21-7A6B5C4D3E2F";
  const lower = id.toLowerCase();
  assert.deepEqual(parseDeviceQr(id), { device_id: lower, kind: null });
  assert.deepEqual(parseDeviceQr(` {"device_id":"${id}","kind":"Valve"} `), {
    device_id: lower,
    kind: "valve",
  });
  assert.deepEqual(parseDeviceQr(`aifarming://device/${id}?kind=soil`), {
    device_id: lower,
    kind: "soil",
  });
  assert.deepEqual(parseDeviceQr(`{"device_id":"${id}","kind":"pump"}`), {
    device_id: lower,
    kind: null,
  });
  for (const bad of ["https://example.com", "{not json", '{"device_id":"nope"}', ""]) {
    assert.equal(parseDeviceQr(bad), null, bad);
  }
});

test("plantingDate accepts real dates up to today, back two years", () => {
  const today = new Date(2026, 11, 4);
  assert.equal(plantingDate("2026-11-20", today), "2026-11-20");
  assert.equal(plantingDate("2026-12-04", today), "2026-12-04");
  for (const bad of ["2026-12-05", "2024-12-03", "2026-02-30", "20-11-2026", "soon"]) {
    assert.equal(plantingDate(bad, today), null, bad);
  }
});

test("toFieldSummary labels crop and stage, and keeps a missing reading missing", () => {
  const field = {
    field_id: "f1",
    farm_id: "farm1",
    name: "River plot",
    crop: "rice",
    stage: "early_tillering",
    area_ha: 1.234,
    soil_moisture: null,
    thresholds: {},
  } as unknown as Field;
  assert.deepEqual(toFieldSummary(field), {
    field_id: "f1",
    farm_id: "farm1",
    name: "River plot",
    crop: "Rice",
    stage: "Early tillering",
    area_ha: 1.23,
    soil_moisture_pct: null,
    target_min_pct: 0,
  });
  const read = { ...field, soil_moisture: 24.6, thresholds: { moisture_low: 25 } };
  assert.equal(toFieldSummary(read).soil_moisture_pct, 25);
  assert.equal(toFieldSummary(read).target_min_pct, 25);
});

test("toDevice is online only after a recent report", () => {
  const now = new Date("2026-12-04T10:00:00Z");
  const device = (last_seen: string | null) =>
    toDevice(
      { device_id: "d1", kind: "soil", last_seen, battery: 81.6, firmware: null },
      "Soil sensor",
      now
    );
  assert.equal(device("2026-12-04T09:45:00Z").online, true);
  assert.equal(device("2026-12-04T09:15:00Z").online, false);
  assert.equal(device(null).online, false);
  assert.equal(device(null).battery_pct, 82);
});
