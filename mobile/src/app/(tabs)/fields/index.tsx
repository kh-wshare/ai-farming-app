// Fields tab: every field with its soil moisture. The list is sample data until farm-api serves
// GET /v1/farms/{farm_id}/fields.
import { useRouter } from "expo-router";
import { Typography } from "heroui-native";
import type { JSX } from "react";
import { ScrollView } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { FieldsCard } from "@/components/home/fields-card";
import { useI18n } from "@/lib/i18n";
import { fieldHref } from "@/lib/routes";
import { SAMPLE_FIELDS } from "@/lib/sample-data";

export default function FieldsTab(): JSX.Element {
  const router = useRouter();
  const { t } = useI18n();

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <Typography.Heading type="h2">{t("home.yourFields")}</Typography.Heading>
        <FieldsCard fields={SAMPLE_FIELDS} onOpen={(id) => router.push(fieldHref(id))} />
      </ScrollView>
    </SafeAreaView>
  );
}
