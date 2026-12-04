// Field and device setup (FR-02, FR-03): boundary area, device QR codes and the planting date.
// Pure functions only, so `npm test` can check them outside React Native.

import type { ApiDevice, Field } from "./api";
import type { Device, FieldSummary } from "./sample-data";

/** `[longitude, latitude]` in degrees, as farm-api stores a boundary (GeoJSON order). */
export type Point = [number, number];

export type DeviceKind = ApiDevice["kind"];

/** A device that has not reported for this long shows as offline. */
export const ONLINE_WITHIN_MIN = 30;

const EARTH_RADIUS_M = 6_371_008.8;

/**
 * Area in hectares of the ring through `points`: the shoelace formula on a local flat projection,
 * the same as farm-api's, so the app shows what the server will store.
 */
export function ringAreaHa(points: Point[]): number {
  if (points.length < 3) return 0;
  const lat0 = points.reduce((sum, [, lat]) => sum + lat, 0) / points.length;
  const kx = EARTH_RADIUS_M * Math.cos((lat0 * Math.PI) / 180);
  const xy = points.map(
    ([lon, lat]) =>
      [((lon * Math.PI) / 180) * kx, ((lat * Math.PI) / 180) * EARTH_RADIUS_M] as const
  );
  let twice = 0;
  xy.forEach(([x1, y1], i) => {
    const [x2, y2] = xy[(i + 1) % xy.length];
    twice += x1 * y2 - x2 * y1;
  });
  return Math.abs(twice) / 2 / 10_000;
}

/** Distance in metres between two points (equirectangular: fine at field scale). */
export function distanceM([lon1, lat1]: Point, [lon2, lat2]: Point): number {
  const rad = Math.PI / 180;
  const x = (lon2 - lon1) * rad * Math.cos(((lat1 + lat2) / 2) * rad);
  const y = (lat2 - lat1) * rad;
  return Math.hypot(x, y) * EARTH_RADIUS_M;
}

/**
 * A corner walked to with GPS. Refused when it is within `minGapM` of the previous corner (a
 * double tap, or GPS noise while standing still), so the outline is not full of tiny steps.
 */
export function addCorner(corners: Point[], next: Point, minGapM = 3): Point[] {
  const last = corners.at(-1);
  if (last && distanceM(last, next) < minGapM) return corners;
  return [...corners, next];
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const KINDS: readonly DeviceKind[] = ["soil", "valve", "weather"];

function asKind(raw: unknown): DeviceKind | null {
  return typeof raw === "string" && (KINDS as readonly string[]).includes(raw.toLowerCase())
    ? (raw.toLowerCase() as DeviceKind)
    : null;
}

/**
 * The device in a QR code. Accepts JSON `{"device_id": "…", "kind": "soil"}`, a link
 * `aifarming://device/<id>?kind=valve`, or the bare id (then `kind` is null and the farmer picks
 * it). Null when the code is not a device.
 */
export function parseDeviceQr(text: string): { device_id: string; kind: DeviceKind | null } | null {
  const raw = text.trim();
  if (UUID.test(raw)) return { device_id: raw.toLowerCase(), kind: null };
  if (raw.startsWith("{")) {
    try {
      const v = JSON.parse(raw) as { device_id?: unknown; kind?: unknown };
      if (typeof v.device_id === "string" && UUID.test(v.device_id)) {
        return { device_id: v.device_id.toLowerCase(), kind: asKind(v.kind) };
      }
    } catch {
      // Not JSON after all.
    }
    return null;
  }
  const link = /^aifarming:\/\/device\/([0-9a-f-]{36})(?:\?kind=([a-z]+))?$/i.exec(raw);
  if (link && UUID.test(link[1])) {
    return { device_id: link[1].toLowerCase(), kind: asKind(link[2]) };
  }
  return null;
}

/** `YYYY-MM-DD` if `text` is a real date no later than `today` and at most 2 years before it. */
export function plantingDate(text: string, today = new Date()): string | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text.trim());
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const date = new Date(Date.UTC(y, mo - 1, d));
  if (date.getUTCFullYear() !== y || date.getUTCMonth() !== mo - 1 || date.getUTCDate() !== d) {
    return null;
  }
  const end = Date.UTC(today.getFullYear(), today.getMonth(), today.getDate());
  const start = Date.UTC(today.getFullYear() - 2, today.getMonth(), today.getDate());
  const t = date.getTime();
  return t <= end && t >= start ? text.trim() : null;
}

/** "tillering" → "Tillering": farm-api keeps crop and stage labels in lower case. */
export function label(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1).replace(/_/g, " ");
}

/** A field from farm-api as a row of the field list. */
export function toFieldSummary(field: Field): FieldSummary {
  return {
    field_id: field.field_id,
    farm_id: field.farm_id,
    name: field.name,
    crop: label(field.crop),
    stage: label(field.stage),
    area_ha: Math.round(field.area_ha * 100) / 100,
    soil_moisture_pct: field.soil_moisture === null ? null : Math.round(field.soil_moisture),
    target_min_pct: field.thresholds.moisture_low ?? 0,
  };
}

/** A paired device from farm-api as a row of the devices card. */
export function toDevice(device: ApiDevice, name: string, now = new Date()): Device {
  const seen = device.last_seen ? Date.parse(device.last_seen) : Number.NaN;
  return {
    device_id: device.device_id,
    name,
    kind: device.kind,
    online: now.getTime() - seen <= ONLINE_WITHIN_MIN * 60_000,
    last_seen: device.last_seen,
    battery_pct: device.battery === null ? null : Math.round(device.battery),
  };
}
