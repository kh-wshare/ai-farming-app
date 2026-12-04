// Screen 7 · Farm assistant chat: sources, voice input (design canvas; FR-14, NFR-14).
//
// Voice: the microphone button opens the keyboard, whose own dictation works in every language
// the phone supports. Speech-to-text inside the app needs a native module that Expo Go does not
// include; see the PR notes.
import { Ionicons, MaterialCommunityIcons } from "@expo/vector-icons";
import { useRouter } from "expo-router";
import { useBottomTabBarHeight } from "expo-router/tabs";
import { Button, Input, type InputRef, Typography, useThemeColor, useToast } from "heroui-native";
import { type JSX, useEffect, useRef, useState } from "react";
import {
  Keyboard,
  Platform,
  Pressable,
  ScrollView,
  type ScrollViewInstance,
  View,
} from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { ScreenHeader } from "@/components/screen-header";
import type { AnswerSource, AssistantReply } from "@/lib/api";
import { askAssistant, SUGGESTIONS, type SuggestionId } from "@/lib/assistant";
import { clockTime, useI18n } from "@/lib/i18n";
import { adviceHref } from "@/lib/routes";
import { SAMPLE_FIELDS } from "@/lib/sample-data";

type Message =
  | { id: string; role: "user"; text: string }
  | { id: string; role: "assistant"; state: "thinking" | "failed" | "demo-only" }
  | { id: string; role: "assistant"; state: "answered"; reply: AssistantReply };

let nextId = 0;
const newId = () => String((nextId += 1));

/** iOS keyboard height; Android resizes the window itself. */
function useKeyboardHeight(): number {
  const [height, setHeight] = useState(0);
  useEffect(() => {
    if (Platform.OS !== "ios") return;
    const show = Keyboard.addListener("keyboardWillShow", (e) =>
      setHeight(e.endCoordinates.height)
    );
    const hide = Keyboard.addListener("keyboardWillHide", () => setHeight(0));
    return () => {
      show.remove();
      hide.remove();
    };
  }, []);
  return height;
}

export default function AskTab(): JSX.Element {
  const { t } = useI18n();
  const { toast } = useToast();
  const [foreground, accentForeground] = useThemeColor(["foreground", "accent-foreground"]);
  const tabBarHeight = useBottomTabBarHeight();
  const keyboard = useKeyboardHeight();
  const scrollRef = useRef<ScrollViewInstance>(null);
  const inputRef = useRef<InputRef>(null);

  const [messages, setMessages] = useState<Message[]>([]);
  const [draft, setDraft] = useState("");
  const [asked, setAsked] = useState<SuggestionId[]>([]);

  const busy = messages.some((m) => m.role === "assistant" && m.state === "thinking");
  const suggestions = SUGGESTIONS.filter((s) => !asked.includes(s));
  const fieldName = SAMPLE_FIELDS[0]?.name ?? "";
  const suggestionText = (id: SuggestionId) => t(`ask.suggest.${id}`, { field: fieldName });

  async function ask(text: string, suggestion?: SuggestionId): Promise<void> {
    const question = text.trim();
    if (!question || busy) return;
    const pendingId = newId();
    setDraft("");
    if (suggestion) setAsked((a) => [...a, suggestion]);
    setMessages((m) => [
      ...m,
      { id: newId(), role: "user", text: question },
      { id: pendingId, role: "assistant", state: "thinking" },
    ]);

    let answer: Message;
    try {
      const reply = await askAssistant(question, suggestion);
      answer = reply
        ? { id: pendingId, role: "assistant", state: "answered", reply }
        : { id: pendingId, role: "assistant", state: "demo-only" };
    } catch {
      answer = { id: pendingId, role: "assistant", state: "failed" };
    }
    setMessages((m) => m.map((msg) => (msg.id === pendingId ? answer : msg)));
  }

  function voice(): void {
    inputRef.current?.focus();
    toast.show({ label: t("ask.voiceHint") });
  }

  return (
    <SafeAreaView className="bg-background" style={{ flex: 1 }} edges={["top"]}>
      <View className="px-4 pb-2 pt-2">
        <ScreenHeader
          title={t("ask.title")}
          subtitle={t("ask.subtitle")}
          leading={
            <View className="size-12 items-center justify-center rounded-2xl bg-accent">
              <MaterialCommunityIcons name="sprout-outline" size={26} color={accentForeground} />
            </View>
          }
        />
      </View>

      <ScrollView
        ref={scrollRef}
        style={{ flex: 1 }}
        contentContainerClassName="grow gap-4 px-4 py-2"
        contentContainerStyle={{ flexGrow: 1 }}
        keyboardShouldPersistTaps="handled"
        onContentSizeChange={() => scrollRef.current?.scrollToEnd({ animated: true })}
      >
        {messages.length === 0 && (
          <View className="flex-1 items-center justify-center px-6">
            <Typography.Paragraph color="muted" className="text-center">
              {t("ask.intro")}
            </Typography.Paragraph>
          </View>
        )}
        {messages.map((m) =>
          m.role === "user" ? (
            <UserBubble key={m.id} text={m.text} />
          ) : (
            <AssistantBubble key={m.id} message={m} />
          )
        )}
      </ScrollView>

      <View
        className="gap-3 px-4 pb-3 pt-2"
        style={{ paddingBottom: 12 + Math.max(0, keyboard - tabBarHeight) }}
      >
        {suggestions.length > 0 && (
          <ScrollView
            horizontal
            showsHorizontalScrollIndicator={false}
            contentContainerClassName="gap-2"
            keyboardShouldPersistTaps="handled"
          >
            {suggestions.map((s) => (
              <Pressable
                key={s}
                onPress={() => void ask(suggestionText(s), s)}
                disabled={busy}
                accessibilityRole="button"
                className="min-h-11 justify-center rounded-full border border-border bg-background px-4"
              >
                <Typography weight="medium">{suggestionText(s)}</Typography>
              </Pressable>
            ))}
          </ScrollView>
        )}

        <View className="flex-row items-center gap-2">
          <Input
            ref={inputRef}
            value={draft}
            onChangeText={setDraft}
            placeholder={t("ask.placeholder")}
            returnKeyType="send"
            onSubmitEditing={() => void ask(draft)}
            className="h-14 flex-1 rounded-full px-5"
            accessibilityLabel={t("ask.placeholder")}
          />
          <Button
            isIconOnly
            variant="secondary"
            className="size-14 rounded-full"
            onPress={voice}
            accessibilityLabel={t("ask.voice")}
          >
            <Ionicons name="mic-outline" size={24} color={foreground} />
          </Button>
          <Button
            isIconOnly
            className="size-14 rounded-full"
            onPress={() => void ask(draft)}
            isDisabled={busy || draft.trim() === ""}
            accessibilityLabel={t("ask.send")}
          >
            <Ionicons name="paper-plane-outline" size={22} color={accentForeground} />
          </Button>
        </View>
      </View>
    </SafeAreaView>
  );
}

