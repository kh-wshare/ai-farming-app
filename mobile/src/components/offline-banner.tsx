import { Ionicons } from "@expo/vector-icons";
import { Alert, useThemeColor } from "heroui-native";
import type { JSX } from "react";

import { clockTime, useI18n } from "@/lib/i18n";

/**
 * Offline notice (HeroUI Alert): says the screen is not live, and since when the saved data is
 * (`savedAt`), or that it is sample data when nothing has been saved yet.
 */
export function OfflineBanner({ savedAt }: { savedAt: string | null }): JSX.Element {
  const { t, locale } = useI18n();
  const warning = useThemeColor("warning");

  return (
    <Alert status="warning" accessibilityRole="alert">
      <Alert.Indicator>
        <Ionicons name="cloud-offline-outline" size={22} color={warning} />
      </Alert.Indicator>
      <Alert.Content>
        <Alert.Title>{t("home.offlineTitle")}</Alert.Title>
        <Alert.Description>
          {savedAt
            ? t("home.offlineSaved", { time: clockTime(savedAt, locale) })
            : t("home.offlineBody")}
        </Alert.Description>
      </Alert.Content>
    </Alert>
  );
}
