// Add a field (FR-02): name, crop, planting date and the boundary, walked with the phone's GPS.
// The farmer stands at each corner and taps "Add corner"; the app shows the area as it grows.
// farm-api checks the outline again and works out the area itself. A farmer with more than one
// farm picks which it is on; one with none gets a farm made for them.
import * as Location from "expo-location";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, Card, Input, Spinner, Typography } from "heroui-native";
import { type JSX, useEffect, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ChoicePill } from "@/components/choice-pill";
import { ScreenHeader } from "@/components/screen-header";
import { ApiError, api, type Farm, isNetworkError, newIdempotencyKey } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { addCorner, plantingDate, type Point, ringAreaHa, toFieldSummary } from "@/lib/field-setup";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { offline } from "@/lib/offline";
import { fieldHref } from "@/lib/routes";

const CROPS = ["rice", "chili", "maize", "cassava", "vegetables"] as const;
type Crop = (typeof CROPS)[number];

const CROP_LABEL: Record<Crop, MessageKey> = {
  rice: "crop.rice",
  chili: "crop.chili",
  maize: "crop.maize",
  cassava: "crop.cassava",
  vegetables: "crop.vegetables",
};

/** Above this, a GPS fix is too rough for a field corner. */
const ROUGH_FIX_M = 15;
const MAX_CORNERS = 500;

