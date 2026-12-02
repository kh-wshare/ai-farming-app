import type { JSX } from "react";
import { View } from "react-native";

export type BarTone = "success" | "warning" | "danger" | "muted";

const FILL: Record<BarTone, string> = {
  success: "bg-success",
  warning: "bg-warning",
  danger: "bg-danger",
  muted: "bg-muted",
};

type Props = {
  /** 0–100. */
  value: number;
  tone: BarTone;
  /** Read by screen readers; the visible number is usually next to the bar. */
  label?: string;
};

/** Thin rounded bar: confidence, soil moisture, likely causes. */
export function ProgressBar({ value, tone, label }: Props): JSX.Element {
  const pct = Math.max(0, Math.min(100, value));
  return (
    <View
      className="h-2 overflow-hidden rounded-full bg-default"
      accessibilityRole="progressbar"
      accessibilityLabel={label}
      accessibilityValue={{ min: 0, max: 100, now: Math.round(pct) }}
    >
      <View className={`h-full rounded-full ${FILL[tone]}`} style={{ width: `${pct}%` }} />
    </View>
  );
}
