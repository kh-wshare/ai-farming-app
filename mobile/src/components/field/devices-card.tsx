import { Ionicons } from "@expo/vector-icons";
import { Card, Separator, Typography, useThemeColor } from "heroui-native";
import { Fragment, type JSX } from "react";
import { View } from "react-native";

import { TextLink } from "@/components/text-link";
import type { DeviceKind } from "@/lib/field-setup";
import { type MessageKey, timeAgo, useI18n } from "@/lib/i18n";
import { type Device, LOW_BATTERY_PCT } from "@/lib/sample-data";

export const KIND_LABEL: Record<DeviceKind, MessageKey> = {
  soil: "device.soil",
  valve: "device.valve",
  weather: "device.weather",
};

type Props = { devices: Device[]; onAdd: () => void };

/** A field's sensors and valves: online or not, battery, and what needs doing (FR-03). */
export function DevicesCard({ devices, onAdd }: Props): JSX.Element {
  const { t } = useI18n();

  return (
    <Card>
      <Card.Body className="gap-2">
        <View className="flex-row items-center justify-between">
          <Typography.Heading type="h5">{t("field.devices")}</Typography.Heading>
          <TextLink onPress={onAdd}>{t("field.addDevice")}</TextLink>
        </View>
        {devices.length === 0 && (
          <Typography.Paragraph color="muted">{t("field.noDevices")}</Typography.Paragraph>
        )}
        {devices.map((device, i) => (
          <Fragment key={device.device_id}>
            {i > 0 && <Separator className="my-2" />}
            <DeviceRow device={device} />
          </Fragment>
        ))}
      </Card.Body>
    </Card>
  );
}

function DeviceRow({ device }: { device: Device }): JSX.Element {
  const { t } = useI18n();
  const [foreground, warning] = useThemeColor(["foreground", "warning-soft-foreground"]);
  const lowBattery = device.battery_pct !== null && device.battery_pct < LOW_BATTERY_PCT;

  const dot = !device.online ? "bg-danger" : lowBattery ? "bg-warning" : "bg-success";
  const ago = device.last_seen === null ? null : timeAgo(device.last_seen, t);
  const status =
    ago === null
      ? t("field.notSeenYet")
      : !device.online
        ? `${t("field.offline")} · ${t("field.lastSeen", { ago })}`
        : lowBattery
          ? t("field.batteryLow")
          : device.kind === "valve"
            ? `${t("field.online")} · ${t(device.valve_open ? "field.valveOpen" : "field.valveClosed")}`
            : `${t("field.online")} · ${t("field.lastReading", { ago })}`;

  return (
    <View className="min-h-12 flex-row items-center gap-3">
      <View className={`size-3 rounded-full ${dot}`} />
      <View className="flex-1">
        <Typography weight="semibold">{device.name}</Typography>
        <Typography.Paragraph
          type="body-sm"
          color={lowBattery ? undefined : "muted"}
          className={lowBattery ? "text-warning-soft-foreground" : undefined}
        >
          {status}
        </Typography.Paragraph>
      </View>
      {device.battery_pct === null ? (
        <Typography.Paragraph color="muted">{t("field.mains")}</Typography.Paragraph>
      ) : (
        <View
          className="flex-row items-center gap-2"
          accessible
          accessibilityLabel={t("field.battery", { percent: device.battery_pct })}
        >
          <Typography.Paragraph>{`${device.battery_pct}%`}</Typography.Paragraph>
          <Ionicons
            name={lowBattery ? "battery-dead-outline" : "battery-full-outline"}
            size={24}
            color={lowBattery ? warning : foreground}
          />
        </View>
      )}
    </View>
  );
}
