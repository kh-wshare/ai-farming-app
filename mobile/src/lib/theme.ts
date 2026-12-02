import { useThemeColor } from "heroui-native";
import { useCSSVariable } from "uniwind";

/** The app's water colour (`--water` in global.css), for icons that take a colour prop. */
export function useWaterColor(): string {
  const water = useCSSVariable("--water");
  const accent = useThemeColor("accent");
  return typeof water === "string" && water !== "" ? water : accent;
}
