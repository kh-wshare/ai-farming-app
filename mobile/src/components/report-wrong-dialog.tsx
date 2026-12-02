import { Button, Dialog, TextArea } from "heroui-native";
import { type JSX, useState } from "react";
import { View } from "react-native";

import { useI18n } from "@/lib/i18n";

type Props = {
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
  busy: boolean;
  /** Called with the farmer's note, which may be empty. */
  onSend: (note: string) => void;
};

/** "This advice looks wrong": an optional note, sent with the reject answer (FR-10, FR-15). */
export function ReportWrongDialog({ isOpen, onOpenChange, busy, onSend }: Props): JSX.Element {
  const { t } = useI18n();
  const [note, setNote] = useState("");

  return (
    <Dialog isOpen={isOpen} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay />
        <Dialog.Content className="gap-4">
          <View className="gap-1">
            <Dialog.Title>{t("advice.wrongTitle")}</Dialog.Title>
            <Dialog.Description>{t("advice.wrongBody")}</Dialog.Description>
          </View>
          <TextArea
            value={note}
            onChangeText={setNote}
            placeholder={t("advice.wrongPlaceholder")}
            maxLength={500}
          />
          <View className="flex-row justify-end gap-2">
            <Button variant="secondary" onPress={() => onOpenChange(false)} isDisabled={busy}>
              {t("common.cancel")}
            </Button>
            <Button variant="danger" onPress={() => onSend(note.trim())} isDisabled={busy}>
              {t("advice.wrongSend")}
            </Button>
          </View>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog>
  );
}
