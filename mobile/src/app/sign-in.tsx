// Screen 1 · Sign in: phone number + SMS code, language picker (FR-01, design canvas).
import { Ionicons, MaterialCommunityIcons } from "@expo/vector-icons";
import Constants from "expo-constants";
import {
  Button,
  Card,
  Input,
  InputOTP,
  REGEXP_ONLY_DIGITS,
  Spinner,
  Typography,
  useThemeColor,
} from "heroui-native";
import { type JSX, useEffect, useState } from "react";
import { ScrollView, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { LanguageSelect } from "@/components/language-select";
import { TextLink } from "@/components/text-link";
import { ApiError, DEMO_AUTH, DEMO_CODE } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { COUNTRY, toE164 } from "@/lib/region";

const CODE_LENGTH = 6;
const APP_NAME = Constants.expoConfig?.name ?? "AI Farming";

function errorKey(err: unknown): MessageKey {
  if (err instanceof ApiError)
    return err.code === "invalid_code" ? "signIn.codeWrong" : "error.generic";
  // fetch rejects with a TypeError when there is no connection.
  return err instanceof TypeError ? "error.network" : "error.generic";
}

function formatCountdown(secs: number): string {
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

export default function SignInScreen(): JSX.Element {
  const { t } = useI18n();
  const { requestCode, verifyCode, expired } = useAuth();
  const [national, setNational] = useState("");
  const [phone, setPhone] = useState<string | null>(null); // E.164, set once a code was sent
  const [code, setCode] = useState("");
  const [resendIn, setResendIn] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);

  useEffect(() => {
    if (resendIn <= 0) return;
    const timer = setTimeout(() => setResendIn((s) => s - 1), 1000);
    return () => clearTimeout(timer);
  }, [resendIn]);

  async function sendCode(): Promise<void> {
    const e164 = toE164(national);
    if (!e164) {
      setError("signIn.phoneInvalid");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const { resend_after_secs } = await requestCode(e164);
      setPhone(e164);
      setCode("");
      setResendIn(resend_after_secs);
    } catch (err) {
      setError(errorKey(err));
    } finally {
      setBusy(false);
    }
  }

  async function submitCode(value = code): Promise<void> {
    if (!phone || value.length !== CODE_LENGTH || busy) return;
    setBusy(true);
    setError(null);
    try {
      await verifyCode(phone, value);
      // The root layout switches to the tabs once the session is set.
    } catch (err) {
      setError(errorKey(err));
      setBusy(false);
    }
  }

  function changeNumber(): void {
    setPhone(null);
    setCode("");
    setError(null);
  }

  const codeSent = phone !== null;

  return (
    <SafeAreaView className="flex-1 bg-background">
      <ScrollView
        contentContainerClassName="px-5 pb-6 pt-2"
        contentContainerStyle={{ flexGrow: 1 }}
        keyboardShouldPersistTaps="handled"
        // Keeps the focused field above the keyboard on iOS; Android resizes the window itself.
        automaticallyAdjustKeyboardInsets
      >
        <View className="items-end">
          <LanguageSelect />
        </View>

        <View className="mt-10 items-center gap-3">
          <Logo />
          <Typography.Heading type="h2" align="center">
            {APP_NAME}
          </Typography.Heading>
          <Typography.Paragraph color="muted" align="center" className="max-w-80">
            {t("signIn.tagline")}
          </Typography.Paragraph>
        </View>

        {expired && (
          <Typography.Paragraph
            align="center"
            className="mt-6 text-warning-soft-foreground"
            accessibilityLiveRegion="polite"
          >
            {t("signIn.expired")}
          </Typography.Paragraph>
        )}

        <Card className="mt-8">
          <Card.Body className="gap-5">
            <View className="gap-2">
              <Typography weight="semibold" nativeID="phone-label">
                {t("signIn.phone")}
              </Typography>
              <View className="flex-row gap-2">
                <View className="min-h-12 justify-center rounded-2xl bg-default px-4">
                  <Typography weight="medium">{COUNTRY.dialCode}</Typography>
                </View>
                <Input
                  className="flex-1"
                  value={national}
                  onChangeText={(v) => {
                    setNational(v.replace(/[^\d\s]/g, ""));
                    if (error === "signIn.phoneInvalid") setError(null);
                  }}
                  placeholder={t("signIn.phonePlaceholder")}
                  keyboardType="phone-pad"
                  textContentType="telephoneNumber"
                  autoComplete="tel"
                  accessibilityLabelledBy="phone-label"
                  isDisabled={codeSent}
                  isInvalid={error === "signIn.phoneInvalid"}
                  returnKeyType="send"
                  onSubmitEditing={() => void sendCode()}
                />
              </View>
            </View>

            {codeSent && (
              <View className="gap-2">
                <View className="flex-row items-center justify-between">
                  <Typography weight="semibold">{t("signIn.code")}</Typography>
                  {resendIn > 0 ? (
                    <Typography.Paragraph type="body-sm" color="muted">
                      {t("signIn.resendIn", { time: formatCountdown(resendIn) })}
                    </Typography.Paragraph>
                  ) : (
                    <TextLink onPress={() => void sendCode()} isDisabled={busy}>
                      {t("signIn.resend")}
                    </TextLink>
                  )}
                </View>
                <View className="flex-row flex-wrap items-center gap-x-2">
                  <Typography.Paragraph type="body-sm" color="muted">
                    {t("signIn.codeSentTo", { phone: `${COUNTRY.dialCode} ${national.trim()}` })}
                  </Typography.Paragraph>
                  <TextLink onPress={changeNumber}>{t("signIn.changeNumber")}</TextLink>
                </View>
                <InputOTP
                  value={code}
                  onChange={(v) => {
                    setCode(v);
                    if (error === "signIn.codeWrong") setError(null);
                  }}
                  onComplete={(v) => void submitCode(v)}
                  maxLength={CODE_LENGTH}
                  pattern={REGEXP_ONLY_DIGITS}
                  inputMode="numeric"
                  // iOS and Android offer the code from the SMS above the keyboard.
                  textInputProps={{
                    textContentType: "oneTimeCode",
                    autoComplete: "sms-otp",
                    autoFocus: true,
                  }}
                  isInvalid={error === "signIn.codeWrong"}
                  isDisabled={busy}
                >
                  <InputOTP.Group className="w-full gap-2">
                    {Array.from({ length: CODE_LENGTH }, (_, i) => (
                      <InputOTP.Slot
                        key={i}
                        index={i}
                        className="h-14 w-auto shrink grow basis-0"
                      />
                    ))}
                  </InputOTP.Group>
                </InputOTP>
                {DEMO_AUTH && (
                  <Typography.Paragraph type="body-xs" color="muted">
                    {t("signIn.demo", { code: DEMO_CODE })}
                  </Typography.Paragraph>
                )}
              </View>
            )}

            {error && (
              <Typography.Paragraph
                type="body-sm"
                className="text-danger"
                accessibilityLiveRegion="polite"
              >
                {t(error)}
              </Typography.Paragraph>
            )}

            <Button
              size="lg"
              isDisabled={busy || (codeSent && code.length !== CODE_LENGTH)}
              onPress={() => void (codeSent ? submitCode() : sendCode())}
            >
              {busy ? <Spinner color="white" /> : null}
              <Button.Label>{codeSent ? t("signIn.continue") : t("signIn.sendCode")}</Button.Label>
            </Button>
          </Card.Body>
        </Card>

        <View className="mt-auto gap-4 pt-10">
          <PrivacyNote text={t("signIn.privacy")} />
          <Typography.Paragraph type="body-sm" color="muted" align="center">
            {t("signIn.smsOnly")}
          </Typography.Paragraph>
        </View>
      </ScrollView>
    </SafeAreaView>
  );
}

function Logo(): JSX.Element {
  const onAccent = useThemeColor("accent-foreground");
  return (
    <View
      className="size-20 items-center justify-center rounded-3xl bg-accent"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
    >
      <MaterialCommunityIcons name="sprout-outline" size={40} color={onAccent} />
    </View>
  );
}

function PrivacyNote({ text }: { text: string }): JSX.Element {
  const color = useThemeColor("success-soft-foreground");
  return (
    <View className="flex-row items-start gap-3 rounded-2xl bg-success-soft p-4">
      <Ionicons name="shield-checkmark-outline" size={22} color={color} />
      <Typography.Paragraph type="body-sm" className="flex-1 text-success-soft-foreground">
        {text}
      </Typography.Paragraph>
    </View>
  );
}
