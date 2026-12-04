import { Card, Separator, Typography } from "heroui-native";
import { Fragment, type JSX } from "react";
import { Pressable, View } from "react-native";

import { ProgressBar } from "@/components/progress-bar";
import { useI18n } from "@/lib/i18n";
import { type FieldSummary, type MoistureTone, moistureTone } from "@/lib/sample-data";

// Full class names (not built from strings) so Uniwind finds them when it scans the source.
export const MOISTURE_TEXT: Record<MoistureTone, string> = {
  danger: "text-danger-soft-foreground",
  warning: "text-warning-soft-foreground",
  success: "text-success-soft-foreground",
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
        {fields.length === 0 && (
          <Typography.Paragraph color="muted">{t("setup.noFields")}</Typography.Paragraph>
        )}
        {fields.map((field, i) => {
          const pct =
            field.soil_moisture_pct === null
              ? null
              : Math.max(0, Math.min(100, field.soil_moisture_pct));
          const tone =
            pct === null
              ? null
              : moistureTone({ soil_moisture_pct: pct, target_min_pct: field.target_min_pct });
          return (
            <Fragment key={field.field_id}>
              {i > 0 && <Separator className="my-4" />}
              <Pressable
                onPress={() => onOpen(field.field_id)}
                accessibilityRole="button"
                accessibilityLabel={`${field.name}, ${
                  pct === null ? t("home.noReading") : t("home.moisture", { percent: pct })
                }`}
                className="gap-2"
              >
                <View className="flex-row items-center justify-between gap-3">
                  <Typography type="h6" className="flex-1" truncate>
                    {field.name}
                  </Typography>
                  {pct === null || tone === null ? (
                    <Typography.Paragraph type="body-sm" color="muted">
                      {t("home.noReading")}
                    </Typography.Paragraph>
                  ) : (
                    <Typography weight="semibold" className={MOISTURE_TEXT[tone]}>
                      {`${pct}%`}
                    </Typography>
                  )}
                </View>
                {pct !== null && tone !== null && <ProgressBar value={pct} tone={tone} />}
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
