// Sample data from the design canvas.
//
// * Advice: shown while farm-api can't be reached (offline, FR-17).
// * Weather and fields: shown under demo sign-in, which has no server. Signed in, they come from
//   GET /v1/fields/{id}/weather and GET /v1/farms/{farm_id}/fields.
import type { FeedItem } from "./api";

export type WeatherCondition = "clear" | "partly_cloudy" | "cloudy" | "rain" | "storm";

export type Weather = {
  temp_c: number;
  condition: WeatherCondition;
  humidity_pct: number;
  wind_kmh: number;
  /** Whole days with no rain in the forecast; 0 when rain comes within a day. */
  dry_days: number;
  /** Hours until rain, 0 when it is raining now. Absent when the forecast has no rain. */
  rain_in_hours?: number;
};

export type FieldSummary = {
  field_id: string;
  /** The farm it is on; the sample fields have none. */
  farm_id?: string;
  name: string;
  crop: string;
  stage: string;
  area_ha: number;
  /** Null until the field has a reading. */
  soil_moisture_pct: number | null;
  /** Bottom of the target moisture range for this crop and stage. */
  target_min_pct: number;
};

export type MoistureTone = "danger" | "warning" | "success";

/** Below target is dry; within 3 points above it is getting close; otherwise fine. */
export function moistureTone(field: {
  soil_moisture_pct: number;
  target_min_pct: number;
}): MoistureTone {
  if (field.soil_moisture_pct < field.target_min_pct) return "danger";
  if (field.soil_moisture_pct < field.target_min_pct + 3) return "warning";
  return "success";
}

export const SAMPLE_WEATHER: Weather = {
  temp_c: 31,
  condition: "partly_cloudy",
  humidity_pct: 64,
  wind_kmh: 9,
  dry_days: 3,
};

/** Route id of the sample advice, which has no decision on the server. */
export const SAMPLE_ADVICE_ID = "sample";

export function sampleAdvice(now = Date.now()): FeedItem {
  return {
    created_at: new Date(now - 2 * 60_000).toISOString(),
    field_id: "33333333-3333-3333-3333-333333333301",
    decision_id: "", // empty = sample: there is nothing on the server to accept
    title: "Water North paddy now",
    reason: "Soil moisture is 18%, below the 25% target. No rain is forecast for 3 days.",
    confidence: 0.92,
    status: "new",
    kind: "irrigation",
    litres: 1200,
    minutes: 40,
  };
}

export const SAMPLE_FIELDS: FieldSummary[] = [
  {
    field_id: "33333333-3333-3333-3333-333333333301",
    name: "North paddy",
    crop: "Rice",
    stage: "Tillering",
    area_ha: 2.1,
    soil_moisture_pct: 18,
    target_min_pct: 25,
  },
  {
    field_id: "33333333-3333-3333-3333-333333333302",
    name: "River plot",
    crop: "Rice",
    stage: "Heading",
    area_ha: 1.4,
    soil_moisture_pct: 34,
    target_min_pct: 25,
  },
  {
    field_id: "33333333-3333-3333-3333-333333333303",
    name: "Vegetable garden",
    crop: "Chili",
    stage: "Flowering",
    area_ha: 0.3,
    soil_moisture_pct: 24,
    target_min_pct: 22,
  },
];

export function sampleField(fieldId: string): FieldSummary | undefined {
  return SAMPLE_FIELDS.find((f) => f.field_id === fieldId);
}

/** Today at the given clock time, or `daysAgo` days before. */
function at(hour: number, minute: number, daysAgo = 0, now = new Date()): string {
  const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - daysAgo, hour, minute);
  return d.toISOString();
}

// ---- Screen 3 · Advice detail -------------------------------------------------------------
// The feed carries only title, reason and confidence. The reasoning, moisture history and guard
// results live in decision_log (inputs, guard_result), which farm-api does not serve yet.

export type ReasonTone = "danger" | "warning" | "water";

