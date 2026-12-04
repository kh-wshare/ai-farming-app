// What the app keeps on the phone so it works without a connection (FR-17, NFR-09):
//
// * the last feed farm-api sent, shown with its time when the server can't be reached;
// * the last state of each field the farmer opened, shown the same way;
// * the field list, so the Fields tab and a field's screen work offline too;
// * an outbox of answers the farmer gave while offline, sent in order when the app reconnects.
//   Only the latest answer to each decision is kept (outbox.ts).
//
// Stored per farmer in AsyncStorage (SecureStore caps values at about 2 KB). Nothing here is a
// secret, but it is the farmer's data, so sign-out deletes it (NFR-11).
import AsyncStorage from "@react-native-async-storage/async-storage";

import { api, type Farm, type FeedItem, type FieldState, isRefusal } from "./api";
import { addToOutbox, type QueuedAction } from "./outbox";
import type { FieldSummary } from "./sample-data";

export type { QueuedAction } from "./outbox";

export type SavedFeed = { items: FeedItem[]; saved_at: string };
export type SavedField = { state: FieldState; saved_at: string };
export type SavedFieldList = { fields: FieldSummary[]; farms?: Farm[]; saved_at: string };

const feedKey = (farmerId: string) => `feed.${farmerId}`;
const outboxKey = (farmerId: string) => `outbox.${farmerId}`;
// One entry per farmer for all their fields, so sign-out deletes them with one key.
const fieldsKey = (farmerId: string) => `fields.${farmerId}`;
const fieldListKey = (farmerId: string) => `fieldList.${farmerId}`;
// The farm picked on the Fields tab, for a farmer with more than one.
const farmKey = (farmerId: string) => `farm.${farmerId}`;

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

  async savedField(farmerId: string, fieldId: string): Promise<SavedField | null> {
    return (await read<Record<string, SavedField>>(fieldsKey(farmerId)))?.[fieldId] ?? null;
  },
  async saveField(farmerId: string, state: FieldState): Promise<void> {
    const saved = (await read<Record<string, SavedField>>(fieldsKey(farmerId))) ?? {};
    saved[state.field_id] = { state, saved_at: new Date().toISOString() };
    await write(fieldsKey(farmerId), saved);
  },

  savedFieldList: (farmerId: string) => read<SavedFieldList>(fieldListKey(farmerId)),
  saveFieldList: (farmerId: string, fields: FieldSummary[], farms: Farm[]) =>
    write(fieldListKey(farmerId), {
      fields,
      farms,
      saved_at: new Date().toISOString(),
    } satisfies SavedFieldList),
  /** Adds or replaces one field, e.g. right after it was created. */
  async rememberField(farmerId: string, field: FieldSummary): Promise<void> {
    const saved = await offline.savedFieldList(farmerId);
    const others = saved?.fields.filter((f) => f.field_id !== field.field_id) ?? [];
    await write(fieldListKey(farmerId), {
      fields: [...others, field],
      farms: saved?.farms,
      saved_at: saved?.saved_at ?? new Date().toISOString(),
    } satisfies SavedFieldList);
  },

  /** The farm picked on the Fields tab; null for all farms. */
  selectedFarm: (farmerId: string) => read<string>(farmKey(farmerId)),
  selectFarm: (farmerId: string, farmId: string | null) =>
    farmId === null
      ? AsyncStorage.removeItem(farmKey(farmerId)).catch(() => undefined)
      : write(farmKey(farmerId), farmId),

  outbox: async (farmerId: string) => (await read<QueuedAction[]>(outboxKey(farmerId))) ?? [],
  async enqueue(farmerId: string, action: QueuedAction): Promise<QueuedAction[]> {
    const next = addToOutbox(await offline.outbox(farmerId), action);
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
        if (!isRefusal(e)) break;
      }
      sent += 1;
    }
    const rest = queued.slice(sent);
    if (sent > 0) await write(outboxKey(farmerId), rest);
    return rest;
  },

  /** Deletes everything kept for this farmer. Called on sign-out. */
  clear: (farmerId: string) =>
    AsyncStorage.multiRemove([
      feedKey(farmerId),
      outboxKey(farmerId),
      fieldsKey(farmerId),
      fieldListKey(farmerId),
      farmKey(farmerId),
    ]).catch(() => undefined),
};
