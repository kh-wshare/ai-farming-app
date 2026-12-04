import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";

import { adviceTitle, toDecisionSummary } from "./advice";
import { api, DEMO_AUTH } from "./api";
import { useI18n } from "./i18n";
import type { DecisionSummary } from "./sample-data";

/**
 * A field's decisions from this month and the last (`GET /v1/fields/{id}/decisions`), fetched
 * again when the screen comes back into focus. Null while it loads, under demo sign-in, or when
 * the server can't be reached; the screen then shows the sample decisions, if any.
 */
export function useFieldDecisions(fieldId: string | undefined): DecisionSummary[] | null {
  const { t, locale } = useI18n();
  const [found, setFound] = useState<{ id: string; list: DecisionSummary[] | null }>();

  useFocusEffect(
    useCallback(() => {
      if (!fieldId || DEMO_AUTH) return;
      let current = true;
      api
        .fieldDecisions(fieldId)
        .then(({ items }) => {
          const list = items.map((d) => {
            const title = adviceTitle(
              {
                action: d.action === "other" ? undefined : d.action,
                litres: d.litres ?? undefined,
                title: d.reason,
              },
              (n) => n.toLocaleString(locale)
            );
            return toDecisionSummary(
              d,
              typeof title === "string" ? title : t(title.key, title.params)
            );
          });
          if (current) setFound({ id: fieldId, list });
        })
        .catch(() => {
          if (current) setFound({ id: fieldId, list: null });
        });
      return () => {
        current = false;
      };
    }, [fieldId, t, locale])
  );

  return found && found.id === fieldId ? found.list : null;
}