export default function NewFieldScreen(): JSX.Element {
  const router = useRouter();
  const params = useLocalSearchParams<{ farmId?: string }>();
  const { t, locale } = useI18n();
  const { session } = useAuth();
  const [farms, setFarms] = useState<Farm[] | null>(null);
  const [farmId, setFarmId] = useState<string | null>(params.farmId ?? null);
  const [name, setName] = useState("");
  const [crop, setCrop] = useState<Crop>("rice");
  const [planted, setPlanted] = useState("");
  const [corners, setCorners] = useState<Point[]>([]);
  const [accuracy, setAccuracy] = useState<number | null>(null);
  const [locating, setLocating] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  // One key per form, so saving again after a lost answer gives the same field, not a second one.
  const [idempotencyKey] = useState(newIdempotencyKey);

  useEffect(() => {
    let current = true;
    api
      .farms()
      .then(({ items }) => {
        if (!current) return;
        setFarms(items);
        setFarmId((id) => (items.some((f) => f.farm_id === id) ? id : (items[0]?.farm_id ?? null)));
      })
      // Offline: saving will say so. Online again, saving reads the farms itself.
      .catch(() => undefined);
    return () => {
      current = false;
    };
  }, []);

  const area = ringAreaHa(corners);
  const dateOk = planted.trim() === "" || plantingDate(planted) !== null;
  const ready = name.trim() !== "" && corners.length >= 3 && dateOk;

  async function addHere(): Promise<void> {
    setError(null);
    setLocating(true);
    try {
      const { granted } = await Location.requestForegroundPermissionsAsync();
      if (!granted) {
        setError("setup.locationDenied");
        return;
      }
      const fix = await Location.getCurrentPositionAsync({
        accuracy: Location.Accuracy.Highest,
      });
      setAccuracy(fix.coords.accuracy);
      const next = addCorner(corners, [fix.coords.longitude, fix.coords.latitude]);
      if (next === corners) setError("setup.cornerTooClose");
      else setCorners(next.slice(0, MAX_CORNERS));
    } catch {
      setError("setup.locationFailed");
    } finally {
      setLocating(false);
    }
  }

  async function save(): Promise<void> {
    if (!ready) return;
    setError(null);
    setSaving(true);
    try {
      const known = farms ?? (await api.farms()).items;
      const farm =
        known.find((f) => f.farm_id === farmId) ??
        known[0] ??
        (await api.createFarm(t("setup.defaultFarmName"), `${idempotencyKey}-farm`));
      const field = await api.createField(
        farm.farm_id,
        {
          name: name.trim(),
          crop,
          ...(planted.trim() ? { planting_date: planted.trim() } : {}),
          boundary: corners,
        },
        idempotencyKey
      );
      if (session) await offline.rememberField(session.user.user_id, toFieldSummary(field));
      router.replace(fieldHref(field.field_id));
    } catch (e) {
      setError(
        isNetworkError(e)
          ? "setup.offline"
          : e instanceof ApiError && e.code === "invalid_field"
            ? "setup.boundaryRejected"
            : "setup.saveFailed"
      );
    } finally {
      setSaving(false);
    }
  }

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView
        contentContainerClassName="gap-4 px-4 pb-8 pt-2"
        keyboardShouldPersistTaps="handled"
      >
        <ScreenHeader title={t("setup.newField")} onBack={() => router.back()} />

        <Card>
          <Card.Body className="gap-4">
            <View className="gap-2">
              <Typography weight="semibold" nativeID="field-name">
                {t("setup.name")}
              </Typography>
              <Input
                value={name}
                onChangeText={setName}
                placeholder={t("setup.namePlaceholder")}
                accessibilityLabelledBy="field-name"
                maxLength={80}
              />
            </View>

            {farms && farms.length > 1 && (
              <View className="gap-2">
                <Typography weight="semibold">{t("setup.farm")}</Typography>
                <View className="flex-row flex-wrap gap-2">
                  {farms.map((f) => (
                    <ChoicePill
                      key={f.farm_id}
                      label={f.name}
                      selected={farmId === f.farm_id}
                      onPress={() => setFarmId(f.farm_id)}
                    />
                  ))}
                </View>
              </View>
            )}

            <View className="gap-2">
              <Typography weight="semibold">{t("setup.crop")}</Typography>
              <View className="flex-row flex-wrap gap-2">
                {CROPS.map((c) => (
                  <ChoicePill
                    key={c}
                    label={t(CROP_LABEL[c])}
                    selected={crop === c}
                    onPress={() => setCrop(c)}
                  />
                ))}
              </View>
            </View>

            <View className="gap-2">
              <Typography weight="semibold" nativeID="planted">
                {t("setup.planted")}
              </Typography>
              <Input
                value={planted}
                onChangeText={setPlanted}
                placeholder="2026-11-20"
                keyboardType="numbers-and-punctuation"
                accessibilityLabelledBy="planted"
                isInvalid={!dateOk}
                maxLength={10}
              />
              <Typography.Paragraph type="body-sm" color={dateOk ? "muted" : undefined}>
                {dateOk ? t("setup.plantedHint") : t("setup.plantedInvalid")}
              </Typography.Paragraph>
            </View>
          </Card.Body>
        </Card>

        <Card>
          <Card.Body className="gap-3">
            <Typography.Heading type="h5">{t("setup.boundary")}</Typography.Heading>
            <Typography.Paragraph color="muted">{t("setup.walkHint")}</Typography.Paragraph>
            <View className="flex-row items-end justify-between">
              <View>
                <Typography.Paragraph type="body-sm" color="muted">
                  {t("setup.corners", { count: corners.length })}
                </Typography.Paragraph>
                <Typography type="h4" accessibilityLiveRegion="polite">
                  {corners.length >= 3
                    ? `${area.toLocaleString(locale, { maximumFractionDigits: 2 })} ha`
                    : "—"}
                </Typography>
              </View>
              {accuracy !== null && (
                <Typography.Paragraph
                  type="body-sm"
                  color={accuracy > ROUGH_FIX_M ? undefined : "muted"}
                  className={accuracy > ROUGH_FIX_M ? "text-warning-soft-foreground" : undefined}
                >
                  {t(accuracy > ROUGH_FIX_M ? "setup.gpsRough" : "setup.gps", {
                    metres: Math.round(accuracy),
                  })}
                </Typography.Paragraph>
              )}
            </View>
            <Button variant="secondary" isDisabled={locating} onPress={() => void addHere()}>
              {locating ? <Spinner /> : null}
              <Button.Label>{t("setup.addCorner")}</Button.Label>
            </Button>
            {corners.length > 0 && (
              <Button
                variant="ghost"
                size="sm"
                onPress={() => {
                  setCorners(corners.slice(0, -1));
                  setError(null);
                }}
              >
                <Button.Label>{t("setup.undoCorner")}</Button.Label>
              </Button>
            )}
          </Card.Body>
        </Card>

        {error && (
          <Typography.Paragraph className="text-danger" accessibilityLiveRegion="polite">
            {t(error)}
          </Typography.Paragraph>
        )}

        <Button size="lg" isDisabled={!ready || saving} onPress={() => void save()}>
          {saving ? <Spinner color="white" /> : null}
          <Button.Label>{t("setup.saveField")}</Button.Label>
        </Button>
        {corners.length < 3 && (
          <Typography.Paragraph type="body-sm" color="muted" align="center">
            {t("setup.needCorners")}
          </Typography.Paragraph>
        )}
      </ScrollView>
    </SafeAreaView>
  );
}
