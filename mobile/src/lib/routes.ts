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

/** Add a field, on `farmId` when the farmer has picked one. */
export function newFieldHref(farmId: string | null) {
  return { pathname: "/fields/new", params: farmId ? { farmId } : {} } as const;
}

/** Pair a device with a field by its QR code. */
export function pairHref(fieldId: string) {
  return { pathname: "/fields/pair", params: { fieldId } } as const;
}
