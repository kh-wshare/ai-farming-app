// Screen 6 · Alerts, offline state: saved data, pending sync, severe weather (design canvas;
// FR-12, FR-17).
//
// New advice and answers waiting to sync come from the feed and its outbox (lib/feed.tsx).
// Other notifications, such as a valve that did not answer, come from GET /v1/alerts
// (lib/use-alerts.ts). Demo sign-in, which has no server, shows the sample alerts and the
// severe weather card instead; the server sends no weather alerts yet (UC-4).
import { Ionicons } from "@expo/vector-icons";
import { useRouter } from "expo-router";
import { Card, Separator, Typography, useThemeColor } from "heroui-native";
import { Fragment, type JSX, useState } from "react";
import { Pressable, RefreshControl, ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ChoicePill } from "@/components/choice-pill";
import { IconTile, type IoniconName, type Tone } from "@/components/icon-tile";
import { OfflineBanner } from "@/components/offline-banner";
import { alertCategory } from "@/lib/alerts";
import { DEMO_AUTH, type FeedbackAction } from "@/lib/api";
import { useFeed } from "@/lib/feed";
import { clockTime, dayTime, type MessageKey, useI18n } from "@/lib/i18n";
import { adviceHref } from "@/lib/routes";
import {
  type AlertCategory,
  SAMPLE_FIELDS,
  sampleAlerts,
  sampleField,
  sampleSevereWeather,
  type SevereWeather,
} from "@/lib/sample-data";
import { useAlerts } from "@/lib/use-alerts";
import { useFields } from "@/lib/use-fields";

type Filter = "all" | AlertCategory;

const FILTERS: Filter[] = ["all", "weather", "fields", "devices"];

/** The button the farmer pressed, as the alert names it. */
const ACTION_LABEL: Record<FeedbackAction, MessageKey> = {
  accept: "home.startWatering",
  snooze: "home.later",
  reject: "advice.wrongShort",
};

type Row = {
  id: string;
  category: AlertCategory;
  icon: IoniconName;
  tone: Tone;
  title: string;
  detail: string;
  onPress?: () => void;
};

export default function AlertsTab(): JSX.Element {
  const router = useRouter();
  const i18n = useI18n();
  const { t, locale } = i18n;
  const feed = useFeed();
  const [filter, setFilter] = useState<Filter>("all");
  const [refreshing, setRefreshing] = useState(false);
  const [severe] = useState(() => (DEMO_AUTH ? sampleSevereWeather() : null));
  const [samples] = useState(() => (DEMO_AUTH ? sampleAlerts() : []));
  const { alerts, refresh: refreshAlerts } = useAlerts();
  const { fields } = useFields();
  const fieldName = (id: string | undefined): string =>
    (id && (fields?.find((f) => f.field_id === id) ?? sampleField(id))?.name) || "";

  async function refresh(): Promise<void> {
    setRefreshing(true);
    await Promise.all([feed.refresh(), refreshAlerts()]);
    setRefreshing(false);
  }

  const rows: Row[] = [
    ...feed.items
      .filter((item) => item.status === "new")
      .map<Row>((item) => ({
        id: `advice-${item.decision_id || "sample"}`,
        category: "fields",
        icon: "water-outline",
        tone: "water",
        title: t("alerts.newAdvice", { title: item.title }),
        detail: [
          clockTime(item.created_at, locale),
          item.litres === undefined ? undefined : `${item.litres.toLocaleString(locale)} L`,
        ]
          .filter(Boolean)
          .join(" · "),
        onPress: () => router.push(adviceHref(item)),
      })),
    ...feed.queued.map<Row>((q) => ({
      id: `queued-${q.id}`,
      category: "fields",
      icon: "time-outline",
      tone: "default",
      title: t("alerts.waiting", {
        action: t(ACTION_LABEL[q.action]),
        field: fieldName(q.field_id),
      }),
      detail: t("alerts.savedOnPhone", { time: clockTime(q.queued_at, locale) }),
    })),
    ...alerts.flatMap<Row>((a) => {
      const category = alertCategory(a);
      if (!category) return [];
      const severe = a.severity === "severe";
      return [
        {
          id: `alert-${a.alert_id}`,
          category,
          icon: severe ? "warning-outline" : "notifications-outline",
          tone: severe ? "danger" : "default",
          title: a.title,
          detail: [a.body, fieldName(a.field_id), dayTime(a.sent_at, i18n, { midSentence: true })]
            .filter(Boolean)
            .join(" · "),
        },
      ];
    }),
    ...samples.map<Row>((a) => ({
      id: a.id,
      category: a.category,
      icon: a.icon === "battery" ? "battery-dead-outline" : "checkmark",
      tone: a.icon === "battery" ? "warning" : "success",
      title: a.title,
      detail: `${a.detail} · ${dayTime(a.at, i18n, { midSentence: true })}`,
    })),
  ];

  const shown = rows.filter((r) => filter === "all" || r.category === filter);
  const showSevere = severe !== null && (filter === "all" || filter === "weather");

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView
        contentContainerClassName="gap-4 px-4 pb-8 pt-2"
        refreshControl={<RefreshControl refreshing={refreshing} onRefresh={() => void refresh()} />}
      >
        <Typography.Heading type="h2">{t("alerts.title")}</Typography.Heading>

        {feed.state === "offline" && <OfflineBanner savedAt={feed.savedAt} />}

        <ScrollView
          horizontal
          showsHorizontalScrollIndicator={false}
          contentContainerClassName="gap-2"
          accessibilityRole="radiogroup"
        >
          {FILTERS.map((f) => (
            <ChoicePill
              key={f}
              label={t(`alerts.filter.${f}`)}
              selected={filter === f}
              onPress={() => setFilter(f)}
            />
          ))}
        </ScrollView>

        {showSevere && <SevereWeatherCard alert={severe} />}

        {shown.length > 0 ? (
          <Card>
            <Card.Body>
              {shown.map((row, i) => (
                <Fragment key={row.id}>
                  {i > 0 && <Separator className="my-3" />}
                  <AlertRow row={row} />
                </Fragment>
              ))}
            </Card.Body>
          </Card>
        ) : (
          !showSevere && (
            <Card>
              <Card.Body>
                <Typography.Paragraph color="muted">{t("alerts.empty")}</Typography.Paragraph>
              </Card.Body>
            </Card>
          )
        )}
      </ScrollView>
    </SafeAreaView>
  );
}

