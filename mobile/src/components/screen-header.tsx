import { Ionicons } from "@expo/vector-icons";
import { Typography, useThemeColor } from "heroui-native";
import type { JSX, ReactNode } from "react";
import { Pressable, View } from "react-native";

import { useI18n } from "@/lib/i18n";

type Props = {
  title: string;
  subtitle?: string;
  /** Shows the round back button. */
  onBack?: () => void;
  /** Replaces the back button, e.g. with the assistant's logo. */
  leading?: ReactNode;
  trailing?: ReactNode;
};

/** Screen title row from the design: round back button, title and a muted subtitle. */
export function ScreenHeader({ title, subtitle, onBack, leading, trailing }: Props): JSX.Element {
  const { t } = useI18n();
  const foreground = useThemeColor("foreground");

  return (
    <View className="flex-row items-center gap-3">
      {leading ??
        (onBack && (
          <Pressable
            onPress={onBack}
            accessibilityRole="button"
            accessibilityLabel={t("common.back")}
            className="size-12 items-center justify-center rounded-full bg-surface"
          >
            <Ionicons name="chevron-back" size={22} color={foreground} />
          </Pressable>
        ))}
      <View className="flex-1">
        <Typography.Heading type="h4">{title}</Typography.Heading>
        {subtitle !== undefined && (
          <Typography.Paragraph type="body-sm" color="muted">
            {subtitle}
          </Typography.Paragraph>
        )}
      </View>
      {trailing}
    </View>
  );
}
