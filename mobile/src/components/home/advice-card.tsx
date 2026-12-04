import { Ionicons } from "@expo/vector-icons";
import { Button, Card, Typography, useThemeColor } from "heroui-native";
import type { JSX } from "react";
import { View } from "react-native";

import { IconTile, type IoniconName } from "@/components/icon-tile";
import { adviceLook, adviceTitle, asksToWater, timeuuidTime } from "@/lib/advice";
import type { FeedItem } from "@/lib/api";
import { timeAgo, useI18n } from "@/lib/i18n";
import { useWaterColor } from "@/lib/theme";

type Props = {
  advice: FeedItem;
  busy: boolean;
  onStart: () => void;
  onLater: () => void;
  onDetails: () => void;
};

/**
 * Today's advice: what to do, why, how much, and the answers a farmer can give. The action has its
 * own icon and colour, so it can be told apart without reading (NFR-14).
 */
export function AdviceCard({ advice, busy, onStart, onLater, onDetails }: Props): JSX.Element {
  const { t, locale } = useI18n();
  const water = useWaterColor();
  const foreground = useThemeColor("foreground");
  const muted = useThemeColor("muted");
  const look = adviceLook(advice);
  const title = adviceTitle(advice, (n) => n.toLocaleString(locale));
  const isWatering = asksToWater(advice);
  const at = timeuuidTime(advice.created_at) ?? advice.created_at;

  return (
    <Card>
      <Card.Body className="gap-4">
        <View className="flex-row items-center gap-3">
          <View accessible accessibilityLabel={t(look.label)}>
            <IconTile icon={look.icon as IoniconName} tone={look.tone} size="lg" />
          </View>
          <View className="flex-1 gap-0.5">
            <Typography.Heading type="h4">
              {typeof title === "string" ? title : t(title.key, title.params)}
            </Typography.Heading>
            <Typography.Paragraph type="body-sm" color="muted">
              {t("home.confidentAgo", {
                percent: Math.round(advice.confidence * 100),
                ago: timeAgo(at, t),
              })}
            </Typography.Paragraph>
          </View>
        </View>

        <Typography.Paragraph color="muted">{advice.reason}</Typography.Paragraph>

        {(advice.litres !== undefined || advice.minutes !== undefined) && (
          <View className="flex-row gap-2">
            {advice.litres !== undefined && advice.action !== "wait" && (
              <Fact icon="water-outline" color={water}>
                {`${Math.round(advice.litres).toLocaleString(locale)} L`}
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
