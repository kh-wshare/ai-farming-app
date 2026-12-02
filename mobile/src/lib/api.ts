// Thin client for farm-api (tech spec §6.2).
// Set EXPO_PUBLIC_API_URL to your machine's LAN address so a phone on the same Wi-Fi can reach it.

export type FeedItem = {
  created_at: string;
  field_id: string;
  decision_id: string;
  title: string;
  reason: string;
  confidence: number;
  status: "new" | "accepted" | "rejected" | "snoozed";
  /** Decision kind; the feed returns only irrigation advice for now. */
  kind?: "irrigation" | "pest" | "fertilizer";
  /** Water amount and run time, when the advice is to irrigate. */
  litres?: number;
  minutes?: number;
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

/** Called by the auth provider whenever the session changes. */
export function setAccessToken(token: string | null): void {
  accessToken = token;
}

async function request<T>(method: "GET" | "POST", path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { Accept: "application/json" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (accessToken) headers.Authorization = `Bearer ${accessToken}`;
  // API convention: every POST carries an Idempotency-Key, so the server can drop duplicates.
  if (method === "POST") {
    headers["Idempotency-Key"] =
      `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  }

  const res = await fetch(`${BASE}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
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

  feed: (farmerId: string, limit = 20) =>
    request<{ items: FeedItem[] }>(
      "GET",
      `/v1/feed?farmer_id=${encodeURIComponent(farmerId)}&limit=${limit}`
    ),

  feedback: (decisionId: string, action: FeedbackAction) =>
    request<void>("POST", `/v1/decisions/${encodeURIComponent(decisionId)}/feedback`, { action }),
};
