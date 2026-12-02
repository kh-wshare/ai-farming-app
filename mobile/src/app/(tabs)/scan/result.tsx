// Screen 5 · Pest scan result: top 3 causes, outbreak warning, send to agronomist (design
// canvas; FR-13). Every result is the sample until the photo routes exist (lib/scan.ts).
import { Ionicons } from "@expo/vector-icons";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, Card, Skeleton, Typography, useThemeColor, useToast } from "heroui-native";
import { type JSX, useEffect, useState } from "react";
import { Image, ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ProgressBar } from "@/components/progress-bar";
import { ScreenHeader } from "@/components/screen-header";
import { timeAgo, useI18n } from "@/lib/i18n";
import { sampleField } from "@/lib/sample-data";
import { analyseLeaf, type Scan } from "@/lib/scan";

export default function ScanResultScreen(): JSX.Element {
  const { photo = "", field: fieldId = "" } = useLocalSearchParams<{
    photo?: string;
    field?: string;
  }>();
  const router = useRouter();
  const { toast } = useToast();
  const { t } = useI18n();
  const [scannedAt] = useState(() => new Date().toISOString());
  const [scan, setScan] = useState<Scan | null>(null);
  const field = sampleField(fieldId);

  useEffect(() => {
    let current = true;
    void analyseLeaf(fieldId, photo).then((next) => {
      if (current) setScan(next);
    });
    return () => {
      current = false;
    };
  }, [fieldId, photo]);

  function sendToAgronomist(): void {
    // TODO(FR-15): there is no route to share a scan with the farm's agronomist yet.
    toast.show({ label: t("home.sampleTitle"), description: t("scan.sampleNote") });
  }

  const subtitle = [field?.name, timeAgo(scannedAt, t)].filter(Boolean).join(" · ");

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <ScreenHeader title={t("scan.title")} subtitle={subtitle} onBack={() => router.back()} />

        <LeafPhoto uri={photo} />

        {scan === null ? (
          <Card>
            <Card.Body className="gap-3">
              <Typography.Paragraph color="muted">{t("scan.analysing")}</Typography.Paragraph>
              <Skeleton className="h-8 w-1/2 rounded-md" />
              <Skeleton className="h-4 w-full rounded-full" />
              <Skeleton className="h-4 w-full rounded-full" />
              <Skeleton className="h-4 w-full rounded-full" />
            </Card.Body>
          </Card>
        ) : (
          <ScanFindings scan={scan} crop={field?.crop ?? ""} />
        )}

        <View className="flex-row gap-2">
          <Button size="lg" variant="secondary" onPress={() => router.back()}>
            {t("scan.again")}
          </Button>
          <Button
            size="lg"
            className="flex-1"
            onPress={sendToAgronomist}
            isDisabled={scan === null}
          >
            {t("scan.send")}
          </Button>
        </View>
      </ScrollView>
    </SafeAreaView>
  );
}

function LeafPhoto({ uri }: { uri: string }): JSX.Element {
  const { t } = useI18n();
  const color = useThemeColor("success-soft-foreground");

  if (uri) {
    return (
      <Image
        source={{ uri }}
        className="h-56 w-full rounded-3xl"
        resizeMode="cover"
        accessibilityLabel={t("scan.photo")}
      />
    );
  }
  return (
    <View className="h-56 items-center justify-center gap-2 rounded-3xl bg-success-soft">
      <Ionicons name="camera-outline" size={40} color={color} />
      <Typography.Paragraph className="text-success-soft-foreground">
        {t("scan.photo")}
      </Typography.Paragraph>
    </View>
  );
}

function ScanFindings({ scan, crop }: { scan: Scan; crop: string }): JSX.Element {
  const { t } = useI18n();
  const warning = useThemeColor("warning-soft-foreground");
  const { causes, outbreak, steps } = scan.result;
  const top = causes[0];

  return (
    <>
      {scan.isSample && (
        <Typography.Paragraph type="body-sm" color="muted">
          {t("scan.sampleNote")}
        </Typography.Paragraph>
      )}

      {top && (
        <Card>
          <Card.Body className="gap-4">
            <View>
              <Typography type="body-sm" weight="semibold" color="muted" className="uppercase">
                {t("scan.mostLikely")}
              </Typography>
              <Typography.Heading type="h3">{top.name}</Typography.Heading>
            </View>
            {causes.map((cause, i) => (
              <View key={cause.name} className="gap-2">
                <View className="flex-row justify-between gap-3">
                  <Typography
                    weight={i === 0 ? "semibold" : "normal"}
                    color={i === 0 ? undefined : "muted"}
                  >
                    {cause.name}
                  </Typography>
                  <Typography
                    weight={i === 0 ? "semibold" : "normal"}
                    color={i === 0 ? undefined : "muted"}
                  >
                    {`${cause.pct}%`}
                  </Typography>
                </View>
                <ProgressBar
                  value={cause.pct}
                  tone={i === 0 ? "warning" : "muted"}
                  label={cause.name}
                />
              </View>
            ))}
          </Card.Body>
        </Card>
      )}

      {outbreak && (
        <View className="flex-row gap-3 rounded-2xl bg-warning-soft p-4" accessibilityRole="alert">
          <Ionicons name="warning-outline" size={24} color={warning} />
          <Typography.Paragraph className="flex-1 text-warning-soft-foreground">
            <Typography weight="bold" className="text-warning-soft-foreground">
              {t("scan.outbreakLead", { count: outbreak.farms })}
            </Typography>
            {t("scan.outbreakRest", {
              pest: outbreak.pest,
              crop: crop.toLocaleLowerCase(),
            })}
          </Typography.Paragraph>
        </View>
      )}

      <Card>
        <Card.Body className="gap-2">
          <Typography.Heading type="h5">{t("scan.whatToDo")}</Typography.Heading>
          {steps.map((step, i) => (
            <View key={step} className="flex-row gap-2">
              <Typography.Paragraph className="w-5 text-right">{`${i + 1}.`}</Typography.Paragraph>
              <Typography.Paragraph className="flex-1">{step}</Typography.Paragraph>
            </View>
          ))}
        </Card.Body>
      </Card>
    </>
  );
}
