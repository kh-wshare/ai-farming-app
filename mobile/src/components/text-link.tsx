import { LinkButton } from "heroui-native";
import type { JSX } from "react";

type Props = {
  children: string;
  onPress: () => void;
  isDisabled?: boolean;
  /** `danger` for "This advice looks wrong". */
  tone?: "accent" | "danger";
};

// Full class names (not built from strings) so Uniwind finds them when it scans the source.
const LABEL = {
  accent: "font-semibold text-accent-soft-foreground no-underline",
  danger: "font-semibold text-danger-soft-foreground no-underline",
};

/** Green text action from the design ("See all", "Send a new code"), with a 44 px touch target. */
export function TextLink({ children, onPress, isDisabled, tone = "accent" }: Props): JSX.Element {
  return (
    <LinkButton className="min-h-11 justify-center" onPress={onPress} isDisabled={isDisabled}>
      <LinkButton.Label className={LABEL[tone]}>{children}</LinkButton.Label>
    </LinkButton>
  );
}
