// Answers the farmer gave while offline, waiting to be sent (FR-17). Pure functions only, so the
// rules can be tested with `npm test` outside React Native; storage is in offline.ts.
import type { FeedbackAction } from "./api";

export type QueuedAction = {
  /** Also the Idempotency-Key, so a retry after a lost answer is not applied twice. */
  id: string;
  decision_id: string;
  field_id: string;
  action: FeedbackAction;
  note?: string;
  queued_at: string;
};

/**
 * Adds an answer to the queue. Only the farmer's latest answer to a decision is kept: the server
 * would replace the earlier ones anyway (last answer wins), and sending them would briefly hold
 * back or release advice the farmer has since changed their mind about.
 */
export function addToOutbox(queue: QueuedAction[], action: QueuedAction): QueuedAction[] {
  return [...queue.filter((q) => q.decision_id !== action.decision_id), action];
}

/** The latest queued answer to each decision. */
export function latestAnswers(queue: QueuedAction[]): Map<string, QueuedAction> {
  return new Map(queue.map((q) => [q.decision_id, q]));
}
