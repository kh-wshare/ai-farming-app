// Screen 4 · Field detail: stats, devices, recent decisions (design canvas; FR-03, FR-08).
//
// Soil moisture, its target band, the daily water limit and automation come from farm-api's
// field state, and the devices from its device list. A soil reading can be entered by hand.
// Its decisions come from the field's history route. Water used, soil temperature and the
// moisture chart have no route yet: the sample
// fields show sample values, and other fields leave them out.
import { useLocalSearchParams, useRouter } from "expo-router";
import { Card, Chip, Spinner, Tabs, Typography } from "heroui-native";
import { type JSX, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { DecisionsCard } from "@/components/field/decisions-card";
import { DevicesCard } from "@/components/field/devices-card";
import { ManualReadingCard } from "@/components/field/manual-reading-card";
import { StatTile } from "@/components/field/stat-tile";
import { MOISTURE_TEXT } from "@/components/home/fields-card";
import { MoistureChart } from "@/components/moisture-chart";
import { OfflineBanner } from "@/components/offline-banner";
import { ScreenHeader } from "@/components/screen-header";
import { useI18n } from "@/lib/i18n";
import { adviceHref, pairHref } from "@/lib/routes";
import {
  type DecisionSummary,
  moistureTone,
  SAMPLE_ADVICE_ID,
  sampleField,
  sampleFieldDetail,
} from "@/lib/sample-data";
import { useDevices } from "@/lib/use-devices";
import { useFieldDecisions } from "@/lib/use-field-decisions";
import { useFieldState } from "@/lib/use-field-state";
import { useFieldSummary } from "@/lib/use-fields";

/** Soil above this is hot enough to stress most crops. */
const HOT_SOIL_C = 35;
const RECENT = 3;

type Tab = "overview" | "sensors" | "history";

export default function FieldScreen(): JSX.Element {
  const { id } = useLocalSearchParams<{ id: string }>();
  const router = useRouter();
  const { t, locale } = useI18n();
  const [tab, setTab] = useState<Tab>("overview");
  const [sample] = useState(() => (sampleField(id) ? sampleFieldDetail(id) : null));
  const { state: live, savedAt, reload } = useFieldState(id);
  const field = useFieldSummary(id);
  const devices = useDevices(id, sample?.devices ?? null);
  const history = useFieldDecisions(id);

  if (field === undefined) {
    return (
      <SafeAreaView className="flex-1 items-center justify-center bg-background">
        <Spinner />
      </SafeAreaView>
    );
  }
  if (field === null) {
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

  const reading = live ? live.soil_moisture : field.soil_moisture_pct;
  const moisture = reading === null ? null : Math.round(reading);
  const low = live?.thresholds.moisture_low ?? field.target_min_pct;
  const high = live?.thresholds.moisture_high ?? sample?.target_max_pct ?? null;
  const automation = live?.automation_enabled ?? sample?.automation_enabled ?? false;
  const threshold = Math.round((live?.auto_threshold ?? sample?.auto_threshold ?? 0.85) * 100);
  const tone =
    moisture === null ? null : moistureTone({ soil_moisture_pct: moisture, target_min_pct: low });

  const subtitle = `${field.crop} · ${field.stage} · ${field.area_ha.toLocaleString(locale)} ha`;
  const openDecision = (d: DecisionSummary) => {
    if (d.decision_id === SAMPLE_ADVICE_ID) router.push(adviceHref({ decision_id: "" }));
    else if (history) router.push(adviceHref(d));
  };
  const addDevice = () => router.push(pairHref(id));
  const devicesCard =
    devices === null ? <Spinner /> : <DevicesCard devices={devices} onAdd={addDevice} />;
  const decisions = history ?? sample?.decisions ?? [];

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <ScreenHeader
          title={field.name}
          subtitle={subtitle}
          onBack={() => router.back()}
          trailing={
            tone && (
              <Chip color={tone} variant="soft">
                {t(`field.status.${tone}`)}
              </Chip>
            )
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
                  value={moisture === null ? "—" : `${moisture}%`}
                  valueClassName={tone ? MOISTURE_TEXT[tone] : undefined}
                  caption={
                    moisture === null
                      ? t("home.noReading")
                      : high === null
                        ? t("field.targetFrom", { low })
                        : t("field.target", { low, high })
                  }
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
              {sample && (
                <View className="flex-row gap-3">
                  <StatTile
                    label={t("field.waterToday")}
                    value={`${sample.water_today_l.toLocaleString(locale)} L`}
                    caption={t("field.dailyLimit", {
                      litres: (live?.max_litres_day ?? sample.max_litres_day).toLocaleString(
                        locale
                      ),
                    })}
                  />
                  <StatTile
                    label={t("field.soilTemp")}
                    value={`${sample.soil_temp_c}°C`}
                    caption={t(
                      sample.soil_temp_c > HOT_SOIL_C ? "field.tempHigh" : "field.tempNormal"
                    )}
                  />
                </View>
              )}
            </View>
            {devices !== null && devices.length === 0 && (
              <ManualReadingCard fieldId={id} onSaved={reload} />
            )}
            {devicesCard}
            {decisions.length > 0 && (
              <DecisionsCard
                title={t("field.recentDecisions")}
                decisions={decisions.slice(0, RECENT)}
                onOpen={openDecision}
              />
            )}
          </Tabs.Content>

          <Tabs.Content value="sensors" className="gap-4 pt-4">
            {sample && (
              <Card>
                <Card.Body className="gap-3">
                  <Typography.Heading type="h5">{t("field.moistureChart")}</Typography.Heading>
                  <MoistureChart points={sample.moisture_24h} target={low} />
                </Card.Body>
              </Card>
            )}
            {devicesCard}
            <ManualReadingCard fieldId={id} onSaved={reload} />
          </Tabs.Content>

          <Tabs.Content value="history" className="pt-4">
            {decisions.length > 0 ? (
              <DecisionsCard
                title={t("field.allDecisions")}
                decisions={decisions}
                onOpen={openDecision}
              />
            ) : (
              <Typography.Paragraph color="muted">{t("field.noDecisions")}</Typography.Paragraph>
            )}
          </Tabs.Content>
        </Tabs>
      </ScrollView>
    </SafeAreaView>
  );
}
