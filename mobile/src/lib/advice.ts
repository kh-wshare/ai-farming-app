// How advice is shown (FR-09, NFR-14): an icon and colour per action, so a farmer who reads
// little can still tell "water now" from "no watering needed", and the reasons behind a decision
// built from its numbers. Pure functions, so `npm test` can check them.
import type { DecisionDetail, DecisionView, FeedAction, FeedItem } from "./api";
import type { MessageKey } from "./i18n";
import type { DecisionSummary } from "./sample-data";

/** Icon names from Ionicons, as plain strings so this file needs no React Native. */
export type Look = {
  icon: string;
  tone: "water" | "success" | "warning" | "default";
  label: MessageKey;
};

const BY_ACTION: Record<FeedAction, Look> = {
  irrigate: { icon: "water", tone: "water", label: "advice.action.irrigate" },
  auto: { icon: "sync-circle", tone: "water", label: "advice.action.auto" },
  wait: { icon: "checkmark-circle", tone: "success", label: "advice.action.wait" },
  agronomist: { icon: "person-circle", tone: "default", label: "advice.action.agronomist" },
  weather: { icon: "thunderstorm", tone: "warning", label: "advice.action.weather" },
  outbreak: { icon: "bug", tone: "warning", label: "advice.action.outbreak" },
};

const BY_KIND: Record<NonNullable<FeedItem["kind"]>, Look> = {
  irrigation: { icon: "water-outline", tone: "water", label: "advice.irrigation" },
  pest: { icon: "bug-outline", tone: "warning", label: "advice.pest" },
  fertilizer: { icon: "flask-outline", tone: "default", label: "advice.fertilizer" },
};

/** The icon, colour and short label for advice; by kind for items older than `action`. */
export function adviceLook(item: Pick<FeedItem, "action" | "kind">): Look {
  // An action newer than this app falls back to the kind's look.
  return (item.action && BY_ACTION[item.action]) || BY_KIND[item.kind ?? "irrigation"];
}

export type Text = { key: MessageKey; params?: Record<string, string | number> };

/**
 * The headline in the farmer's language. Items older than `action`, and advice an agronomist
 * wrote, keep the server's title.
 */
export function adviceTitle(
  item: Pick<FeedItem, "action" | "litres" | "title">,
  formatNumber: (n: number) => string
): Text | string {
  const litres = formatNumber(Math.round(item.litres ?? 0));
  switch (item.action) {
    case "irrigate":
      return { key: "advice.waterNow", params: { litres } };
    case "auto":
      return { key: "advice.autoWatering", params: { litres } };
    case "wait":
      return { key: "advice.noWater" };
    default:
      return item.title;
  }
}

/** Only "water now" asks the farmer to act; automatic watering and waiting need no button. */
export function asksToWater(item: Pick<FeedItem, "action" | "kind">): boolean {
  return item.action ? item.action === "irrigate" : (item.kind ?? "irrigation") === "irrigation";
}

export type Reason = { icon: string; tone: Look["tone"] | "danger"; lead: Text; rest?: Text };

/** Rain over this in the next 12 hours counts as "rain expected". */
const RAIN_MM = 1;

/** The reasons behind a decision, from the numbers it was made with. */
export function reasons(d: DecisionDetail): Reason[] {
  const out: Reason[] = [];
  const now = d.moisture_24h.at(-1)?.pct;
  if (now !== undefined) {
    const dry = d.target ? now < d.target.low : false;
    out.push({
      icon: "water-outline",
      tone: dry ? "danger" : "success",
      lead: { key: "advice.reason.moisture", params: { percent: Math.round(now) } },
      rest: d.target
        ? {
            key: "advice.reason.target",
            params: { low: Math.round(d.target.low), high: Math.round(d.target.high) },
          }
        : undefined,
    });
  }
  if (d.rain_12h_mm !== null && d.rain_12h_mm !== undefined) {
    const rain = d.rain_12h_mm >= RAIN_MM;
    out.push({
      icon: rain ? "rainy-outline" : "sunny-outline",
      tone: rain ? "water" : "warning",
      lead: rain
        ? { key: "advice.reason.rain", params: { mm: Math.round(d.rain_12h_mm) } }
        : { key: "advice.reason.noRain" },
    });
  }
  if (d.water_used_today) {
    out.push({
      icon: "beaker-outline",
      tone: "default",
      lead: {
        key: "advice.reason.watered",
        params: { litres: Math.round(d.water_used_today) },
      },
    });
  }
  return out;
}

/** The safety guard's checks (farm_common::model::guard), as the farmer reads them. */
export const CHECK_LABEL: Record<string, MessageKey> = {
  daily_water_cap: "advice.check.daily_water_cap",
  rain_forecast: "advice.check.rain_forecast",
  stale_data: "advice.check.stale_data",
  automation_off: "advice.check.automation_off",
  low_confidence: "advice.check.low_confidence",
};

/** Why watering advice was not done automatically: the guard check that stopped it. */
export function notAutomaticBecause(d: Pick<DecisionView, "action" | "guard">): MessageKey | null {
  if (d.action !== "irrigate") return null;
  return d.guard in CHECK_LABEL ? (`advice.notAuto.${d.guard}` as MessageKey) : null;
}

/** A decision from a field's history as a row of the decisions card. */
export function toDecisionSummary(d: DecisionView, title: string): DecisionSummary {
  const status: DecisionSummary["status"] =
    d.feedback === "accept"
      ? "accepted"
      : d.feedback === "reject"
        ? "dismissed"
        : d.action === "auto"
          ? "done"
          : "waiting";
  return {
    decision_id: d.decision_id,
    title,
    decided_at: d.decided_at ?? timeuuidTime(d.decision_id) ?? new Date(0).toISOString(),
    confidence: d.confidence,
    status,
  };
}

// 100-nanosecond intervals between the UUID epoch (1582-10-15) and the Unix epoch.
const UUID_EPOCH_OFFSET = 122_192_928_000_000_000n;

/**
 * The time in a version-1 UUID (a CQL timeuuid, such as a feed item's `created_at`), as an ISO
 * string; null for any other id.
 */
export function timeuuidTime(id: string): string | null {
  const m = /^([0-9a-f]{8})-([0-9a-f]{4})-1([0-9a-f]{3})-[0-9a-f]{4}-[0-9a-f]{12}$/i.exec(id);
  if (!m) return null;
  const ticks = BigInt(`0x${m[3]}${m[2]}${m[1]}`) - UUID_EPOCH_OFFSET;
  return new Date(Number(ticks / 10_000n)).toISOString();
}
