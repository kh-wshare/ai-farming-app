// Thin client for farm-api (tech spec §6.2).
import type { Weather } from "./sample-data";
import type { SessionRefresher } from "./session-refresh";

// Set EXPO_PUBLIC_API_URL to your machine's LAN address so a phone on the same Wi-Fi can reach it.

/** What a feed item asks for: water now, watered automatically, or no watering needed. */
/** `agronomist`: advice an agronomist changed (FR-15); its title is their text. */
/** `weather`: severe weather coming (UC-4); the title and reason say what and what to do. */
export type FeedAction = "irrigate" | "auto" | "wait" | "agronomist" | "weather" | "outbreak";

export type FeedItem = {
  /** A timeuuid: the item's time is in it (advice.ts `timeuuidTime`). */
  created_at: string;
  field_id: string;
  decision_id: string;
  title: string;
  reason: string;
  confidence: number;
  status: "new" | "accepted" | "rejected" | "snoozed";
  /** Decision kind; the feed returns only irrigation advice for now. */
  kind?: "irrigation" | "pest" | "fertilizer";
  /** Absent on items written before farm-api stored it. */
  action?: FeedAction;
  /** Water amount and run time, when the advice is to irrigate. */
  litres?: number;
  minutes?: number;
};

/** A decision as `GET /v1/fields/{id}/decisions` lists it. */
export type DecisionView = {
  decision_id: string;
  decided_at: string | null;
  kind: string;
  /** `other`: a proposal this app version does not know. */
  action: FeedAction | "other";
  litres: number | null;
  confidence: number;
  reason: string;
  model_version: string;
  /** The safety guard's result: `automate`, `not_an_action`, or the check that stopped it. */
  guard: string;
  checks_passed: string[];
  feedback: "accept" | "reject" | "snooze" | null;
  rain_12h_mm: number | null;
  water_used_today: number | null;
};

/** `GET /v1/decisions/{id}`: a decision from the farmer's feed, with what explains it. */
export type DecisionDetail = DecisionView & {
  field_id: string;
  title: string;
  status: FeedItem["status"];
  target: { low: number; high: number } | null;
  /** Hourly soil moisture in the 24 h up to the decision; hours without readings are left out. */
  moisture_24h: { at: string; pct: number }[];
};

export type User = {
  user_id: string;
  name: string;
  phone: string;
};

export type Session = {
  access_token: string;
  refresh_token: string;
  user: User;
};

export type FeedbackAction = "accept" | "reject" | "snooze";

/** Where an assistant answer came from (FR-14): a reading, a forecast or a decision. */
export type AnswerSource =
  | { kind: "sensor"; name: string; at: string }
  | { kind: "forecast"; at: string }
  | { kind: "advice"; at: string; decision_id: string };

export type AssistantReply = {
  text: string;
  sources: AnswerSource[];
  /** The answer suggests an action the assistant can't take itself. */
  advice_only?: boolean;
};

/** `GET /v1/fields/{field_id}/state` (farm_common::FieldState). */
/** `GET /v1/fields/{id}/weather`: the card's weather plus when the forecast was pulled. */
export type WeatherView = Weather & {
  forecast_at: string;
  /** The forecast hour shown. */
  hour: string;
};

/** `GET /v1/alerts`: a notification sent to the farmer (FR-12). */
export type Alert = {
  alert_id: string;
  sent_at: string;
  /** `advice` or `valve`; empty on notifications sent before the server recorded it. */
  kind: string;
  field_id?: string;
  severity: "normal" | "severe";
  title: string;
  body: string;
  /** `push` and/or `sms`. */
  channels: string[];
};

export type FieldState = {
  field_id: string;
  farmer_id: string | null;
  crop: string;
  stage: string;
  grid_cell: string;
  soil_moisture: number | null;
  last_reading_at: string | null;
  last_decision: string | null;
  last_decision_id?: string | null;
  /** Advice held back after the farmer rejected (12 h) or snoozed (2 h) it. */
  hold?: { kind: string; until: string; repeat: boolean } | null;
  automation_enabled: boolean;
  /** Confidence (0–1) that automatic watering needs (FR-11). */
  auto_threshold: number;
  max_litres_day: number;
  /** Target band for the current stage, e.g. `moisture_low`, `moisture_high` (percent). */
  thresholds: Record<string, number>;
};

export type Farm = { farm_id: string; name: string };

/** `[longitude, latitude]` in degrees (GeoJSON order). */
export type LonLat = [number, number];

/** A field as `/v1/farms/{farm_id}/fields` lists it: its details and current state. */
export type Field = {
  field_id: string;
  farm_id: string;
  name: string;
  crop: string;
  variety: string | null;
  planting_date: string | null;
  soil_type: string | null;
  area_ha: number;
  boundary: LonLat[];
  stage: string;
  soil_moisture: number | null;
  last_reading_at: string | null;
  thresholds: Record<string, number>;
  automation_enabled: boolean;
  auto_threshold: number;
  max_litres_day: number;
};

