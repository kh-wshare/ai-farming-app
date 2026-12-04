// Fields tab: every field with its soil moisture, and the way to add one (FR-02).
import { useRouter } from "expo-router";
import { Button, Spinner, Typography } from "heroui-native";
import type { JSX } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { FieldsCard } from "@/components/home/fields-card";
import { OfflineBanner } from "@/components/offline-banner";
import { useI18n } from "@/lib/i18n";
import { fieldHref, NEW_FIELD_HREF } from "@/lib/routes";
import { useFields } from "@/lib/use-fields";

export default function FieldsTab(): JSX.Element {
  const router = useRouter();
  const { t } = useI18n();
  const { fields, savedAt, failed } = useFields();

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <View className="flex-row items-center justify-between gap-3">
          <Typography.Heading type="h2">{t("home.yourFields")}</Typography.Heading>
          <Button size="sm" onPress={() => router.push(NEW_FIELD_HREF)}>
            <Button.Label>{t("setup.addField")}</Button.Label>
          </Button>
        </View>
        {savedAt && <OfflineBanner savedAt={savedAt} />}
        {fields === null ? (
          <Spinner />
        ) : failed ? (
          <Typography.Paragraph color="muted">{t("setup.listFailed")}</Typography.Paragraph>
        ) : (
          <FieldsCard fields={fields} onOpen={(id) => router.push(fieldHref(id))} />
        )}
      </ScrollView>
    </SafeAreaView>
  );
}
