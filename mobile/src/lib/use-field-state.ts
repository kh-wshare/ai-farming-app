import { useCallback, useEffect, useState } from "react";

import { api, type FieldState } from "./api";
import { useAuth } from "./auth";
import { offline } from "./offline";

export type FieldStateView = {
  /** Null while it loads, or when the server can't be reached and nothing was saved. */
  state: FieldState | null;
  /** When `state` was saved, if it is this phone's copy rather than live (FR-17). */
  savedAt: string | null;
};

const EMPTY: FieldStateView = { state: null, savedAt: null };

/**
 * A field's state from farm-api (`GET /v1/fields/{id}/state`). Each answer is saved on the phone,
 * so when the server can't be reached the screen shows the last one with its time. Screens fall
 * back to sample data when there is neither.
 */
export function useFieldState(
  fieldId: string | undefined
): FieldStateView & { reload: () => void } {
  const { session } = useAuth();
  const farmerId = session?.user.user_id;
  const [view, setView] = useState<FieldStateView>(EMPTY);
  const [version, setVersion] = useState(0);
  const reload = useCallback(() => setVersion((v) => v + 1), []);

  useEffect(() => {
    if (!fieldId) return;
    let current = true;
    const show = (next: FieldStateView) => {
      if (current) setView(next);
    };
    api
      .fieldState(fieldId)
      .then((state) => {
        show({ state, savedAt: null });
        if (farmerId) void offline.saveField(farmerId, state);
      })
      .catch(async () => {
        const saved = farmerId ? await offline.savedField(farmerId, fieldId) : null;
        show(saved ? { state: saved.state, savedAt: saved.saved_at } : EMPTY);
      });
    return () => {
      current = false;
    };
  }, [fieldId, farmerId, version]);

  return { ...(view.state?.field_id === fieldId ? view : EMPTY), reload };
}