export type Reason = {
  icon: "water-outline" | "sunny-outline" | "rainy-outline" | "bug-outline";
  tone: ReasonTone;
  /** Bold opening, then the rest of the sentence. */
  lead: string;
  rest: string;
};

export type AdviceDetail = {
  reasons: Reason[];
  /** Hourly soil moisture (percent), oldest first, ending now. */
  moisture_24h: number[];
  target_pct: number;
  /** Safety guard rules that passed (tech spec §3.6). */
  checks: string[];
};

export const SAMPLE_ADVICE_DETAIL: AdviceDetail = {
  reasons: [
    {
      icon: "water-outline",
      tone: "danger",
      lead: "Soil moisture is 18%.",
      rest: "Rice at tillering needs 25–35%.",
    },
    {
      icon: "sunny-outline",
      tone: "warning",
      lead: "No rain for 3 days",
      rest: "and highs of 34°C will dry it further.",
    },
  ],
  moisture_24h: [
    27.2, 27.1, 26.9, 26.8, 26.6, 26.4, 26.1, 25.8, 25.4, 25.0, 24.5, 24.0, 23.5, 23.0, 22.5, 22.0,
    21.4, 20.9, 20.4, 19.9, 19.4, 19.0, 18.6, 18.3, 18.0,
  ],
  target_pct: 25,
  checks: ["Under daily water limit", "Sensor data 4 min old", "No rain in next 12 h"],
};

// ---- Screen 4 · Field detail --------------------------------------------------------------
// GET /v1/fields/{id}/state gives moisture, thresholds, daily limit and automation; it is used
// when farm-api answers. Devices, water used, soil temperature and decisions have no route yet.

export type Device = {
  device_id: string;
  name: string;
  kind: "soil" | "valve" | "weather";
  online: boolean;
  /** Null for a paired device that has not reported yet. */
  last_seen: string | null;
  /** Percent; null for a device on mains power. */
  battery_pct: number | null;
  valve_open?: boolean;
};

export type DecisionStatus = "waiting" | "accepted" | "done" | "dismissed";

export type DecisionSummary = {
  decision_id: string;
  title: string;
  decided_at: string;
  confidence: number;
  status: DecisionStatus;
  reviewed_by_agronomist?: boolean;
};

export type FieldDetail = {
  target_max_pct: number;
  water_today_l: number;
  max_litres_day: number;
  soil_temp_c: number;
  automation_enabled: boolean;
  auto_threshold: number;
  moisture_24h: number[];
  devices: Device[];
  decisions: DecisionSummary[];
};

/** Below this battery level a device needs a new battery soon. */
export const LOW_BATTERY_PCT = 20;

