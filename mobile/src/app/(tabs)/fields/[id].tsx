// Screen 4 · Field detail: stats, devices, recent decisions (design canvas; FR-03, FR-08).
//
// Soil moisture, its target band, the daily water limit and automation come from farm-api's
// field state when it answers. Devices, water used, soil temperature and decisions have no route
// yet and are sample data.
import { useLocalSearchParams, useRouter } from "expo-router";
import { Card, Chip, Tabs, Typography, useToast } from "heroui-native";
import { type JSX, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { DecisionsCard } from "@/components/field/decisions-card";
import { DevicesCard } from "@/components/field/devices-card";
import { StatTile } from "@/components/field/stat-tile";
import { MOISTURE_TEXT } from "@/components/home/fields-card";
import { MoistureChart } from "@/components/moisture-chart";
import { OfflineBanner } from "@/components/offline-banner";
import { ScreenHeader } from "@/components/screen-header";
import { useI18n } from "@/lib/i18n";
import { adviceHref } from "@/lib/routes";
import {
  type DecisionSummary,
  moistureTone,
  SAMPLE_ADVICE_ID,
  sampleField,
  sampleFieldDetail,
} from "@/lib/sample-data";
import { useFieldState } from "@/lib/use-field-state";

/** Soil above this is hot enough to stress most crops. */
const HOT_SOIL_C = 35;
const RECENT = 3;

type Tab = "overview" | "sensors" | "history";

export default function FieldScreen(): JSX.Element {
  const { id } = useLocalSearchParams<{ id: string }>();
  const router = useRouter();
  const { toast } = useToast();
  const { t, locale } = useI18n();
  const [tab, setTab] = useState<Tab>("overview");
  const [sample] = useState(() => sampleFieldDetail(id));
  const { state: live, savedAt } = useFieldState(id);
  const field = sampleField(id);

  if (!field) {
    return (
      <SafeAreaView className="flex-1 gap-4 bg-background px-4 pt-2" edges={["top"]}>
        <ScreenHeader title={t("home.yourFields")} onBack={() => router.back()} />
        <Card>
          <Card.Body>
            <Typography.Paragraph color="muted">{t("field.notFound")}</Typography.Paragraph>
          </Card.Body>
        </Card>
      </SafeAreaView>
    );
  }

  const moisture = Math.round(live?.soil_moisture ?? field.soil_moisture_pct);
  const low = live?.thresholds.moisture_low ?? field.target_min_pct;
  const high = live?.thresholds.moisture_high ?? sample.target_max_pct;
  const maxLitres = live?.max_litres_day ?? sample.max_litres_day;
  const automation = live?.automation_enabled ?? sample.automation_enabled;
  const threshold = Math.round((live?.auto_threshold ?? sample.auto_threshold) * 100);
  const tone = moistureTone({ soil_moisture_pct: moisture, target_min_pct: low });

  const subtitle = `${field.crop} · ${field.stage} · ${field.area_ha.toLocaleString(locale)} ha`;
  const openDecision = (d: DecisionSummary) => {
    if (d.decision_id === SAMPLE_ADVICE_ID) router.push(adviceHref({ decision_id: "" }));
  };
  const addDevice = () => toast.show({ label: t("field.addDeviceSoon") });

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <ScreenHeader
          title={field.name}
          subtitle={subtitle}
          onBack={() => router.back()}
          trailing={
            <Chip color={tone} variant="soft">
              {t(`field.status.${tone}`)}
            </Chip>
          }
        />

        {savedAt && <OfflineBanner savedAt={savedAt} />}

        <Tabs value={tab} onValueChange={(v) => setTab(v as Tab)}>
          <Tabs.List>
            <Tabs.Indicator />
            {(["overview", "sensors", "history"] as const).map((value) => (
              <Tabs.Trigger key={value} value={value} className="min-h-11 flex-1">
                <Tabs.Label>{t(`field.${value}`)}</Tabs.Label>
              </Tabs.Trigger>
            ))}
          </Tabs.List>

          <Tabs.Content value="overview" className="gap-4 pt-4">
            <View className="gap-3">
              <View className="flex-row gap-3">
                <StatTile
                  label={t("field.soilMoisture")}
                  value={`${moisture}%`}
                  valueClassName={MOISTURE_TEXT[tone]}
                  caption={t("field.target", { low, high })}
                />
                <StatTile
                  label={t("field.waterToday")}
                  value={`${sample.water_today_l.toLocaleString(locale)} L`}
                  caption={t("field.dailyLimit", { litres: maxLitres.toLocaleString(locale) })}
                />
              </View>
              <View className="flex-row gap-3">
                <StatTile
                  label={t("field.soilTemp")}
                  value={`${sample.soil_temp_c}°C`}
                  caption={t(
                    sample.soil_temp_c > HOT_SOIL_C ? "field.tempHigh" : "field.tempNormal"
                  )}
                />
                <StatTile
                  label={t("field.automation")}
                  value={t(automation ? "field.on" : "field.off")}
                  caption={
                    automation
                      ? t("field.autoAbove", { percent: threshold })
                      : t("field.adviceOnly")
                  }
                />
              </View>
            </View>
            <DevicesCard devices={sample.devices} onAdd={addDevice} />
            <DecisionsCard
              title={t("field.recentDecisions")}
              decisions={sample.decisions.slice(0, RECENT)}
              onOpen={openDecision}
            />
          </Tabs.Content>

          <Tabs.Content value="sensors" className="gap-4 pt-4">
            <Card>
              <Card.Body className="gap-3">
                <Typography.Heading type="h5">{t("field.moistureChart")}</Typography.Heading>
                <MoistureChart points={sample.moisture_24h} target={low} />
              </Card.Body>
            </Card>
            <DevicesCard devices={sample.devices} onAdd={addDevice} />
          </Tabs.Content>

          <Tabs.Content value="history" className="pt-4">
            <DecisionsCard
              title={t("field.allDecisions")}
              decisions={sample.decisions}
              onOpen={openDecision}
            />
          </Tabs.Content>
        </Tabs>
      </ScrollView>
    </SafeAreaView>
  );
}
