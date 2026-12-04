// The weather card's rain line (FR-05). Pure, so `npm test` can check it.
import type { Text } from "./advice";
import type { Weather } from "./sample-data";

/** Dry days ahead, or when rain comes. */
export function rainOutlook({
  dry_days,
  rain_in_hours,
}: Pick<Weather, "dry_days" | "rain_in_hours">): Text {
  if (dry_days > 1) return { key: "weather.noRainDays", params: { days: dry_days } };
  if (dry_days === 1) return { key: "weather.noRainDay" };
  if (rain_in_hours === undefined) return { key: "weather.noRain" };
  if (rain_in_hours === 0) return { key: "weather.rainNow" };
  return { key: "weather.rainIn", params: { hours: rain_in_hours } };
}
