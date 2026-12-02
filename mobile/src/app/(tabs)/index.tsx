import { Button, Card, Chip, Typography } from "heroui-native";
import { type JSX, useEffect, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { api, DEMO_FARMER_ID, type FeedItem } from "@/lib/api";

// Shown until the API answers, and when it can't be reached (offline mode, FR-17).
const SAMPLE_ADVICE: FeedItem = {
  created_at: "",
  field_id: "33333333-3333-3333-3333-333333333301",
  decision_id: "",
  title: "Water North paddy now",
  reason: "Soil moisture is 18%, below the 25% target. No rain is forecast for 3 days.",
  confidence: 0.92,
  status: "new",
};

const FIELDS = [
  { name: "North paddy", detail: "Rice · Tillering · 2.1 ha", moisture: 18, tone: "danger" as const },
  { name: "River plot", detail: "Rice · Heading · 1.4 ha", moisture: 34, tone: "success" as const },
  { name: "Vegetable garden", detail: "Chili · Flowering · 0.3 ha", moisture: 24, tone: "warning" as const },
];

export default function HomeTab(): JSX.Element {
  const [advice, setAdvice] = useState<FeedItem>(SAMPLE_ADVICE);
  const [offline, setOffline] = useState(false);

  useEffect(() => {
    api
      .feed(DEMO_FARMER_ID, 1)
      .then(({ items }) => {
        if (items[0]) setAdvice(items[0]);
        setOffline(false);
      })
      .catch(() => setOffline(true));
  }, []);

  return (
    <SafeAreaView className="flex-1 bg-background" edges={["top"]}>
      <ScrollView contentContainerClassName="gap-4 px-4 pb-8 pt-2">
        <View>
          <Typography.Paragraph type="body-sm" color="muted">
            Today
          </Typography.Paragraph>
          <Typography.Heading type="h2">Good morning</Typography.Heading>
        </View>

        {offline && (
          <Chip color="default" variant="soft">
            Offline · showing saved data
          </Chip>
        )}

        <Card>
          <Card.Header className="flex-row items-center justify-between">
            <Chip color="accent" variant="soft" size="sm">
              Irrigation
            </Chip>
            <Typography.Paragraph type="body-xs" color="muted">
              {Math.round(advice.confidence * 100)}% confident
            </Typography.Paragraph>
          </Card.Header>
          <Card.Body className="gap-1">
            <Card.Title>{advice.title}</Card.Title>
            <Card.Description>{advice.reason}</Card.Description>
          </Card.Body>
          <Card.Footer className="flex-row gap-2">
            <Button className="flex-1">Start watering</Button>
            <Button variant="secondary">Later</Button>
          </Card.Footer>
        </Card>

        <Typography.Heading type="h5">Your fields</Typography.Heading>
        <Card>
          <Card.Body className="gap-4">
            {FIELDS.map((f) => (
              <View key={f.name} className="flex-row items-center justify-between gap-3">
                <View className="flex-1">
                  <Typography weight="semibold">{f.name}</Typography>
                  <Typography.Paragraph type="body-xs" color="muted">
                    {f.detail}
                  </Typography.Paragraph>
                </View>
                <Chip color={f.tone} variant="soft" size="sm">
                  {`${f.moisture}%`}
                </Chip>
              </View>
            ))}
          </Card.Body>
        </Card>
      </ScrollView>
    </SafeAreaView>
  );
}
