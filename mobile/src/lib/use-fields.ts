import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useState } from "react";

import { api, DEMO_AUTH } from "./api";
import { useAuth } from "./auth";
import { toFieldSummary } from "./field-setup";
import { offline } from "./offline";
import { type FieldSummary, SAMPLE_FIELDS, sampleField } from "./sample-data";

export type FieldsView = {
  /** Null while the first load runs. */
  fields: FieldSummary[] | null;
  /** When `fields` was saved, if it is this phone's copy rather than live (FR-17). */
  savedAt: string | null;
  /** The server couldn't be reached and nothing was saved. */
  failed: boolean;
};

/**
 * Every field on the farmer's farms (`GET /v1/farms`, then each farm's fields), fetched again
 * whenever the screen comes into focus, so a field added a moment ago shows up. The list is saved
 * on the phone for offline use. Demo sign-in has no server, so it shows the sample fields.
 */
export function useFields(): FieldsView {
  const { session } = useAuth();
  const farmerId = session?.user.user_id;
  const [view, setView] = useState<FieldsView>({ fields: null, savedAt: null, failed: false });

  useFocusEffect(
    useCallback(() => {
      if (DEMO_AUTH) {
        setView({ fields: SAMPLE_FIELDS, savedAt: null, failed: false });
        return;
      }
      if (!farmerId) return;
      let current = true;
      void (async () => {
        try {
          const { items: farms } = await api.farms();
          const lists = await Promise.all(farms.map((f) => api.fields(f.farm_id)));
          const fields = lists.flatMap((l) => l.items.map(toFieldSummary));
          if (current) setView({ fields, savedAt: null, failed: false });
          await offline.saveFieldList(farmerId, fields);
        } catch {
          const saved = await offline.savedFieldList(farmerId);
          if (!current) return;
          setView(
            saved
              ? { fields: saved.fields, savedAt: saved.saved_at, failed: false }
              : { fields: [], savedAt: null, failed: true }
          );
        }
      })();
      return () => {
        current = false;
      };
    }, [farmerId])
  );

  return view;
}

/**
 * One field's name, crop and area for its screen: from the saved field list, else the sample
 * data. Undefined while it is read, null when the field isn't known on this phone.
 */
export function useFieldSummary(fieldId: string | undefined): FieldSummary | null | undefined {
  const { session } = useAuth();
  const farmerId = session?.user.user_id;
  const [found, setFound] = useState<{ id: string; field: FieldSummary | null }>();

  useEffect(() => {
    if (!fieldId) return;
    let current = true;
    void (async () => {
      const saved = farmerId && !DEMO_AUTH ? await offline.savedFieldList(farmerId) : null;
      const field =
        saved?.fields.find((f) => f.field_id === fieldId) ?? sampleField(fieldId) ?? null;
      if (current) setFound({ id: fieldId, field });
    })();
    return () => {
      current = false;
    };
  }, [fieldId, farmerId]);

  return found && found.id === fieldId ? found.field : undefined;
}
