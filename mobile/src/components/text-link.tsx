import { LinkButton } from "heroui-native";
import type { JSX } from "react";

type Props = {
  children: string;
  onPress: () => void;
  isDisabled?: boolean;
};

/** Green text action from the design ("See all", "Send a new code"), with a 44 px touch target. */
export function TextLink({ children, onPress, isDisabled }: Props): JSX.Element {
  return (
    <LinkButton className="min-h-11 justify-center" onPress={onPress} isDisabled={isDisabled}>
      <LinkButton.Label className="font-semibold text-accent-soft-foreground no-underline">
        {children}
      </LinkButton.Label>
    </LinkButton>
  );
}
