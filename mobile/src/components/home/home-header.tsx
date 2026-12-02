import { Ionicons } from "@expo/vector-icons";
import { Avatar, Typography, useThemeColor } from "heroui-native";
import type { JSX } from "react";
import { Pressable, View } from "react-native";

import { type MessageKey, useI18n } from "@/lib/i18n";

function greetingKey(hour: number): MessageKey {
  if (hour < 12) return "home.morning";
  if (hour < 18) return "home.afternoon";
  return "home.evening";
}

function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  return parts
    .slice(0, 2)
    .map((p) => p[0]?.toUpperCase() ?? "")
    .join("");
}

type Props = {
  name: string;
  hasUnread: boolean;
  onAlerts: () => void;
  onAccount: () => void;
  now?: Date;
};

/** Date, greeting, alerts bell and the farmer's initials. */
export function HomeHeader({
  name,
  hasUnread,
  onAlerts,
  onAccount,
  now = new Date(),
}: Props): JSX.Element {
  const { t, locale } = useI18n();
  const foreground = useThemeColor("foreground");
  const date = new Intl.DateTimeFormat(locale, {
    weekday: "long",
    day: "numeric",
    month: "long",
  }).format(now);

  return (
    <View className="flex-row items-center justify-between gap-3">
      <View className="flex-1">
        <Typography.Paragraph type="body-sm" color="muted">
          {date}
        </Typography.Paragraph>
        <Typography.Heading type="h2">{t(greetingKey(now.getHours()))}</Typography.Heading>
      </View>

      <Pressable
        onPress={onAlerts}
        accessibilityRole="button"
        accessibilityLabel={t("home.alerts")}
        className="size-12 items-center justify-center rounded-full bg-surface"
      >
        <Ionicons name="notifications-outline" size={22} color={foreground} />
        {hasUnread && (
          <View className="absolute right-3 top-2.5 size-2.5 rounded-full border-2 border-surface bg-danger" />
        )}
      </Pressable>

      <Pressable
        onPress={onAccount}
        accessibilityRole="button"
        accessibilityLabel={t("home.account")}
      >
        <Avatar size="lg" variant="soft" color="success" alt={name}>
          <Avatar.Fallback>{initials(name)}</Avatar.Fallback>
        </Avatar>
      </Pressable>
    </View>
  );
}
