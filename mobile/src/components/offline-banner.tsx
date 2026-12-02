import { Ionicons } from "@expo/vector-icons";
import { Typography, useThemeColor } from "heroui-native";
import type { JSX } from "react";
import { View } from "react-native";

import { useI18n } from "@/lib/i18n";

/** Dark banner from the offline design: says the screen is not live. */
export function OfflineBanner(): JSX.Element {
  const { t } = useI18n();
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
        {t("home.offlineBody")}
      </Typography.Paragraph>
    </View>
  );
}
