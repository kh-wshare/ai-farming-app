// Screen 2 · Home: weather, today's advice, fields (design canvas; FR-09, FR-17 offline).
import { useRouter } from "expo-router";
import { Card, Chip, Skeleton, Typography, useToast } from "heroui-native";
import { type JSX, useEffect, useState } from "react";
import { Alert, RefreshControl, ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { AdviceCard } from "@/components/home/advice-card";
import { FieldsCard } from "@/components/home/fields-card";
import { HomeHeader } from "@/components/home/home-header";
import { WeatherCard } from "@/components/home/weather-card";
import { OfflineBanner } from "@/components/offline-banner";
import { TextLink } from "@/components/text-link";
import { api, DEMO_FARMER_ID, type FeedbackAction, type FeedItem } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";
import { SAMPLE_FIELDS, SAMPLE_WEATHER, sampleAdvice } from "@/lib/sample-data";

type Feed =
  | { state: "loading" }
  | { state: "live"; items: FeedItem[] }
  | { state: "offline"; items: FeedItem[] };

/** The farmer's feed, or the sample advice when farm-api can't be reached. */
async function fetchFeed(farmerId: string): Promise<Feed> {
  try {
    const { items } = await api.feed(farmerId, 10);
    return { state: "live", items };
  } catch {
    return { state: "offline", items: [sampleAdvice()] };
  }
}

export default function HomeTab(): JSX.Element {
  const router = useRouter();
  const { toast } = useToast();
  const { t } = useI18n();
  const { session, signOut } = useAuth();
  const [feed, setFeed] = useState<Feed>({ state: "loading" });
  const [refreshing, setRefreshing] = useState(false);
  const [sending, setSending] = useState(false);

  const farmerId = session?.user.user_id ?? DEMO_FARMER_ID;

  useEffect(() => {
    let current = true;
    void fetchFeed(farmerId).then((next) => {
      if (current) setFeed(next);
    });
    return () => {
      current = false;
    };
  }, [farmerId]);

  async function refresh(): Promise<void> {
    setRefreshing(true);
    setFeed(await fetchFeed(farmerId));
    setRefreshing(false);
  }

  const items = feed.state === "loading" ? [] : feed.items;
  const pending = items.filter((i) => i.status === "new");
  const advice = pending[0];

  async function answer(item: FeedItem, action: FeedbackAction): Promise<void> {
    if (item.decision_id === "") {
      toast.show({ label: t("home.sampleTitle"), description: t("home.sampleBody") });
      return;
    }
    setSending(true);
    try {
      await api.feedback(item.decision_id, action);
      const status =
        action === "accept" ? "accepted" : action === "snooze" ? "snoozed" : "rejected";
      setFeed((f) =>
        f.state === "loading"
          ? f
          : {
              ...f,
              items: f.items.map((i) =>
                i.decision_id === item.decision_id ? { ...i, status } : i
              ),
            }
      );
      toast.show({
        variant: "success",
        label: action === "accept" ? t("home.startedTitle") : t("home.snoozedTitle"),
      });
    } catch {
      toast.show({ variant: "danger", label: t("home.sendFailed") });
    } finally {
      setSending(false);
    }
  }

  function confirmSignOut(): void {
    Alert.alert(t("home.signOutTitle"), undefined, [
      { text: t("home.cancel"), style: "cancel" },
      { text: t("home.signOut"), style: "destructive", onPress: () => void signOut() },
    ]);
  }

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView
        contentContainerClassName="gap-5 px-4 pb-8 pt-2"
        refreshControl={<RefreshControl refreshing={refreshing} onRefresh={() => void refresh()} />}
      >
        <HomeHeader
          name={session?.user.name ?? ""}
          hasUnread={pending.length > 0}
          onAlerts={() => router.push("/alerts")}
          onAccount={confirmSignOut}
        />

        {feed.state === "offline" && <OfflineBanner />}

        <WeatherCard weather={SAMPLE_WEATHER} />

        <View className="gap-3">
          <View className="flex-row items-center justify-between">
            <Typography.Heading type="h5">{t("home.attention")}</Typography.Heading>
            {pending.length > 0 && (
              <Chip color="success" variant="soft" size="sm">
                {t("home.newCount", { count: pending.length })}
              </Chip>
            )}
          </View>

          {feed.state === "loading" ? (
            <Card>
              <Card.Body className="gap-3">
                <Skeleton className="h-7 w-28 rounded-full" />
                <Skeleton className="h-6 w-3/4 rounded-md" />
                <Skeleton className="h-12 w-full rounded-md" />
                <Skeleton className="h-12 w-full rounded-2xl" />
              </Card.Body>
            </Card>
          ) : advice ? (
            <AdviceCard
              advice={advice}
              busy={sending}
              onStart={() => void answer(advice, "accept")}
              onLater={() => void answer(advice, "snooze")}
              onDetails={() => toast.show({ label: t("home.detailsSoon") })}
            />
          ) : (
            <Card>
              <Card.Body>
                <Typography.Paragraph color="muted">{t("home.allDone")}</Typography.Paragraph>
              </Card.Body>
            </Card>
          )}
        </View>

        <View className="gap-3">
          <View className="flex-row items-center justify-between">
            <Typography.Heading type="h5">{t("home.yourFields")}</Typography.Heading>
            <TextLink onPress={() => router.push("/fields")}>{t("home.seeAll")}</TextLink>
          </View>
          <FieldsCard fields={SAMPLE_FIELDS} onOpen={() => router.push("/fields")} />
        </View>
      </ScrollView>
    </SafeAreaView>
  );
}
