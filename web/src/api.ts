// Thin client for farm-api (tech spec §6.2). Errors come back as {"error": {"code", "message"}}.

export type FeedItem = {
  created_at: string
  field_id: string
  decision_id: string
  title: string
  reason: string
  confidence: number
  status: 'new' | 'accepted' | 'rejected' | 'snoozed'
}

const BASE = import.meta.env.VITE_API_URL ?? ''

async function get<T>(path: string): Promise<T> {
  const res = await fetch(`${BASE}${path}`, { headers: { Accept: 'application/json' } })
  if (!res.ok) {
    const body = await res.json().catch(() => null)
    throw new Error(body?.error?.message ?? `Request failed (${res.status})`)
  }
  return res.json() as Promise<T>
}

export const api = {
  health: () => fetch(`${BASE}/health`).then((r) => r.ok),
  feed: (farmerId: string, limit = 20) =>
    get<{ items: FeedItem[] }>(`/v1/feed?farmer_id=${encodeURIComponent(farmerId)}&limit=${limit}`),
}