function UserBubble({ text }: { text: string }): JSX.Element {
  return (
    <View className="max-w-[85%] self-end rounded-3xl rounded-br-md bg-accent px-5 py-3">
      <Typography className="text-accent-foreground">{text}</Typography>
    </View>
  );
}

function AssistantBubble({
  message,
}: {
  message: Exclude<Message, { role: "user" }>;
}): JSX.Element {
  const { t } = useI18n();

  if (message.state !== "answered") {
    const text = {
      thinking: t("ask.thinking"),
      failed: t("ask.failed"),
      "demo-only": t("ask.demoOnly"),
    }[message.state];
    return (
      <View className="max-w-[90%] self-start rounded-3xl rounded-bl-md bg-surface px-5 py-4">
        <Typography.Paragraph color="muted" accessibilityLiveRegion="polite">
          {text}
        </Typography.Paragraph>
      </View>
    );
  }

  const { reply } = message;
  return (
    <View className="max-w-[90%] gap-3 self-start rounded-3xl rounded-bl-md bg-surface px-5 py-4">
      <Typography.Paragraph>{reply.text}</Typography.Paragraph>
      {reply.sources.length > 0 && (
        <View className="flex-row flex-wrap gap-2">
          {reply.sources.map((source) => (
            <SourceChip key={`${source.kind}-${source.at}`} source={source} />
          ))}
        </View>
      )}
      {reply.advice_only && (
        <Typography.Paragraph type="body-sm" color="muted">
          {t("ask.adviceOnly")}
        </Typography.Paragraph>
      )}
    </View>
  );
}

/** Where the answer came from; advice opens its detail. */
function SourceChip({ source }: { source: AnswerSource }): JSX.Element {
  const router = useRouter();
  const { t, locale } = useI18n();
  const time = clockTime(source.at, locale);

  if (source.kind === "advice") {
    return (
      <Pressable
        onPress={() => router.push(adviceHref(source))}
        accessibilityRole="link"
        className="min-h-11 justify-center rounded-full bg-success-soft px-3"
      >
        <Typography type="body-sm" weight="semibold" className="text-success-soft-foreground">
          {t("ask.advice", { time })}
        </Typography>
      </Pressable>
    );
  }
  return (
    <View className="min-h-9 justify-center rounded-full bg-default px-3">
      <Typography type="body-sm" weight="medium">
        {source.kind === "sensor"
          ? t("ask.sensor", { name: source.name, time })
          : t("ask.forecast", { time })}
      </Typography>
    </View>
  );
}
