import { Card, Typography } from "heroui-native";
import type { JSX } from "react";
import { SafeAreaView } from "react-native-safe-area-context";

/** Placeholder for tabs whose screens are designed but not built yet. */
export function ComingSoon({ title, body }: { title: string; body: string }): JSX.Element {
  return (
    <SafeAreaView className="flex-1 bg-background px-4 pt-2" edges={["top"]}>
      <Typography.Heading type="h2">{title}</Typography.Heading>
      <Card className="mt-4">
        <Card.Body className="gap-1">
          <Card.Title>Designed, not built yet</Card.Title>
          <Card.Description>{body}</Card.Description>
        </Card.Body>
      </Card>
    </SafeAreaView>
  );
}
