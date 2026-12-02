// Links between screens, typed by expo-router's typed routes.
import type { FeedItem } from "./api";
import { SAMPLE_ADVICE_ID } from "./sample-data";

/** Advice detail for a feed item; the sample advice has no decision id. */
export function adviceHref(item: Pick<FeedItem, "decision_id">) {
  return {
    pathname: "/advice/[id]",
    params: { id: item.decision_id === "" ? SAMPLE_ADVICE_ID : item.decision_id },
  } as const;
}

export function fieldHref(fieldId: string) {
  return { pathname: "/fields/[id]", params: { id: fieldId } } as const;
}
