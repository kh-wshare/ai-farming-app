import { Ionicons } from "@expo/vector-icons";
import { Select, Typography, useThemeColor } from "heroui-native";
import type { JSX } from "react";

import { type LanguageCode, LANGUAGES, useI18n } from "@/lib/i18n";

/** "Language: English ⌄" pill from the sign-in design. Changes the whole app at once. */
export function LanguageSelect(): JSX.Element {
  const { language, setLanguage, t } = useI18n();
  const foreground = useThemeColor("foreground");
  const current = LANGUAGES.find((l) => l.code === language) ?? LANGUAGES[0];

  return (
    <Select
      value={{ value: current.code, label: current.name }}
      onValueChange={(option) => {
        if (option && !Array.isArray(option)) setLanguage(option.value as LanguageCode);
      }}
    >
      <Select.Trigger
        className="min-h-11 flex-row items-center gap-2 rounded-full bg-surface px-4"
        accessibilityLabel={`${t("lang.label")}: ${current.name}`}
      >
        <Ionicons name="globe-outline" size={20} color={foreground} />
        <Typography weight="medium">{t("lang.label")}</Typography>
        <Select.Value className="font-semibold" placeholder={current.name} />
        <Select.TriggerIndicator />
      </Select.Trigger>
      <Select.Portal>
        <Select.Overlay />
        <Select.Content presentation="popover" width="trigger" align="end">
          {LANGUAGES.map((l) => (
            <Select.Item key={l.code} value={l.code} label={l.name} />
          ))}
        </Select.Content>
      </Select.Portal>
    </Select>
  );
}
