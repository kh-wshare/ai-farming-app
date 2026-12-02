// What the app keeps on the phone so it works without a connection (FR-17, NFR-09):
//
// * the last feed farm-api sent, shown with its time when the server can't be reached;
// * an outbox of answers the farmer gave while offline, sent in order when the app reconnects.
//
// Stored per farmer in AsyncStorage (SecureStore caps values at about 2 KB). Nothing here is a
// secret, but it is the farmer's data, so sign-out deletes it (NFR-11).
import AsyncStorage from "@react-native-async-storage/async-storage";

import { ApiError, api, type FeedbackAction, type FeedItem } from "./api";

export type SavedFeed = { items: FeedItem[]; saved_at: string };

export type QueuedAction = {
  /** Also the Idempotency-Key, so a retry after a lost answer is not applied twice. */
  id: string;
  decision_id: string;
  field_id: string;
  action: FeedbackAction;
  note?: string;
  queued_at: string;
};

const feedKey = (farmerId: string) => `feed.${farmerId}`;
const outboxKey = (farmerId: string) => `outbox.${farmerId}`;

async function read<T>(key: string): Promise<T | null> {
  try {
    const raw = await AsyncStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : null;
  } catch {
    return null;
  }
}

async function write(key: string, value: unknown): Promise<void> {
  try {
    await AsyncStorage.setItem(key, JSON.stringify(value));
  } catch {
    // A full or broken store only costs the offline copy; the app still works online.
  }
}

export const offline = {
  savedFeed: (farmerId: string) => read<SavedFeed>(feedKey(farmerId)),
  saveFeed: (farmerId: string, items: FeedItem[]) =>
    write(feedKey(farmerId), { items, saved_at: new Date().toISOString() } satisfies SavedFeed),

  outbox: async (farmerId: string) => (await read<QueuedAction[]>(outboxKey(farmerId))) ?? [],
  async enqueue(farmerId: string, action: QueuedAction): Promise<QueuedAction[]> {
    const next = [...(await offline.outbox(farmerId)), action];
    await write(outboxKey(farmerId), next);
    return next;
  },

  /**
   * Sends queued answers in order and returns what is still waiting. Stops at the first one that
   * can't reach the server or gets a server error. One the server refuses (4xx other than 408 and
   * 429: the advice expired, say) is dropped, since sending it again would get the same answer.
   */
  async flush(farmerId: string): Promise<QueuedAction[]> {
    const queued = await offline.outbox(farmerId);
    let sent = 0;
    for (const q of queued) {
      try {
        await api.feedback(q.decision_id, q.action, { note: q.note, idempotencyKey: q.id });
      } catch (e) {
        const refused =
          e instanceof ApiError &&
          e.status >= 400 &&
          e.status < 500 &&
          e.status !== 408 &&
          e.status !== 429;
        if (!refused) break;
      }
      sent += 1;
    }
    const rest = queued.slice(sent);
    if (sent > 0) await write(outboxKey(farmerId), rest);
    return rest;
  },

  /** Deletes everything kept for this farmer. Called on sign-out. */
  clear: (farmerId: string) =>
    AsyncStorage.multiRemove([feedKey(farmerId), outboxKey(farmerId)]).catch(() => undefined),
};