export type NewField = {
  name: string;
  crop: string;
  planting_date?: string;
  /** Walked corners. farm-api closes the ring and works out the area. */
  boundary: LonLat[];
};

/** A paired sensor or valve (`GET /v1/fields/{id}/devices`). */
export type ApiDevice = {
  device_id: string;
  kind: "soil" | "valve" | "weather";
  last_seen: string | null;
  /** Percent, from the device's last reading. */
  battery: number | null;
  firmware: string | null;
};

/** Pairing answer. `device_key` is shown only this once; pairing again issues a new one. */
export type Paired = {
  device_id: string;
  kind: ApiDevice["kind"];
  device_key: string;
  reading_topic: string;
};

/** An answer from farm-api with an error body (`{"error": {"code", "message"}}`). */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string
  ) {
    super(message);
  }
}

const BASE = process.env.EXPO_PUBLIC_API_URL ?? "http://localhost:8080";

// Demo farmer from scripts/seed.cql: used for the feed until farm-api reads the farmer from the token.
export const DEMO_FARMER_ID = "11111111-1111-1111-1111-111111111111";

/**
 * Sign-in without farm-api's auth routes (FR-01 is not built yet). Only in development builds,
 * and only when EXPO_PUBLIC_DEMO_AUTH=1: no SMS is sent and DEMO_CODE signs in as the demo farmer.
 */
export const DEMO_AUTH = __DEV__ && process.env.EXPO_PUBLIC_DEMO_AUTH === "1";
export const DEMO_CODE = "123456";

let accessToken: string | null = null;
let refresher: SessionRefresher<Session> | null = null;

/** Called by the auth provider whenever the session changes. */
export function setAccessToken(token: string | null): void {
  accessToken = token;
}

/** Set once by the auth provider: renews the access token when a request gets a 401. */
export function setSessionRefresher(r: SessionRefresher<Session> | null): void {
  refresher = r;
}

