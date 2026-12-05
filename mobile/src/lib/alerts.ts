// The Alerts list's server part (FR-12). Pure, so `npm test` can check it.
import type { Alert } from "./api";
import type { AlertCategory } from "./sample-data";

/**
 * Where a delivered notification goes in the Alerts list, or null when it is not listed: advice
 * is already there from the feed. Notifications sent before the server recorded their kind are
 * told apart by severity, as only valve alerts were severe.
 */
export function alertCategory(a: Pick<Alert, "kind" | "severity">): AlertCategory | null {
  switch (a.kind) {
    case "advice":
      return null;
    case "valve":
      return "devices";
    case "weather":
      return "weather";
    case "":
      return a.severity === "severe" ? "devices" : null;
    default:
      return "fields";
  }
}
