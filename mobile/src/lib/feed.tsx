// The farmer's advice feed, shared by Home, Alerts and Advice detail.
//
// Live from farm-api when it answers; otherwise the copy saved on the phone (with its time), or
// the sample advice when there is no copy yet. Answers given offline are queued and shown as
// already given; they are sent when the app is opened again or the feed is refreshed.
import {
  createContext,
  type JSX,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { AppState } from "react-native";

import { api, type FeedbackAction, type FeedItem, isNetworkError, newIdempotencyKey } from "./api";
import { useAuth } from "./auth";
import { offline, type QueuedAction } from "./offline";
import { latestAnswers } from "./outbox";
import { sampleAdvice } from "./sample-data";

/** What happened to an answer: sent, saved for later, or not sendable (sample advice). */
export type AnswerResult = "sent" | "queued" | "sample";

type Snapshot = {
  farmerId: string;
  state: "live" | "offline";
  items: FeedItem[];
  savedAt: string | null;
  queued: QueuedAction[];
};

type Feed = {
  state: "loading" | "live" | "offline";
  items: FeedItem[];
  /** When the items were saved, if they are this phone's copy rather than live. */
  savedAt: string | null;
  /** Answers waiting to be sent, oldest first. */
  queued: QueuedAction[];
  refresh: () => Promise<void>;
  /** Rejects with the ApiError when farm-api refuses the answer. */
  answer: (item: FeedItem, action: FeedbackAction, note?: string) => Promise<AnswerResult>;
};

const STATUS: Record<FeedbackAction, FeedItem["status"]> = {
  accept: "accepted",
  reject: "rejected",
  snooze: "snoozed",
};

/** Shows queued answers as given, so the same advice isn't asked about twice. */
function withQueued(items: FeedItem[], queued: QueuedAction[]): FeedItem[] {
  const latest = latestAnswers(queued);
  return items.map((item) => {
    const answer = latest.get(item.decision_id);
    return answer ? { ...item, status: STATUS[answer.action] } : item;
  });
}

async function load(farmerId: string): Promise<Snapshot> {
  const queued = await offline.flush(farmerId);
  try {
    const { items } = await api.feed(farmerId, 20);
    void offline.saveFeed(farmerId, items);
    return { farmerId, state: "live", items: withQueued(items, queued), savedAt: null, queued };
  } catch {
    const saved = await offline.savedFeed(farmerId);
    return saved
      ? {
          farmerId,
          state: "offline",
          items: withQueued(saved.items, queued),
          savedAt: saved.saved_at,
          queued,
        }
      : { farmerId, state: "offline", items: [sampleAdvice()], savedAt: null, queued };
  }
}

const FeedContext = createContext<Feed | null>(null);

export function FeedProvider({ children }: { children: ReactNode }): JSX.Element {
  const { session } = useAuth();
  const farmerId = session?.user.user_id ?? null;
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);

  useEffect(() => {
    if (!farmerId) return;
    let current = true;
    const reload = () =>
      void load(farmerId).then((next) => {
        if (current) setSnapshot(next);
      });
    reload();
    // Coming back to the app is when a farmer who was offline is most likely online again.
    const sub = AppState.addEventListener("change", (s) => {
      if (s === "active") reload();
    });
    return () => {
      current = false;
      sub.remove();
    };
  }, [farmerId]);

  const value = useMemo<Feed>(() => {
    // A snapshot from a farmer who signed out is never shown to the next one.
    const snap = snapshot?.farmerId === farmerId ? snapshot : null;

    return {
      state: snap?.state ?? "loading",
      items: snap?.items ?? [],
      savedAt: snap?.savedAt ?? null,
      queued: snap?.queued ?? [],
      refresh: async () => {
        if (farmerId) setSnapshot(await load(farmerId));
      },
      answer: async (item, action, note) => {
        if (!farmerId || item.decision_id === "") return "sample";
        const mark = (queued?: QueuedAction[]) =>
          setSnapshot((s) =>
            s && s.farmerId === farmerId
              ? {
                  ...s,
                  queued: queued ?? s.queued,
                  items: s.items.map((i) =>
                    i.decision_id === item.decision_id ? { ...i, status: STATUS[action] } : i
                  ),
                }
              : s
          );
        const id = newIdempotencyKey();
        try {
          await api.feedback(item.decision_id, action, { note, idempotencyKey: id });
          mark();
          return "sent";
        } catch (e) {
          if (!isNetworkError(e)) throw e;
          const queued = await offline.enqueue(farmerId, {
            id,
            decision_id: item.decision_id,
            field_id: item.field_id,
            action,
            note,
            queued_at: new Date().toISOString(),
          });
          mark(queued);
          return "queued";
        }
      },
    };
  }, [farmerId, snapshot]);

  return <FeedContext.Provider value={value}>{children}</FeedContext.Provider>;
}

export function useFeed(): Feed {
  const ctx = useContext(FeedContext);
  if (!ctx) throw new Error("useFeed must be used inside <FeedProvider>");
  return ctx;
}
