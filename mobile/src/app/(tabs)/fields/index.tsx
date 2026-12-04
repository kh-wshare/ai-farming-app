// Fields tab: every field with its soil moisture, and the way to add one (FR-02). A farmer with
// more than one farm can show one farm at a time; the choice is remembered on the phone.
import { useRouter } from "expo-router";
import { Button, Spinner, Typography } from "heroui-native";
import type { JSX } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ChoicePill } from "@/components/choice-pill";
import { FieldsCard } from "@/components/home/fields-card";
import { OfflineBanner } from "@/components/offline-banner";
import { useI18n } from "@/lib/i18n";
import { fieldHref, newFieldHref } from "@/lib/routes";
import { useFields, useSelectedFarm } from "@/lib/use-fields";

export default function FieldsTab(): JSX.Element {
  const router = useRouter();
  const { t } = useI18n();
  const { fields, farms, savedAt, failed } = useFields();
  const [farmId, selectFarm] = useSelectedFarm(farms);
  const shown = farmId === null ? fields : (fields?.filter((f) => f.farm_id === farmId) ?? null);

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <View className="flex-row items-center justify-between gap-3">
          <Typography.Heading type="h2">{t("home.yourFields")}</Typography.Heading>
          <Button size="sm" onPress={() => router.push(newFieldHref(farmId))}>
            <Button.Label>{t("setup.addField")}</Button.Label>
          </Button>
        </View>
        {savedAt && <OfflineBanner savedAt={savedAt} />}
        {farms.length > 1 && (
          <ScrollView
            horizontal
            showsHorizontalScrollIndicator={false}
            contentContainerClassName="gap-2"
            accessibilityRole="radiogroup"
            accessibilityLabel={t("setup.farm")}
          >
            <ChoicePill
              label={t("setup.allFarms")}
              selected={farmId === null}
              onPress={() => selectFarm(null)}
            />
            {farms.map((f) => (
              <ChoicePill
                key={f.farm_id}
                label={f.name}
                selected={farmId === f.farm_id}
                onPress={() => selectFarm(f.farm_id)}
              />
            ))}
          </ScrollView>
        )}
        {shown === null ? (
          <Spinner />
        ) : failed ? (
          <Typography.Paragraph color="muted">{t("setup.listFailed")}</Typography.Paragraph>
        ) : (
          <FieldsCard fields={shown} onOpen={(id) => router.push(fieldHref(id))} />
        )}
      </ScrollView>
    </SafeAreaView>
  );
}