export function sampleFieldDetail(fieldId: string, now = new Date()): FieldDetail {
  const minutesAgo = (m: number) => new Date(now.getTime() - m * 60_000).toISOString();
  const north = fieldId === SAMPLE_FIELDS[0]?.field_id;
  const field = sampleField(fieldId);
  const moisture = field?.soil_moisture_pct ?? 25;

  return {
    target_max_pct: field?.crop === "Chili" ? 32 : 35,
    water_today_l: north ? 0 : 450,
    max_litres_day: field?.crop === "Chili" ? 800 : north ? 4000 : 3000,
    soil_temp_c: 28,
    automation_enabled: false,
    auto_threshold: 0.85,
    moisture_24h: north
      ? SAMPLE_ADVICE_DETAIL.moisture_24h
      : Array.from({ length: 25 }, (_, i) => moisture + 2 - i * 0.08),
    devices: north
      ? [
          {
            device_id: "44444444-4444-4444-4444-444444444401",
            name: "Soil sensor A",
            kind: "soil",
            online: true,
            last_seen: minutesAgo(4),
            battery_pct: 82,
          },
          {
            device_id: "44444444-4444-4444-4444-444444444402",
            name: "Soil sensor B",
            kind: "soil",
            online: true,
            last_seen: minutesAgo(11),
            battery_pct: 14,
          },
          {
            device_id: "44444444-4444-4444-4444-444444444403",
            name: "Valve 1",
            kind: "valve",
            online: true,
            last_seen: minutesAgo(2),
            battery_pct: null,
            valve_open: false,
          },
        ]
      : [
          {
            device_id: `${fieldId.slice(0, -2)}a1`,
            name: "Soil sensor A",
            kind: "soil",
            online: true,
            last_seen: minutesAgo(6),
            battery_pct: 67,
          },
        ],
    decisions: north
      ? [
          {
            decision_id: "sample",
            title: "Water 1,200 L",
            decided_at: at(6, 12, 0, now),
            confidence: 0.92,
            status: "waiting",
          },
          {
            decision_id: "sample-2",
            title: "Wait — rain expected",
            decided_at: at(7, 40, 1, now),
            confidence: 0.88,
            status: "accepted",
          },
          {
            decision_id: "sample-3",
            title: "Water 900 L",
            decided_at: at(6, 5, 3, now),
            confidence: 0.9,
            status: "done",
            reviewed_by_agronomist: true,
          },
          {
            decision_id: "sample-4",
            title: "Water 1,000 L",
            decided_at: at(6, 20, 5, now),
            confidence: 0.86,
            status: "done",
          },
        ]
      : [
          {
            decision_id: `${fieldId}-d1`,
            title: "Water 900 L",
            decided_at: at(6, 30, 1, now),
            confidence: 0.9,
            status: "done",
          },
        ],
  };
}

// ---- Screen 5 · Pest scan -----------------------------------------------------------------
// POST /v1/fields/{id}/photos and /v1/jobs/{id} (FR-13) are not built yet.

export type ScanResult = {
  /** Top causes, most likely first; `pct` adds up to at most 100. */
  causes: { name: string; pct: number }[];
  /** Reports of the same problem near the farm this week (outbreaks_by_region). */
  outbreak?: { farms: number; pest: string };
  steps: string[];
};

export const SAMPLE_SCAN: ScanResult = {
  causes: [
    { name: "Rice blast", pct: 81 },
    { name: "Brown spot", pct: 12 },
    { name: "Nutrient shortage", pct: 4 },
  ],
  outbreak: { farms: 3, pest: "rice blast" },
  steps: [
    "Remove the worst affected leaves.",
    "Hold extra nitrogen fertilizer this week.",
    "Ask your agronomist before you spray.",
  ],
};

// ---- Screen 6 · Alerts --------------------------------------------------------------------
// farm-notify sends these as push and SMS (FR-12); there is no route to list them yet.

export type AlertCategory = "weather" | "fields" | "devices";

export type SevereWeather = {
  title: string;
  steps: string[];
  sent_at: string;
  by_sms: boolean;
  fields_affected: number;
};

export type SampleAlert = {
  id: string;
  category: AlertCategory;
  icon: "battery" | "done";
  title: string;
  /** Shown before the time, e.g. the field name. */
  detail: string;
  at: string;
};

export function sampleSevereWeather(now = new Date()): SevereWeather {
  return {
    title: "Heat wave Thursday: up to 38°C",
    steps: ["Water before 07:00, not at midday.", "Shade chili seedlings in the vegetable garden."],
    sent_at: at(5, 50, 0, now),
    by_sms: true,
    fields_affected: SAMPLE_FIELDS.length,
  };
}

export function sampleAlerts(now = new Date()): SampleAlert[] {
  return [
    {
      id: "battery-b",
      category: "devices",
      icon: "battery",
      title: "Soil sensor B battery at 14%",
      detail: "North paddy",
      at: at(18, 30, 1, now),
    },
    {
      id: "watering-river",
      category: "fields",
      icon: "done",
      title: "Watering finished: River plot",
      detail: "885 of 900 L delivered",
      at: at(7, 5, 1, now),
    },
  ];
}