/** A fresh Idempotency-Key. Keep it with a queued action so every retry sends the same one. */
export function newIdempotencyKey(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

/** True when the request never reached farm-api (no signal, server down), as opposed to an answer. */
export function isNetworkError(error: unknown): boolean {
  return error instanceof TypeError;
}

/** A 4xx that the same request would get again (not a timeout or rate limit). */
export function isRefusal(error: unknown): boolean {
  return (
    error instanceof ApiError &&
    error.status >= 400 &&
    error.status < 500 &&
    error.status !== 408 &&
    error.status !== 429
  );
}

type Method = "GET" | "POST" | "PATCH" | "DELETE";

function send(
  method: Method,
  path: string,
  body: unknown,
  idempotencyKey: string | undefined,
  token: string | null
): Promise<Response> {
  const headers: Record<string, string> = { Accept: "application/json" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (token) headers.Authorization = `Bearer ${token}`;
  if (idempotencyKey) headers["Idempotency-Key"] = idempotencyKey;
  return fetch(`${BASE}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

async function request<T>(
  method: Method,
  path: string,
  body?: unknown,
  idempotencyKey?: string
): Promise<T> {
  // API convention: every POST carries an Idempotency-Key, so the server can drop duplicates.
  // The retry after a refresh sends the same key.
  const key = method === "POST" ? (idempotencyKey ?? newIdempotencyKey()) : undefined;
  const token = accessToken;
  let res = await send(method, path, body, key, token);
  // The access token lasts 15 minutes: renew it and try once more.
  if (res.status === 401 && refresher && !path.startsWith("/v1/auth/")) {
    const fresh = await refresher.renew(token);
    if (fresh) res = await send(method, path, body, key, fresh);
  }
  if (!res.ok) {
    const err = await res.json().catch(() => null);
    throw new ApiError(
      res.status,
      err?.error?.code ?? "http_error",
      err?.error?.message ?? `Request failed (${res.status})`
    );
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export const api = {
  /** Sends a sign-in code by SMS. Answers with how long to wait before asking again. */
  async requestCode(phone: string): Promise<{ resend_after_secs: number }> {
    if (DEMO_AUTH) {
      await delay(400);
      return { resend_after_secs: 60 };
    }
    return request("POST", "/v1/auth/otp", { phone });
  },

  /** Exchanges the SMS code for tokens. A wrong code is an ApiError with code `invalid_code`. */
  async verifyCode(phone: string, code: string): Promise<Session> {
    if (DEMO_AUTH) {
      await delay(400);
      if (code !== DEMO_CODE) throw new ApiError(400, "invalid_code", "Wrong code");
      return {
        access_token: "demo",
        refresh_token: "demo",
        user: { user_id: DEMO_FARMER_ID, name: "Demo farmer", phone },
      };
    }
    return request("POST", "/v1/auth/verify", { phone, code });
  },

  /**
   * New tokens for a refresh token, which is then used up. Null when farm-api refuses it
   * (expired after 30 days, already used, or the account is gone).
   */
  async refresh(refreshToken: string): Promise<Session | null> {
    try {
      return await request<Session>("POST", "/v1/auth/refresh", { refresh_token: refreshToken });
    } catch (e) {
      if (isRefusal(e)) return null;
      throw e;
    }
  },

  feed: (farmerId: string, limit = 20) =>
    request<{ items: FeedItem[] }>(
      "GET",
      `/v1/feed?farmer_id=${encodeURIComponent(farmerId)}&limit=${limit}`
    ),

  decision: (decisionId: string) =>
    request<DecisionDetail>("GET", `/v1/decisions/${encodeURIComponent(decisionId)}`),

  fieldDecisions: (fieldId: string, limit = 20) =>
    request<{ items: DecisionView[] }>(
      "GET",
      `/v1/fields/${encodeURIComponent(fieldId)}/decisions?limit=${limit}`
    ),

  /** FR-12. Notifications sent in the last week, newest first. */
  alerts: (limit = 30) => request<{ items: Alert[] }>("GET", `/v1/alerts?limit=${limit}`),

  fieldState: (fieldId: string) =>
    request<FieldState>("GET", `/v1/fields/${encodeURIComponent(fieldId)}/state`),

  /** FR-05. The hour in progress and the rain outlook from the field's forecast. A 404 with
   * code `no_forecast` when there is none yet. */
  fieldWeather: (fieldId: string) =>
    request<WeatherView>("GET", `/v1/fields/${encodeURIComponent(fieldId)}/weather`),

  /** FR-10. Rejecting or snoozing the field's latest advice holds it back for a while. */
  feedback: (
    decisionId: string,
    action: FeedbackAction,
    opts: { note?: string; idempotencyKey?: string } = {}
  ) =>
    request<void>(
      "POST",
      `/v1/decisions/${encodeURIComponent(decisionId)}/feedback`,
      { action, ...(opts.note ? { note: opts.note } : {}) },
      opts.idempotencyKey
    ),

  /** FR-12. Registers (or renews) this phone's push token for the signed-in user. */
  registerPushToken: (token: string, platform: "android" | "ios") =>
    request<void>("POST", "/v1/push-tokens", { token, platform }),

  removePushToken: (token: string) =>
    request<void>("DELETE", `/v1/push-tokens/${encodeURIComponent(token)}`),

  // ---- Farms, fields and devices (FR-02, FR-03) ----

  farms: () => request<{ items: Farm[] }>("GET", "/v1/farms"),

  createFarm: (name: string, idempotencyKey?: string) =>
    request<Farm>("POST", "/v1/farms", { name }, idempotencyKey),

  fields: (farmId: string) =>
    request<{ items: Field[] }>("GET", `/v1/farms/${encodeURIComponent(farmId)}/fields`),

  /** The same Idempotency-Key always gives the same field, so a retried save adds it once. */
  createField: (farmId: string, field: NewField, idempotencyKey: string) =>
    request<Field>("POST", `/v1/farms/${encodeURIComponent(farmId)}/fields`, field, idempotencyKey),

  devices: (fieldId: string) =>
    request<{ items: ApiDevice[] }>("GET", `/v1/fields/${encodeURIComponent(fieldId)}/devices`),

  /** 409 `device_taken` when the device is paired with someone else's field. */
  pairDevice: (fieldId: string, deviceId: string, kind: ApiDevice["kind"]) =>
    request<Paired>("POST", `/v1/fields/${encodeURIComponent(fieldId)}/devices`, {
      device_id: deviceId,
      kind,
    }),

  /** A soil moisture reading taken by hand, for a field without a sensor. */
  addReading: (fieldId: string, soilMoisture: number) =>
    request<unknown>("POST", `/v1/fields/${encodeURIComponent(fieldId)}/readings`, {
      soil_moisture: soilMoisture,
    }),

  /** FR-14. TODO: the spec streams the answer as Server-Sent Events; farm-api has no route yet. */
  ask: (message: string) => request<AssistantReply>("POST", "/v1/assistant/messages", { message }),

  /** Automation opt-in (FR-11). TODO: farm-api has no PATCH /v1/fields/{id} yet. */
  setAutomation: (fieldId: string, enabled: boolean) =>
    request<void>("PATCH", `/v1/fields/${encodeURIComponent(fieldId)}`, {
      automation_enabled: enabled,
    }),
};