function AlertRow({ row }: { row: Row }): JSX.Element {
  const content = (
    <View className="min-h-12 flex-row items-center gap-4">
      <IconTile icon={row.icon} tone={row.tone} />
      <View className="flex-1">
        <Typography weight="semibold">{row.title}</Typography>
        <Typography.Paragraph type="body-sm" color="muted">
          {row.detail}
        </Typography.Paragraph>
      </View>
    </View>
  );
  return row.onPress ? (
    <Pressable onPress={row.onPress} accessibilityRole="button">
      {content}
    </Pressable>
  ) : (
    content
  );
}

/** Severe weather warning: red outline, what to do, and how many fields it affects. */
function SevereWeatherCard({ alert }: { alert: SevereWeather }): JSX.Element {
  const { t, locale } = useI18n();
  const danger = useThemeColor("danger-soft-foreground");
  const sent = [
    t("alerts.sentAt", { time: clockTime(alert.sent_at, locale) }),
    alert.by_sms ? t("alerts.alsoSms") : undefined,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <Card className="border-2 border-danger/40" accessibilityRole="alert">
      <Card.Body className="gap-3">
        <View className="flex-row flex-wrap items-center gap-x-3 gap-y-1">
          <View className="flex-row items-center gap-1.5 rounded-full bg-danger-soft px-3 py-1.5">
            <Ionicons name="warning-outline" size={16} color={danger} />
            <Typography type="body-sm" weight="semibold" className="text-danger-soft-foreground">
              {t("alerts.severe")}
            </Typography>
          </View>
          <Typography.Paragraph type="body-sm" color="muted">
            {sent}
          </Typography.Paragraph>
        </View>
        <Typography.Heading type="h4">{alert.title}</Typography.Heading>
        <View className="gap-1">
          {alert.steps.map((step) => (
            <View key={step} className="flex-row gap-2 pl-1">
              <Typography.Paragraph>•</Typography.Paragraph>
              <Typography.Paragraph className="flex-1">{step}</Typography.Paragraph>
            </View>
          ))}
        </View>
        <Typography.Paragraph type="body-sm" color="muted">
          {alert.fields_affected === SAMPLE_FIELDS.length
            ? t("alerts.affectsAll", { count: alert.fields_affected })
            : t("alerts.affectsSome", { count: alert.fields_affected })}
        </Typography.Paragraph>
      </Card.Body>
    </Card>
  );
}
