import { Ionicons } from "@expo/vector-icons";
import { useThemeColor } from "heroui-native";
import type { ComponentProps, JSX } from "react";
import { View } from "react-native";

import { useWaterColor } from "@/lib/theme";

export type IoniconName = ComponentProps<typeof Ionicons>["name"];
export type Tone = "water" | "danger" | "warning" | "success" | "default";

// Full class names (not built from strings) so Uniwind finds them when it scans the source.
const BACKGROUND: Record<Tone, string> = {
  water: "bg-water-soft",
  danger: "bg-danger-soft",
  warning: "bg-warning-soft",
  success: "bg-success-soft",
  default: "bg-default",
};

/** Icon colour for a tone, readable on that tone's soft background. */
export function useToneColor(tone: Tone): string {
  const [danger, warning, success, muted] = useThemeColor([
    "danger",
    "warning-soft-foreground",
    "success",
    "muted",
  ]);
  const water = useWaterColor();
  return { water, danger, warning, success, default: muted }[tone];
}

type Props = { icon: IoniconName; tone: Tone; size?: "md" | "lg" };

/** Rounded square with a soft background behind an icon (reasons, alerts, weather). */
export function IconTile({ icon, tone, size = "md" }: Props): JSX.Element {
  const color = useToneColor(tone);
  const box = size === "lg" ? "size-16 rounded-2xl" : "size-12 rounded-xl";

  return (
    <View className={`${box} items-center justify-center ${BACKGROUND[tone]}`}>
      <Ionicons name={icon} size={size === "lg" ? 32 : 22} color={color} />
    </View>
  );
}
