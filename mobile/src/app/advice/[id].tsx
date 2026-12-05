// Screen 3 · Advice detail: why, chart, safety checks, auto-water switch (design canvas; FR-09,
// FR-10, FR-11). Opened from Home, Alerts and a field's decisions.
//
// The feed item gives the action, reason and confidence. The reasons, the moisture chart and the
// safety checks come from `GET /v1/decisions/{id}` when it answers; offline, the screen shows the
// feed item's reason only. Automation comes from the field's live state when it loads.
import { Ionicons } from "@expo/vector-icons";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, Card, Skeleton, Switch, Typography, useThemeColor, useToast } from "heroui-native";
import { type JSX, useEffect, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { IconTile, type IoniconName } from "@/components/icon-tile";
import { MoistureChart } from "@/components/moisture-chart";
import { type BarTone, ProgressBar } from "@/components/progress-bar";
import { ReportWrongDialog } from "@/components/report-wrong-dialog";
import { ScreenHeader } from "@/components/screen-header";
import { TextLink } from "@/components/text-link";
import {
  adviceTitle,
  asksToWater,
  CHECK_LABEL,
  notAutomaticBecause,
  type Reason,
  reasons,
  timeuuidTime,
} from "@/lib/advice";
import { api, type DecisionDetail, type FeedItem } from "@/lib/api";
import { useFeed } from "@/lib/feed";
import { type MessageKey, timeAgo, useI18n } from "@/lib/i18n";
import { SAMPLE_ADVICE_DETAIL, SAMPLE_ADVICE_ID, sampleAdvice } from "@/lib/sample-data";
import { useAnswer } from "@/lib/use-answer";
import { useFieldState } from "@/lib/use-field-state";
import { useFieldSummary } from "@/lib/use-fields";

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
  const detail = useDecision(isSample ? undefined : id);
  // Opened from a field's history, the decision may be older than the feed's newest items.
  const advice = isSample
    ? sample
    : (feed.items.find((i) => i.decision_id === id) ?? (detail ? feedItemOf(detail) : undefined));

  return (
    <SafeAreaView className="bg-background" style={{ flex: 1 }} edges={["top", "bottom"]}>
      {advice ? (
        <AdviceDetail advice={advice} isSample={isSample} detail={detail ?? null} />
      ) : (
        <View className="gap-4 px-4 pt-2">
          <ScreenHeader title={t("advice.title.irrigation")} onBack={() => router.back()} />
          {feed.state === "loading" || detail === undefined ? (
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

/**
 * The decision's explanation from farm-api: undefined while it loads, null when it can't be
 * reached or is not the farmer's.
 */
function useDecision(id: string | undefined): DecisionDetail | null | undefined {
  const [found, setFound] = useState<{ id: string; detail: DecisionDetail | null }>();
  useEffect(() => {
    if (!id) return;
    let current = true;
    api
      .decision(id)
      .then((detail) => current && setFound({ id, detail }))
      .catch(() => current && setFound({ id, detail: null }));
    return () => {
      current = false;
    };
  }, [id]);
  if (!id) return null;
  return found && found.id === id ? found.detail : undefined;
}

function feedItemOf(d: DecisionDetail): FeedItem {
  return {
    created_at: d.decision_id,
    field_id: d.field_id,
    decision_id: d.decision_id,
    title: d.title,
    reason: d.reason,
    confidence: d.confidence,
    status: d.status,
    action: d.action === "other" ? undefined : d.action,
    litres: d.litres ?? undefined,
  };
}

type Props = { advice: FeedItem; isSample: boolean; detail: DecisionDetail | null };

function AdviceDetail({ advice, isSample, detail: live }: Props): JSX.Element {
  const router = useRouter();
  const { toast } = useToast();
  const { t, locale } = useI18n();
  const { busy, send } = useAnswer();
  const [reporting, setReporting] = useState(false);

  const kind = advice.kind ?? "irrigation";
  const sample = isSample ? SAMPLE_ADVICE_DETAIL : null;
  const field = useFieldSummary(advice.field_id);
  const title = adviceTitle(advice, (n) => n.toLocaleString(locale));
  // Severe weather (UC-4) and pests nearby (card #30) are not about soil moisture: no moisture
  // reasons, chart or automation.
  const isWeather = advice.action === "weather";
  const isOutbreak = advice.action === "outbreak";
  const isAlert = isWeather || isOutbreak;
  const why: Reason[] = live && !isAlert ? reasons(live) : [];
  const chart = isAlert
    ? null
    : sample
      ? { points: sample.moisture_24h, target: sample.target_pct }
      : live && live.moisture_24h.length >= 2
        ? { points: live.moisture_24h.map((p) => p.pct), target: live.target?.low ?? 0 }
        : null;
  const checks = sample
    ? sample.checks
    : (live?.checks_passed ?? []).flatMap((c) => {
        const key = CHECK_LABEL[c];
        return key ? [t(key)] : [];
      });
  const notAuto = live ? notAutomaticBecause(live) : null;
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

  const at = timeuuidTime(advice.created_at) ?? advice.created_at;
  const subtitle = [field?.name, timeAgo(at, t)].filter(Boolean).join(" · ");
  const waters = asksToWater(advice);
  const isOpen = advice.status === "new";

  return (
    <>
      <ScrollView style={{ flex: 1 }} contentContainerClassName="gap-4 px-4 pb-6 pt-2">
        <ScreenHeader
          title={
            isWeather
              ? t("advice.title.weather")
              : isOutbreak
                ? t("advice.title.outbreak")
                : t(`advice.title.${kind}`)
          }
          subtitle={subtitle}
          onBack={() => router.back()}
        />

        <Card>
          <Card.Body className="gap-3">
            <Typography.Heading type="h3">
              {typeof title === "string"
                ? advice.litres !== undefined
                  ? t("advice.waterNow", { litres: advice.litres.toLocaleString(locale) })
                  : title
                : t(title.key, title.params)}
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
            {sample ? (
              sample.reasons.map((r) => (
                <View key={r.lead} className="flex-row gap-3">
                  <IconTile icon={r.icon} tone={r.tone} />
                  <Typography.Paragraph className="flex-1">
                    <Typography weight="bold">{r.lead}</Typography>
                    {` ${r.rest}`}
                  </Typography.Paragraph>
                </View>
              ))
            ) : (
              <>
                {why.map((r) => (
                  <View key={r.lead.key} className="flex-row gap-3">
                    <IconTile icon={r.icon as IoniconName} tone={r.tone} />
                    <Typography.Paragraph className="flex-1">
                      <Typography weight="bold">{t(r.lead.key, r.lead.params)}</Typography>
                      {r.rest ? ` ${t(r.rest.key, r.rest.params)}` : ""}
                    </Typography.Paragraph>
                  </View>
                ))}
                <Typography.Paragraph color={why.length > 0 ? "muted" : undefined}>
                  {advice.reason}
                </Typography.Paragraph>
              </>
            )}
            {chart && <MoistureChart points={chart.points} target={chart.target} />}
          </Card.Body>
        </Card>

        {(checks.length > 0 || notAuto) && (
          <Card>
            <Card.Body className="gap-3">
              {checks.length > 0 && (
                <>
                  <Typography.Heading type="h5">{t("advice.checksPassed")}</Typography.Heading>
                  <View className="flex-row flex-wrap gap-2">
                    {checks.map((check) => (
                      <CheckChip key={check}>{check}</CheckChip>
                    ))}
                  </View>
                </>
              )}
              {notAuto && <Typography.Paragraph color="muted">{t(notAuto)}</Typography.Paragraph>}
            </Card.Body>
          </Card>
        )}

        {kind === "irrigation" && !isAlert && (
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
                // The switch is 24 px tall: widen the tap area to 44 px.
                hitSlop={10}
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
            {waters && (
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
