import { Typography } from "heroui-native";
import type { JSX } from "react";
import { Pressable } from "react-native";

type Props = { label: string; selected: boolean; onPress: () => void };

/** One choice in a row of pills (alert filters, which field a photo is from). */
export function ChoicePill({ label, selected, onPress }: Props): JSX.Element {
  return (
    <Pressable
      onPress={onPress}
      accessibilityRole="radio"
      accessibilityState={{ selected }}
      className={
        selected
          ? "min-h-11 justify-center rounded-full bg-foreground px-5"
          : "min-h-11 justify-center rounded-full bg-surface px-5"
      }
    >
      <Typography weight="medium" className={selected ? "text-background" : "text-foreground"}>
        {label}
      </Typography>
    </Pressable>
  );
}
