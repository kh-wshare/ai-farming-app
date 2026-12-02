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
};

const BASE = process.env.EXPO_PUBLIC_API_URL ?? "http://localhost:8080";

// Demo farmer from scripts/seed.cql. Replaced by the signed-in user once auth lands (FR-01).
export const DEMO_FARMER_ID = "11111111-1111-1111-1111-111111111111";

async function get<T>(path: string): Promise<T> {
  const res = await fetch(`${BASE}${path}`, { headers: { Accept: "application/json" } });
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw new Error(body?.error?.message ?? `Request failed (${res.status})`);
  }
  return (await res.json()) as T;
}

export const api = {
  feed: (farmerId: string, limit = 20) =>
    get<{ items: FeedItem[] }>(`/v1/feed?farmer_id=${encodeURIComponent(farmerId)}&limit=${limit}`),
};
