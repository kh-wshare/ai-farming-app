import { Stack } from "expo-router";
import type { JSX } from "react";

// A result always has the camera screen behind it, so "Scan again" and Back return there.
export const unstable_settings = { initialRouteName: "index" };

export default function ScanLayout(): JSX.Element {
  return <Stack screenOptions={{ headerShown: false }} />;
}
