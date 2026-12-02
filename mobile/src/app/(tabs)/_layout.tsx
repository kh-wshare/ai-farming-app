import { Ionicons } from "@expo/vector-icons";
import { Tabs } from "expo-router";
import { useThemeColor } from "heroui-native";
import type { ComponentProps, JSX } from "react";
import type { ColorValue } from "react-native";

import { useI18n } from "@/lib/i18n";

type IoniconName = ComponentProps<typeof Ionicons>["name"];

function TabIcon({ name, color }: { name: IoniconName; color: ColorValue }): JSX.Element {
  // RN 0.88's `ColorValue` also admits `null` and processed numbers, which Ionicons rejects.
  const iconColor = color === null || typeof color === "number" ? undefined : color;
  return <Ionicons name={name} size={24} color={iconColor} />;
}

// Bottom navigation from the design canvas: Home · Fields · Scan · Alerts · Ask.
export default function TabsLayout(): JSX.Element {
  const accent = useThemeColor("accent");
  const { t } = useI18n();

  return (
    <Tabs screenOptions={{ headerShown: false, tabBarActiveTintColor: accent }}>
      <Tabs.Screen
        name="index"
        options={{
          title: t("tabs.home"),
          tabBarIcon: ({ color }) => <TabIcon name="home-outline" color={color} />,
        }}
      />
      <Tabs.Screen
        name="fields"
        options={{
          title: t("tabs.fields"),
          tabBarIcon: ({ color }) => <TabIcon name="leaf-outline" color={color} />,
        }}
      />
      <Tabs.Screen
        name="scan"
        options={{
          title: t("tabs.scan"),
          tabBarIcon: ({ color }) => <TabIcon name="camera-outline" color={color} />,
        }}
      />
      <Tabs.Screen
        name="alerts"
        options={{
          title: t("tabs.alerts"),
          tabBarIcon: ({ color }) => <TabIcon name="notifications-outline" color={color} />,
        }}
      />
      <Tabs.Screen
        name="ask"
        options={{
          title: t("tabs.ask"),
          tabBarIcon: ({ color }) => <TabIcon name="chatbubble-outline" color={color} />,
        }}
      />
    </Tabs>
  );
}
