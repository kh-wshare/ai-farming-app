import { Ionicons } from "@expo/vector-icons";
import { Button, Card, Typography, useThemeColor } from "heroui-native";
import type { ComponentProps, JSX } from "react";
import { View } from "react-native";

import type { FeedItem } from "@/lib/api";
import { type MessageKey, timeAgo, useI18n } from "@/lib/i18n";
import { useWaterColor } from "@/lib/theme";

type IoniconName = ComponentProps<typeof Ionicons>["name"];

const KIND: Record<NonNullable<FeedItem["kind"]>, { label: MessageKey; icon: IoniconName }> = {
  irrigation: { label: "advice.irrigation", icon: "water-outline" },
  pest: { label: "advice.pest", icon: "bug-outline" },
  fertilizer: { label: "advice.fertilizer", icon: "flask-outline" },
};

type Props = {
  advice: FeedItem;
  busy: boolean;
  onStart: () => void;
  onLater: () => void;
  onDetails: () => void;
};

/** Today's advice: what to do, why, how much, and the two answers a farmer can give. */
export function AdviceCard({ advice, busy, onStart, onLater, onDetails }: Props): JSX.Element {
  const { t, locale } = useI18n();
  const water = useWaterColor();
  const foreground = useThemeColor("foreground");
  const muted = useThemeColor("muted");
  const kind = KIND[advice.kind ?? "irrigation"];
  const isWatering = (advice.kind ?? "irrigation") === "irrigation";

  return (
    <Card>
      <Card.Body className="gap-4">
        <View className="flex-row flex-wrap items-center justify-between gap-2">
          <View className="flex-row items-center gap-1.5 rounded-full bg-water-soft px-3 py-1.5">
            <Ionicons name={kind.icon} size={16} color={water} />
            <Typography type="body-sm" weight="semibold" className="text-water">
              {t(kind.label)}
            </Typography>
          </View>
          <Typography.Paragraph type="body-sm" color="muted">
            {t("home.confidentAgo", {
              percent: Math.round(advice.confidence * 100),
              ago: timeAgo(advice.created_at, t),
            })}
          </Typography.Paragraph>
        </View>

        <View className="gap-1">
          <Typography.Heading type="h4">{advice.title}</Typography.Heading>
          <Typography.Paragraph color="muted">{advice.reason}</Typography.Paragraph>
        </View>

        {(advice.litres !== undefined || advice.minutes !== undefined) && (
          <View className="flex-row gap-2">
            {advice.litres !== undefined && (
              <Fact icon="water-outline" color={water}>
                {`${advice.litres.toLocaleString(locale)} L`}
              </Fact>
            )}
            {advice.minutes !== undefined && (
              <Fact icon="time-outline" color={muted}>
                {t("home.aboutMinutes", { minutes: advice.minutes })}
              </Fact>
            )}
          </View>
        )}

        <View className="flex-row gap-2">
          {isWatering && (
            <Button size="lg" className="flex-1" onPress={onStart} isDisabled={busy}>
              {t("home.startWatering")}
            </Button>
          )}
          <Button size="lg" variant="secondary" onPress={onLater} isDisabled={busy}>
            {t("home.later")}
          </Button>
          <Button
            size="lg"
            variant="secondary"
            isIconOnly
            onPress={onDetails}
            accessibilityLabel={t("home.details")}
          >
            <Ionicons name="chevron-forward" size={20} color={foreground} />
          </Button>
        </View>
      </Card.Body>
    </Card>
  );
}

function Fact({
  icon,
  color,
  children,
}: {
  icon: IoniconName;
  color: string;
  children: string;
}): JSX.Element {
  return (
    <View className="min-h-12 flex-1 flex-row items-center gap-2 rounded-2xl bg-default px-4">
      <Ionicons name={icon} size={20} color={color} />
      <Typography weight="semibold">{children}</Typography>
    </View>
  );
}
