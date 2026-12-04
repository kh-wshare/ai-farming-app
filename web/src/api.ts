// Thin client for farm-api (tech spec §6.2). Errors come back as {"error": {"code", "message"}}.
//
// Session: the access token (15 min) lives in memory; the refresh token (single use, 30 days) in
// localStorage, so a reload stays signed in. A 401 refreshes once and retries.

const BASE = import.meta.env.VITE_API_URL ?? ''
const REFRESH_KEY = 'farm.refresh_token'

export type Role = 'farmer' | 'manager' | 'agronomist' | 'admin'

export type User = { user_id: string; phone: string; name: string; role: Role; lang: string }

type Session = { access_token: string; refresh_token: string; user: User }

export class ApiError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.status = status
    this.code = code
  }
}

let access: string | null = null
let refreshing: Promise<User | null> | null = null

async function send<T>(method: string, path: string, body?: unknown, auth = true): Promise<T> {
  const headers: Record<string, string> = { Accept: 'application/json' }
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  if (auth && access) headers.Authorization = `Bearer ${access}`
  const res = await fetch(`${BASE}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!res.ok) {
    const err = await res.json().catch(() => null)
    throw new ApiError(res.status, err?.error?.code ?? 'error', err?.error?.message ?? `Request failed (${res.status})`)
  }
  return res.json() as Promise<T>
}

function keep(s: Session): User {
  access = s.access_token
  localStorage.setItem(REFRESH_KEY, s.refresh_token)
  return s.user
}

/** Swaps the stored refresh token for a new session; `null` when there is none or it expired. */
export function resume(): Promise<User | null> {
  refreshing ??= (async () => {
    const token = localStorage.getItem(REFRESH_KEY)
    if (!token) return null
    try {
      return keep(await send<Session>('POST', '/v1/auth/refresh', { refresh_token: token }, false))
    } catch (e) {
      if (e instanceof ApiError && e.status < 500) signOut()
      throw e
    } finally {
      refreshing = null
    }
  })()
  return refreshing
}

export function signOut() {
  access = null
  localStorage.removeItem(REFRESH_KEY)
}

/** A signed-in call: on 401, refresh once and retry. */
async function authed<T>(method: string, path: string, body?: unknown): Promise<T> {
  try {
    return await send<T>(method, path, body)
  } catch (e) {
    if (!(e instanceof ApiError) || e.status !== 401) throw e
    if (!(await resume())) throw e
    return send<T>(method, path, body)
  }
}

/** A decision waiting for review (FR-15). */
export type QueueItem = {
  farm_id: string
  decision_id: string
  field_id: string
  /** `low_confidence`: the AI was unsure. `farmer_reported`: the farmer said it was wrong. */
  why: 'low_confidence' | 'farmer_reported'
  note?: string
  title: string
  reason: string
  /** 0–1. */
  confidence: number
  queued_at: string | null
  farm_name: string
  field_name: string
  crop: string
}

export type LatLon = { lat: number; lon: number }

export type AdvisedFarm = {
  farm_id: string
  name: string
  /** `location`: the middle of the field's boundary; null without one. */
  fields: { field_id: string; name: string; crop: string; location: LatLon | null }[]
}

/** A pest or disease outbreak in a region the agronomist's fields are in. */
export type Outbreak = {
  /** Whole-degree square, e.g. `11:104`. */
  region_id: string
  week: string
  reported_at: string | null
  pest: string
  /** 0–1; 1 when an agronomist confirmed it. */
  confidence: number
  /** `agronomist` or `photo`. */
  source: string
  /** The field's middle on your farms; elsewhere the middle of its ~11 km weather cell. */
  location: LatLon | null
  /** On a farm you advise: only then are the field, farm and note included. */
  advised: boolean
  field_id?: string
  farm_name?: string
  field_name?: string
  note?: string
}

export const api = {
  health: () => fetch(`${BASE}/health`).then((r) => r.ok),
  requestCode: (phone: string) =>
    send<{ resend_after_secs: number }>('POST', '/v1/auth/otp', { phone }, false),
  verify: async (phone: string, code: string) =>
    keep(await send<Session>('POST', '/v1/auth/verify', { phone, code }, false)),
  advisedFarms: () => authed<{ items: AdvisedFarm[] }>('GET', '/v1/advised-farms'),
  reviewQueue: (limit = 50) => authed<{ items: QueueItem[] }>('GET', `/v1/review-queue?limit=${limit}`),
  outbreaks: (weeks = 4) =>
    authed<{ items: Outbreak[]; regions: string[] }>('GET', `/v1/outbreaks?weeks=${weeks}`),
  reportOutbreak: (fieldId: string, pest: string, note: string) =>
    authed<Outbreak>('POST', `/v1/fields/${fieldId}/outbreaks`, { pest, note: note || undefined }),
  approve: (item: QueueItem) =>
    authed('POST', `/v1/decisions/${item.decision_id}/override`, { field_id: item.field_id, action: 'approve' }),
  change: (item: QueueItem, advice: string, note: string) =>
    authed('POST', `/v1/decisions/${item.decision_id}/override`, {
      field_id: item.field_id,
      action: 'change',
      advice,
      note: note || undefined,
    }),
}
