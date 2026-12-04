import { Button, Card, Input, Spinner, Typography, useToast } from "heroui-native";
import { type JSX, useState } from "react";
import { View } from "react-native";

import { api, isNetworkError } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";

type Props = { fieldId: string; onSaved: () => void };

/**
 * Soil moisture measured by hand (a meter, or the farmer's own reading), for a field without a
 * sensor. farm-api stores it as a reading and the engine looks at the field again at once.
 */
export function ManualReadingCard({ fieldId, onSaved }: Props): JSX.Element {
  const { t } = useI18n();
  const { toast } = useToast();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);

  const value = Number(text.replace(",", "."));
  const valid = text.trim() !== "" && Number.isFinite(value) && value >= 0 && value <= 100;

  async function save(): Promise<void> {
    if (!valid) return;
    setBusy(true);
    setError(null);
    try {
      await api.addReading(fieldId, value);
      setText("");
      toast.show({ label: t("reading.saved") });
      onSaved();
    } catch (e) {
      setError(isNetworkError(e) ? "setup.offline" : "reading.failed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <Card.Body className="gap-3">
        <Typography.Heading type="h5" nativeID="manual-reading">
          {t("reading.title")}
        </Typography.Heading>
        <Typography.Paragraph color="muted">{t("reading.hint")}</Typography.Paragraph>
        <View className="flex-row items-center gap-2">
          <Input
            className="flex-1"
            value={text}
            onChangeText={(v) => {
              setText(v.replace(/[^\d.,]/g, ""));
              setError(null);
            }}
            placeholder="25"
            keyboardType="decimal-pad"
            accessibilityLabelledBy="manual-reading"
            isInvalid={text.trim() !== "" && !valid}
            maxLength={5}
            returnKeyType="done"
            onSubmitEditing={() => void save()}
          />
          <Typography weight="semibold">%</Typography>
          <Button isDisabled={!valid || busy} onPress={() => void save()}>
            {busy ? <Spinner color="white" /> : null}
            <Button.Label>{t("reading.save")}</Button.Label>
          </Button>
        </View>
        {error && (
          <Typography.Paragraph type="body-sm" className="text-danger">
            {t(error)}
          </Typography.Paragraph>
        )}
      </Card.Body>
    </Card>
  );
}
