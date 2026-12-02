// Scan tab, before screen 5: pick the field and take or choose a leaf photo (FR-13).
import { Ionicons } from "@expo/vector-icons";
import * as ImagePicker from "expo-image-picker";
import { useRouter } from "expo-router";
import { Button, Card, Typography, useThemeColor, useToast } from "heroui-native";
import { type JSX, useState } from "react";
import { Pressable, ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ChoicePill } from "@/components/choice-pill";
import { ScreenHeader } from "@/components/screen-header";
import { useI18n } from "@/lib/i18n";
import { SAMPLE_FIELDS } from "@/lib/sample-data";

// A 4:3 crop at 70% quality keeps the upload small on 2G (NFR-09).
const PICKER: ImagePicker.ImagePickerOptions = {
  mediaTypes: ["images"],
  quality: 0.7,
  allowsEditing: true,
  aspect: [4, 3],
};

export default function ScanTab(): JSX.Element {
  const router = useRouter();
  const { toast } = useToast();
  const { t } = useI18n();
  const [accent, accentForeground] = useThemeColor(["accent-soft-foreground", "accent-foreground"]);
  const [fieldId, setFieldId] = useState(SAMPLE_FIELDS[0]?.field_id ?? "");

  async function pick(source: "camera" | "library"): Promise<void> {
    try {
      if (source === "camera") {
        const permission = await ImagePicker.requestCameraPermissionsAsync();
        if (!permission.granted) {
          toast.show({ variant: "warning", label: t("scan.cameraDenied") });
          return;
        }
      }
      const picked =
        source === "camera"
          ? await ImagePicker.launchCameraAsync(PICKER)
          : await ImagePicker.launchImageLibraryAsync(PICKER);
      const photo = picked.assets?.[0];
      if (picked.canceled || !photo) return;
      router.push({ pathname: "/scan/result", params: { photo: photo.uri, field: fieldId } });
    } catch {
      // No camera (simulators, some tablets).
      toast.show({ variant: "warning", label: t("scan.cameraUnavailable") });
    }
  }

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <ScreenHeader title={t("scan.title")} subtitle={t("scan.intro")} />

        <View className="gap-2">
          <Typography weight="semibold">{t("scan.whichField")}</Typography>
          <View className="flex-row flex-wrap gap-2" accessibilityRole="radiogroup">
            {SAMPLE_FIELDS.map((f) => (
              <ChoicePill
                key={f.field_id}
                label={f.name}
                selected={f.field_id === fieldId}
                onPress={() => setFieldId(f.field_id)}
              />
            ))}
          </View>
        </View>

        <Pressable
          onPress={() => void pick("camera")}
          accessibilityRole="button"
          accessibilityLabel={t("scan.takePhoto")}
          className="h-56 items-center justify-center gap-3 rounded-3xl bg-success-soft"
        >
          <View className="size-16 items-center justify-center rounded-full bg-accent">
            <Ionicons name="camera-outline" size={32} color={accentForeground} />
          </View>
          <Typography weight="semibold" className="text-accent-soft-foreground">
            {t("scan.takePhoto")}
          </Typography>
        </Pressable>

        <Button size="lg" variant="secondary" onPress={() => void pick("library")}>
          <Ionicons name="images-outline" size={20} color={accent} />
          <Button.Label>{t("scan.choosePhoto")}</Button.Label>
        </Button>

        <Card>
          <Card.Body className="gap-2">
            {(["scan.tipFill", "scan.tipShade"] as const).map((tip) => (
              <View key={tip} className="flex-row items-center gap-2">
                <Ionicons name="checkmark-circle-outline" size={20} color={accent} />
                <Typography.Paragraph className="flex-1">{t(tip)}</Typography.Paragraph>
              </View>
            ))}
          </Card.Body>
        </Card>
      </ScrollView>
    </SafeAreaView>
  );
}
