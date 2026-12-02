import { useToast } from "heroui-native";
import { useState } from "react";

import type { FeedbackAction, FeedItem } from "./api";
import { useFeed } from "./feed";
import { type MessageKey, useI18n } from "./i18n";

const DONE: Record<FeedbackAction, MessageKey> = {
  accept: "home.startedTitle",
  snooze: "home.snoozedTitle",
  reject: "advice.wrongSent",
};

/** Answers advice (FR-10) and tells the farmer what happened: sent, saved for later, or failed. */
export function useAnswer(): {
  busy: boolean;
  /** True when the answer was sent or queued. */
  send: (item: FeedItem, action: FeedbackAction, note?: string) => Promise<boolean>;
} {
  const { answer } = useFeed();
  const { toast } = useToast();
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);

  async function send(item: FeedItem, action: FeedbackAction, note?: string): Promise<boolean> {
    setBusy(true);
    try {
      const result = await answer(item, action, note);
      if (result === "sample") {
        toast.show({ label: t("home.sampleTitle"), description: t("home.sampleBody") });
        return false;
      }
      if (result === "queued") {
        toast.show({ label: t("home.queuedTitle"), description: t("home.queuedBody") });
      } else {
        toast.show({ variant: "success", label: t(DONE[action]) });
      }
      return true;
    } catch {
      toast.show({ variant: "danger", label: t("home.sendFailed") });
      return false;
    } finally {
      setBusy(false);
    }
  }

  return { busy, send };
}
