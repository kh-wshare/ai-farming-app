import { Ionicons } from "@expo/vector-icons";
import { Card, Typography, useThemeColor } from "heroui-native";
import type { ComponentProps, JSX } from "react";
import { View } from "react-native";

import { useI18n } from "@/lib/i18n";
import type { Weather, WeatherCondition } from "@/lib/sample-data";

const ICONS: Record<WeatherCondition, ComponentProps<typeof Ionicons>["name"]> = {
  clear: "sunny-outline",
  partly_cloudy: "partly-sunny-outline",
  cloudy: "cloudy-outline",
  rain: "rainy-outline",
  storm: "thunderstorm-outline",
};

/** Today's weather for the farm, with the rain outlook that drives most advice. */
export function WeatherCard({ weather }: { weather: Weather }): JSX.Element {
  const { t } = useI18n();
  const iconColor = useThemeColor("warning-soft-foreground");
  const outlook =
    weather.dry_days > 0
      ? t("weather.noRainDays", { days: weather.dry_days })
      : t("weather.rainIn", { hours: weather.rain_in_hours ?? 0 });

  return (
    <Card>
      <Card.Body className="flex-row items-center gap-4">
        <View className="size-16 items-center justify-center rounded-2xl bg-warning-soft">
          <Ionicons name={ICONS[weather.condition]} size={32} color={iconColor} />
        </View>
        <View className="flex-1">
          <Typography type="h5">
            {`${weather.temp_c}°C · ${t(`weather.${weather.condition}`)}`}
          </Typography>
          <Typography.Paragraph type="body-sm" color="muted">
            {outlook}
          </Typography.Paragraph>
        </View>
        <View className="items-end">
          <Typography.Paragraph type="body-sm" color="muted">
            {t("weather.humidity", { percent: weather.humidity_pct })}
          </Typography.Paragraph>
          <Typography.Paragraph type="body-sm" color="muted">
            {t("weather.wind", { speed: weather.wind_kmh })}
          </Typography.Paragraph>
        </View>
      </Card.Body>
    </Card>
  );
}
