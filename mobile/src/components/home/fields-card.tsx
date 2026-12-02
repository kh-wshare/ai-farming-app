import { Card, Separator, Typography } from "heroui-native";
import { Fragment, type JSX } from "react";
import { Pressable, View } from "react-native";

import { useI18n } from "@/lib/i18n";
import { type FieldSummary, type MoistureTone, moistureTone } from "@/lib/sample-data";

// Full class names (not built from strings) so Uniwind finds them when it scans the source.
const TONE: Record<MoistureTone, { text: string; bar: string }> = {
  danger: { text: "text-danger-soft-foreground", bar: "bg-danger" },
  warning: { text: "text-warning-soft-foreground", bar: "bg-warning" },
  success: { text: "text-success-soft-foreground", bar: "bg-success" },
};

type Props = {
  fields: FieldSummary[];
  onOpen: (fieldId: string) => void;
};

/** Every field with its soil moisture: the number, a bar coloured by status, and crop details. */
export function FieldsCard({ fields, onOpen }: Props): JSX.Element {
  const { t, locale } = useI18n();

  return (
    <Card>
      <Card.Body>
        {fields.map((field, i) => {
          const tone = TONE[moistureTone(field)];
          const pct = Math.max(0, Math.min(100, field.soil_moisture_pct));
          return (
            <Fragment key={field.field_id}>
              {i > 0 && <Separator className="my-4" />}
              <Pressable
                onPress={() => onOpen(field.field_id)}
                accessibilityRole="button"
                accessibilityLabel={`${field.name}, ${t("home.moisture", { percent: pct })}`}
                className="gap-2"
              >
                <View className="flex-row items-center justify-between gap-3">
                  <Typography type="h6" className="flex-1" truncate>
                    {field.name}
                  </Typography>
                  <Typography weight="semibold" className={tone.text}>
                    {`${pct}%`}
                  </Typography>
                </View>
                <View className="h-2 overflow-hidden rounded-full bg-default">
                  <View
                    className={`h-full rounded-full ${tone.bar}`}
                    style={{ width: `${pct}%` }}
                  />
                </View>
                <Typography.Paragraph type="body-sm" color="muted">
                  {`${field.crop} · ${field.stage} · ${field.area_ha.toLocaleString(locale)} ha`}
                </Typography.Paragraph>
              </Pressable>
            </Fragment>
          );
        })}
      </Card.Body>
    </Card>
  );
}
