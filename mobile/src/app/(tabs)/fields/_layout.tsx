import { Stack } from "expo-router";
import type { JSX } from "react";

// Opening a field from Home lands on its detail with the field list behind it, so Back works.
export const unstable_settings = { initialRouteName: "index" };

export default function FieldsLayout(): JSX.Element {
  return <Stack screenOptions={{ headerShown: false }} />;
}
