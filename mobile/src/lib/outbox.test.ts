/// <reference types="node" />
// Run with `npm test` (Node's test runner; Node strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { addToOutbox, latestAnswers, type QueuedAction } from "./outbox.ts";

const answer = (id: string, decision_id: string, action: QueuedAction["action"]): QueuedAction => ({
  id,
  decision_id,
  field_id: "f1",
  action,
  queued_at: `2026-12-04T08:00:0${id}Z`,
});

test("keeps only the latest answer to each decision, in the order given", () => {
  let queue: QueuedAction[] = [];
  queue = addToOutbox(queue, answer("1", "d1", "snooze"));
  queue = addToOutbox(queue, answer("2", "d2", "accept"));
  queue = addToOutbox(queue, answer("3", "d1", "reject"));
  assert.deepEqual(
    queue.map((q) => [q.id, q.decision_id, q.action]),
    [
      ["2", "d2", "accept"],
      ["3", "d1", "reject"],
    ]
  );
});

test("latestAnswers maps each decision to its last answer", () => {
  const queue = [answer("1", "d1", "snooze"), answer("2", "d1", "accept")];
  assert.equal(latestAnswers(queue).get("d1")?.action, "accept");
  assert.equal(latestAnswers(queue).get("d2"), undefined);
});
