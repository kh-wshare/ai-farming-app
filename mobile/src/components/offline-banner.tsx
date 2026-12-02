import { Ionicons } from "@expo/vector-icons";
import { Typography, useThemeColor } from "heroui-native";
import type { JSX } from "react";
import { View } from "react-native";

import { clockTime, useI18n } from "@/lib/i18n";

/**
 * Dark banner from the offline design: says the screen is not live, and since when the saved data
 * is (`savedAt`), or that it is sample data when nothing has been saved yet.
 */
export function OfflineBanner({ savedAt }: { savedAt: string | null }): JSX.Element {
  const { t, locale } = useI18n();
  const color = useThemeColor("background");

  return (
    <View
      className="flex-row items-center gap-3 rounded-2xl bg-background-inverse p-4"
      accessibilityRole="alert"
    >
      <Ionicons name="cloud-offline-outline" size={24} color={color} />
      <Typography.Paragraph type="body-sm" className="flex-1 text-background">
        <Typography type="body-sm" weight="bold" className="text-background">
          {`${t("home.offlineTitle")} `}
        </Typography>
        {savedAt
          ? t("home.offlineSaved", { time: clockTime(savedAt, locale) })
          : t("home.offlineBody")}
      </Typography.Paragraph>
    </View>
  );
}
