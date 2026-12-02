import { Card, Typography } from "heroui-native";
import type { JSX } from "react";

type Props = {
  label: string;
  value: string;
  caption: string;
  /** Colour class for the value, e.g. red when the field is dry. */
  valueClassName?: string;
};

/** One of the four numbers at the top of a field: label, big value, caption. */
export function StatTile({ label, value, caption, valueClassName }: Props): JSX.Element {
  return (
    <Card className="flex-1">
      <Card.Body className="gap-0.5">
        <Typography.Paragraph type="body-sm" color="muted">
          {label}
        </Typography.Paragraph>
        <Typography type="h3" className={valueClassName}>
          {value}
        </Typography>
        <Typography.Paragraph type="body-sm" color="muted">
          {caption}
        </Typography.Paragraph>
      </Card.Body>
    </Card>
  );
}
