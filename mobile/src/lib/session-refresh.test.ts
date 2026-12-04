/// <reference types="node" />
// Run with `npm test`.
import assert from "node:assert/strict";
import { test } from "node:test";

import { SessionRefresher, type Tokens } from "./session-refresh.ts";

function setup(answer: (refreshToken: string) => Promise<Tokens | null>) {
  const calls: string[] = [];
  const events: string[] = [];
  const r = new SessionRefresher<Tokens>({
    refresh: (token) => {
      calls.push(token);
      return answer(token);
    },
    onRefreshed: (s) => {
      events.push(`saved:${s.access_token}`);
    },
    onRejected: () => {
      events.push("signed-out");
    },
  });
  r.set({ access_token: "a1", refresh_token: "r1" });
  return { r, calls, events };
}

test("requests that fail together share one refresh", async () => {
  const { r, calls, events } = setup(async () => ({ access_token: "a2", refresh_token: "r2" }));
  const tokens = await Promise.all([r.renew("a1"), r.renew("a1"), r.renew("a1")]);
  assert.deepEqual(tokens, ["a2", "a2", "a2"]);
  assert.deepEqual(calls, ["r1"]);
  assert.deepEqual(events, ["saved:a2"]);

  // A request sent with the old token after the refresh gets the new one, no second refresh.
  assert.equal(await r.renew("a1"), "a2");
  // The new token expiring later refreshes with the new refresh token.
  await r.renew("a2");
  assert.deepEqual(calls, ["r1", "r2"]);
});

test("a refused refresh token signs out once", async () => {
  const { r, events } = setup(async () => null);
  assert.deepEqual(await Promise.all([r.renew("a1"), r.renew("a1")]), [null, null]);
  assert.deepEqual(events, ["signed-out"]);
  assert.equal(await r.renew("a1"), null, "no session left to refresh");
});

test("no connection keeps the session for the next try", async () => {
  let online = false;
  const { r, calls, events } = setup(async () => {
    if (!online) throw new TypeError("Network request failed");
    return { access_token: "a2", refresh_token: "r2" };
  });
  await assert.rejects(r.renew("a1"), TypeError);
  assert.deepEqual(events, []);
  online = true;
  assert.equal(await r.renew("a1"), "a2");
  assert.deepEqual(calls, ["r1", "r1"]);
});

test("signing out during a refresh is not undone by it", async () => {
  let finish: (t: Tokens) => void = () => undefined;
  const { r, events } = setup(() => new Promise((resolve) => (finish = resolve)));
  const pending = r.renew("a1");
  r.set(null);
  finish({ access_token: "a2", refresh_token: "r2" });
  assert.equal(await pending, null);
  assert.deepEqual(events, []);
});

test("no session: nothing to renew", async () => {
  const { r, calls } = setup(async () => null);
  r.set(null);
  assert.equal(await r.renew("a1"), null);
  assert.deepEqual(calls, []);
});
