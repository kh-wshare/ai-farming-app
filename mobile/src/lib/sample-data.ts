// Sample data from the design canvas.
//
// * Advice: shown while farm-api can't be reached (offline, FR-17).
// * Weather and fields: farm-api has no routes for them yet (weather is UC-4, field list is
//   GET /v1/farms/{farm_id}/fields), so Home always shows these until those routes land.
import type { FeedItem } from "./api";

export type WeatherCondition = "clear" | "partly_cloudy" | "cloudy" | "rain" | "storm";

export type Weather = {
  temp_c: number;
  condition: WeatherCondition;
  humidity_pct: number;
  wind_kmh: number;
  /** Days with no rain in the forecast; 0 when rain is expected. */
  dry_days: number;
  /** Hours until rain, when it is expected. */
  rain_in_hours?: number;
};

export type FieldSummary = {
  field_id: string;
  name: string;
  crop: string;
  stage: string;
  area_ha: number;
  soil_moisture_pct: number;
  /** Bottom of the target moisture range for this crop and stage. */
  target_min_pct: number;
};

export type MoistureTone = "danger" | "warning" | "success";

/** Below target is dry; within 3 points above it is getting close; otherwise fine. */
export function moistureTone(field: FieldSummary): MoistureTone {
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
