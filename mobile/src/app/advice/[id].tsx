// Screen 3 · Advice detail: why, chart, safety checks, auto-water switch (design canvas; FR-09,
// FR-10, FR-11). Opened from Home, Alerts and a field's decisions.
//
// The feed item gives the action, reason and confidence. The reasoning, moisture history and
// guard results come from decision_log, which farm-api does not serve yet, so they are shown
// only for the sample advice. Automation comes from the field's live state when it loads.
import { Ionicons } from "@expo/vector-icons";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, Card, Skeleton, Switch, Typography, useThemeColor, useToast } from "heroui-native";
import { type JSX, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { IconTile } from "@/components/icon-tile";
import { MoistureChart } from "@/components/moisture-chart";
import { type BarTone, ProgressBar } from "@/components/progress-bar";
import { ReportWrongDialog } from "@/components/report-wrong-dialog";
import { ScreenHeader } from "@/components/screen-header";
import { TextLink } from "@/components/text-link";
import { api, type FeedItem } from "@/lib/api";
import { useFeed } from "@/lib/feed";
import { type MessageKey, timeAgo, useI18n } from "@/lib/i18n";
import {
  SAMPLE_ADVICE_DETAIL,
  SAMPLE_ADVICE_ID,
  sampleAdvice,
  sampleField,
} from "@/lib/sample-data";
import { useAnswer } from "@/lib/use-answer";
import { useFieldState } from "@/lib/use-field-state";

type Level = { min: number; label: MessageKey; tone: BarTone; text: string };

const LOW: Level = {
  min: 0,
  label: "advice.level.low",
  tone: "danger",
  text: "text-danger-soft-foreground",
};
const LEVELS: Level[] = [
  { min: 0.85, label: "advice.level.high", tone: "success", text: "text-success-soft-foreground" },
  { min: 0.6, label: "advice.level.medium", tone: "warning", text: "text-warning-soft-foreground" },
];

function confidenceLevel(confidence: number): Level {
  return LEVELS.find((l) => confidence >= l.min) ?? LOW;
}

export default function AdviceScreen(): JSX.Element {
  const { id } = useLocalSearchParams<{ id: string }>();
  const router = useRouter();
  const { t } = useI18n();
  const feed = useFeed();
  const [sample] = useState(() => sampleAdvice());

  const isSample = id === SAMPLE_ADVICE_ID;
  const advice = isSample ? sample : feed.items.find((i) => i.decision_id === id);

  return (
    <SafeAreaView className="bg-background" style={{ flex: 1 }} edges={["top", "bottom"]}>
      {advice ? (
        <AdviceDetail advice={advice} isSample={isSample} />
      ) : (
        <View className="gap-4 px-4 pt-2">
          <ScreenHeader title={t("advice.title.irrigation")} onBack={() => router.back()} />
          {feed.state === "loading" ? (
            <Skeleton className="h-40 w-full rounded-3xl" />
          ) : (
            <Card>
              <Card.Body>
                <Typography.Paragraph color="muted">{t("advice.notFound")}</Typography.Paragraph>
              </Card.Body>
            </Card>
          )}
        </View>
      )}
    </SafeAreaView>
  );
}

function AdviceDetail({ advice, isSample }: { advice: FeedItem; isSample: boolean }): JSX.Element {
  const router = useRouter();
  const { toast } = useToast();
  const { t, locale } = useI18n();
  const { busy, send } = useAnswer();
  const [reporting, setReporting] = useState(false);

  const kind = advice.kind ?? "irrigation";
  const detail = isSample ? SAMPLE_ADVICE_DETAIL : null;
  const field = sampleField(advice.field_id);
  const level = confidenceLevel(advice.confidence);
  const percent = Math.round(advice.confidence * 100);

  const { state: fieldState, savedAt } = useFieldState(advice.field_id);
  const [autoOverride, setAutoOverride] = useState<boolean | null>(null);
  const autoEnabled = autoOverride ?? fieldState?.automation_enabled ?? false;
  const autoThreshold = Math.round((fieldState?.auto_threshold ?? 0.85) * 100);

  async function setAutomation(enabled: boolean): Promise<void> {
    setAutoOverride(enabled);
    if (!fieldState || savedAt) {
      // Not connected: nothing to save it to.
      toast.show(
        savedAt
          ? { label: t("home.offlineTitle") }
          : { label: t("home.sampleTitle"), description: t("home.sampleBody") }
      );
      setAutoOverride(null);
      return;
    }
    try {
      await api.setAutomation(advice.field_id, enabled);
      toast.show({
        variant: "success",
        label: enabled ? t("advice.autoOn") : t("advice.autoOff"),
      });
    } catch {
      setAutoOverride(null);
      toast.show({ variant: "danger", label: t("advice.autoFailed") });
    }
  }

  async function answer(action: "accept" | "snooze" | "reject", note?: string): Promise<void> {
    if (await send(advice, action, note)) {
      setReporting(false);
      router.back();
    }
  }

  const subtitle = [field?.name, timeAgo(advice.created_at, t)].filter(Boolean).join(" · ");
  const isOpen = advice.status === "new";

  return (
    <>
      <ScrollView style={{ flex: 1 }} contentContainerClassName="gap-4 px-4 pb-6 pt-2">
        <ScreenHeader
          title={t(`advice.title.${kind}`)}
          subtitle={subtitle}
          onBack={() => router.back()}
        />

        <Card>
          <Card.Body className="gap-3">
            <Typography.Heading type="h3">
              {advice.litres !== undefined
                ? t("advice.waterNow", { litres: advice.litres.toLocaleString(locale) })
                : advice.title}
            </Typography.Heading>
            {advice.minutes !== undefined && (
              <Typography.Paragraph color="muted">
                {t("advice.minutes", { minutes: advice.minutes })}
              </Typography.Paragraph>
            )}
            <View className="gap-2">
              <View className="flex-row items-center justify-between">
                <Typography weight="semibold">{t("advice.confidence")}</Typography>
                <Typography weight="semibold" className={level.text}>
                  {t("advice.confidenceValue", { percent, level: t(level.label) })}
                </Typography>
              </View>
              <ProgressBar value={percent} tone={level.tone} label={t("advice.confidence")} />
            </View>
          </Card.Body>
        </Card>

        <Card>
          <Card.Body className="gap-4">
            <Typography.Heading type="h5">{t("advice.why")}</Typography.Heading>
            {detail ? (
              detail.reasons.map((r) => (
                <View key={r.lead} className="flex-row gap-3">
                  <IconTile icon={r.icon} tone={r.tone} />
                  <Typography.Paragraph className="flex-1">
                    <Typography weight="bold">{r.lead}</Typography>
                    {` ${r.rest}`}
                  </Typography.Paragraph>
                </View>
              ))
            ) : (
              <Typography.Paragraph>{advice.reason}</Typography.Paragraph>
            )}
            {detail && <MoistureChart points={detail.moisture_24h} target={detail.target_pct} />}
          </Card.Body>
        </Card>

        {detail && detail.checks.length > 0 && (
          <Card>
            <Card.Body className="gap-3">
              <Typography.Heading type="h5">{t("advice.checksPassed")}</Typography.Heading>
              <View className="flex-row flex-wrap gap-2">
                {detail.checks.map((check) => (
                  <CheckChip key={check}>{check}</CheckChip>
                ))}
              </View>
            </Card.Body>
          </Card>
        )}

        {kind === "irrigation" && (
          <Card>
            <Card.Body className="flex-row items-center gap-4">
              <View className="flex-1">
                <Typography weight="semibold">{t("advice.autoTitle")}</Typography>
                <Typography.Paragraph type="body-sm" color="muted">
                  {t("advice.autoBody", { percent: autoThreshold })}
                </Typography.Paragraph>
              </View>
              <Switch
                isSelected={autoEnabled}
                onSelectedChange={(on) => void setAutomation(on)}
                accessibilityLabel={t("advice.autoTitle")}
              />
            </Card.Body>
          </Card>
        )}
      </ScrollView>

      {isOpen && (
        <View className="gap-1 border-t border-separator bg-background px-4 pt-4">
          <View className="flex-row gap-2">
            <Button
              size="lg"
              variant="secondary"
              onPress={() => void answer("snooze")}
              isDisabled={busy}
            >
              {t("home.later")}
            </Button>
            {kind === "irrigation" && (
              <Button
                size="lg"
                className="flex-1"
                onPress={() => void answer("accept")}
                isDisabled={busy}
              >
                {t("home.startWatering")}
              </Button>
            )}
          </View>
          <View className="items-center">
            <TextLink tone="danger" onPress={() => setReporting(true)} isDisabled={busy}>
              {t("advice.wrong")}
            </TextLink>
          </View>
        </View>
      )}

      <ReportWrongDialog
        isOpen={reporting}
        onOpenChange={setReporting}
        busy={busy}
        onSend={(note) => void answer("reject", note || undefined)}
      />
    </>
  );
}

function CheckChip({ children }: { children: string }): JSX.Element {
  const color = useThemeColor("success-soft-foreground");
  return (
    <View className="min-h-9 flex-row items-center gap-1.5 rounded-full bg-success-soft px-3 py-1.5">
      <Ionicons name="checkmark" size={16} color={color} />
      <Typography type="body-sm" weight="medium" className="text-success-soft-foreground">
        {children}
      </Typography>
    </View>
  );
}
