import { Card, Separator, Typography } from "heroui-native";
import { Fragment, type JSX } from "react";
import { Pressable, View } from "react-native";

import { dayTime, type MessageKey, useI18n } from "@/lib/i18n";
import type { DecisionStatus, DecisionSummary } from "@/lib/sample-data";

// Full class names (not built from strings) so Uniwind finds them when it scans the source.
const STATUS: Record<DecisionStatus, { label: MessageKey; box: string; text: string }> = {
  waiting: { label: "field.decision.waiting", box: "bg-water-soft", text: "text-water" },
  accepted: {
    label: "field.decision.accepted",
    box: "bg-success-soft",
    text: "text-success-soft-foreground",
  },
  done: { label: "field.decision.done", box: "bg-default", text: "text-default-foreground" },
  dismissed: {
    label: "field.decision.dismissed",
    box: "bg-danger-soft",
    text: "text-danger-soft-foreground",
  },
};

type Props = {
  title: string;
  decisions: DecisionSummary[];
  /** Opens a decision that is still waiting for the farmer. */
  onOpen: (decision: DecisionSummary) => void;
};

/** What the field's loop decided lately, and what became of it (FR-08, FR-10). */
export function DecisionsCard({ title, decisions, onOpen }: Props): JSX.Element {
  const i18n = useI18n();
  const { t } = i18n;

  return (
    <Card>
      <Card.Body className="gap-2">
        <Typography.Heading type="h5">{title}</Typography.Heading>
        {decisions.map((d, i) => {
          const status = STATUS[d.status];
          const detail = d.reviewed_by_agronomist
            ? t("field.reviewed")
            : t("field.confident", { percent: Math.round(d.confidence * 100) });
          const row = (
            <View className="min-h-12 flex-row items-center gap-3">
              <View className="flex-1">
                <Typography weight="semibold">{d.title}</Typography>
                <Typography.Paragraph type="body-sm" color="muted">
                  {`${dayTime(d.decided_at, i18n, { showToday: true })} · ${detail}`}
                </Typography.Paragraph>
              </View>
              <View className={`rounded-full px-3 py-1 ${status.box}`}>
                <Typography type="body-sm" weight="semibold" className={status.text}>
                  {t(status.label)}
                </Typography>
              </View>
            </View>
          );
          return (
            <Fragment key={d.decision_id}>
              {i > 0 && <Separator className="my-2" />}
              {d.status === "waiting" ? (
                <Pressable onPress={() => onOpen(d)} accessibilityRole="button">
                  {row}
                </Pressable>
              ) : (
                row
              )}
            </Fragment>
          );
        })}
      </Card.Body>
    </Card>
  );
}
