import { Typography, useThemeColor } from "heroui-native";
import { type JSX, useState } from "react";
import { View } from "react-native";
import Svg, { Circle, Line, Polyline } from "react-native-svg";

import { useI18n } from "@/lib/i18n";

type Props = {
  /** Hourly soil moisture (percent), oldest first, ending now. */
  points: number[];
  /** Bottom of the target band, drawn as a dashed line. */
  target: number;
};

const HEIGHT = 112;
const TOP = 28; // room for the target label above the dashed line
const PAD = 6; // keeps the end dot inside the box

/** Soil moisture over the last 24 hours against the target, from the advice design. */
export function MoistureChart({ points, target }: Props): JSX.Element {
  const { t } = useI18n();
  const [width, setWidth] = useState(0);
  const [danger, success] = useThemeColor(["danger", "success"]);

  const first = points[0] ?? 0;
  const last = points[points.length - 1] ?? 0;
  const color = last < target ? danger : success;
  const lo = Math.min(...points, target) - 1;
  const hi = Math.max(...points, target) + 1;
  const x = (i: number) => PAD + (i / Math.max(1, points.length - 1)) * (width - 2 * PAD);
  const y = (v: number) => TOP + (1 - (v - lo) / (hi - lo)) * (HEIGHT - TOP - PAD);
  const targetY = y(target);

  return (
    <View
      accessible
      accessibilityRole="image"
      accessibilityLabel={t("advice.chartLabel", {
        from: Math.round(first),
        to: Math.round(last),
        target,
      })}
    >
      <View style={{ height: HEIGHT }} onLayout={(e) => setWidth(e.nativeEvent.layout.width)}>
        {width > 0 && (
          <Svg width={width} height={HEIGHT}>
            <Line
              x1={0}
              x2={width}
              y1={targetY}
              y2={targetY}
              stroke={success}
              strokeWidth={2}
              strokeDasharray="6 6"
            />
            <Polyline
              points={points.map((v, i) => `${x(i)},${y(v)}`).join(" ")}
              fill="none"
              stroke={color}
              strokeWidth={3}
              strokeLinejoin="round"
              strokeLinecap="round"
            />
            <Circle cx={x(points.length - 1)} cy={y(last)} r={5} fill={color} />
          </Svg>
        )}
        <Typography
          type="body-sm"
          className="absolute right-0 text-success-soft-foreground"
          style={{ top: Math.max(0, targetY - 24) }}
        >
          {t("advice.chartTarget", { percent: target })}
        </Typography>
      </View>
      <View className="mt-2 flex-row justify-between">
        <Typography.Paragraph type="body-sm" color="muted">
          {t("advice.chartStart")}
        </Typography.Paragraph>
        <Typography.Paragraph type="body-sm" color="muted">
          {t("advice.chartNow", { percent: Math.round(last) })}
        </Typography.Paragraph>
      </View>
    </View>
  );
}
