// Pair a sensor or valve with a field (FR-03): scan the QR code on the device, or type its id,
// confirm what kind of device it is, and pair. farm-api answers with the device's key once; the
// installer enters it in the device, which then sends readings to its own topic.
import { CameraView, useCameraPermissions } from "expo-camera";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, Card, Input, Spinner, Typography } from "heroui-native";
import { type JSX, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ChoicePill } from "@/components/choice-pill";
import { KIND_LABEL } from "@/components/field/devices-card";
import { ScreenHeader } from "@/components/screen-header";
import { ApiError, api, isNetworkError, type Paired } from "@/lib/api";
import { type DeviceKind, parseDeviceQr } from "@/lib/field-setup";
import { type MessageKey, useI18n } from "@/lib/i18n";

const KINDS: readonly DeviceKind[] = ["soil", "valve", "weather"];

type Scanned = { device_id: string; kind: DeviceKind | null };

export default function PairScreen(): JSX.Element {
  const { fieldId } = useLocalSearchParams<{ fieldId: string }>();
  const router = useRouter();
  const { t } = useI18n();
  const [permission, requestPermission] = useCameraPermissions();
  const [scanned, setScanned] = useState<Scanned | null>(null);
  const [kind, setKind] = useState<DeviceKind | null>(null);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  const [paired, setPaired] = useState<Paired | null>(null);

  function found(text: string): boolean {
    const device = parseDeviceQr(text);
    if (!device) {
      setError("pair.notADevice");
      return false;
    }
    setError(null);
    setScanned(device);
    setKind(device.kind);
    return true;
  }

  async function pair(): Promise<void> {
    if (!scanned || !kind || !fieldId) return;
    setBusy(true);
    setError(null);
    try {
      setPaired(await api.pairDevice(fieldId, scanned.device_id, kind));
    } catch (e) {
      setError(
        isNetworkError(e)
          ? "setup.offline"
          : e instanceof ApiError && e.code === "device_taken"
            ? "pair.taken"
            : "pair.failed"
      );
    } finally {
      setBusy(false);
    }
  }

  const header = <ScreenHeader title={t("pair.title")} onBack={() => router.back()} />;

  if (paired) {
    return (
      <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
        <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
          {header}
          <Card>
            <Card.Body className="gap-3">
              <Typography.Heading type="h5">
                {t("pair.done", { kind: t(KIND_LABEL[paired.kind]) })}
              </Typography.Heading>
              <Typography.Paragraph>{t("pair.keyIntro")}</Typography.Paragraph>
              <View className="rounded-2xl bg-default p-4">
                <Typography selectable weight="semibold" className="font-mono">
                  {paired.device_key}
                </Typography>
              </View>
              <Typography.Paragraph type="body-sm" className="text-warning-soft-foreground">
                {t("pair.keyOnce")}
              </Typography.Paragraph>
              <Typography.Paragraph type="body-sm" color="muted" selectable>
                {t("pair.topic", { topic: paired.reading_topic })}
              </Typography.Paragraph>
            </Card.Body>
          </Card>
          <Button size="lg" onPress={() => router.back()}>
            <Button.Label>{t("pair.finish")}</Button.Label>
          </Button>
        </ScrollView>
      </SafeAreaView>
    );
  }

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView
        contentContainerClassName="gap-4 px-4 pb-8 pt-2"
        keyboardShouldPersistTaps="handled"
      >
        {header}

        {scanned ? (
          <Card>
            <Card.Body className="gap-3">
              <Typography.Paragraph color="muted">{t("pair.device")}</Typography.Paragraph>
              <Typography weight="semibold" selectable className="font-mono">
                {scanned.device_id}
              </Typography>
              <Typography weight="semibold">{t("pair.whatKind")}</Typography>
              <View className="flex-row flex-wrap gap-2">
                {KINDS.map((k) => (
                  <ChoicePill
                    key={k}
                    label={t(KIND_LABEL[k])}
                    selected={kind === k}
                    onPress={() => setKind(k)}
                  />
                ))}
              </View>
              <Button size="lg" isDisabled={!kind || busy} onPress={() => void pair()}>
                {busy ? <Spinner color="white" /> : null}
                <Button.Label>{t("pair.pair")}</Button.Label>
              </Button>
              <Button
                variant="ghost"
                onPress={() => {
                  setScanned(null);
                  setError(null);
                }}
              >
                <Button.Label>{t("pair.scanAnother")}</Button.Label>
              </Button>
            </Card.Body>
          </Card>
        ) : (
          <>
            <Typography.Paragraph color="muted">{t("pair.intro")}</Typography.Paragraph>
            {permission?.granted ? (
              <View className="aspect-square overflow-hidden rounded-3xl">
                <CameraView
                  style={{ flex: 1 }}
                  facing="back"
                  barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
                  onBarcodeScanned={({ data }) => {
                    found(data);
                  }}
                />
              </View>
            ) : (
              <Card>
                <Card.Body className="gap-3">
                  <Typography.Paragraph>
                    {t(permission?.canAskAgain === false ? "pair.cameraDenied" : "pair.cameraAsk")}
                  </Typography.Paragraph>
                  {permission?.canAskAgain !== false && (
                    <Button onPress={() => void requestPermission()}>
                      <Button.Label>{t("pair.allowCamera")}</Button.Label>
                    </Button>
                  )}
                </Card.Body>
              </Card>
            )}

            <Card>
              <Card.Body className="gap-2">
                <Typography weight="semibold" nativeID="device-id">
                  {t("pair.typeId")}
                </Typography>
                <Input
                  value={typed}
                  onChangeText={setTyped}
                  placeholder="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
                  autoCapitalize="none"
                  autoCorrect={false}
                  accessibilityLabelledBy="device-id"
                  returnKeyType="next"
                  onSubmitEditing={() => found(typed)}
                />
                <Button
                  variant="secondary"
                  isDisabled={typed.trim() === ""}
                  onPress={() => found(typed)}
                >
                  <Button.Label>{t("pair.continue")}</Button.Label>
                </Button>
              </Card.Body>
            </Card>
          </>
        )}

        {error && (
          <Typography.Paragraph className="text-danger" accessibilityLiveRegion="polite">
            {t(error)}
          </Typography.Paragraph>
        )}
      </ScrollView>
    </SafeAreaView>
  );
}
