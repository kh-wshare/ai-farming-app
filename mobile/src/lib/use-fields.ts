import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useState } from "react";

import { api, DEMO_AUTH, type Farm } from "./api";
import { useAuth } from "./auth";
import { toFieldSummary } from "./field-setup";
import { offline } from "./offline";
import { type FieldSummary, SAMPLE_FIELDS, sampleField } from "./sample-data";

export type FieldsView = {
  /** Null while the first load runs. */
  fields: FieldSummary[] | null;
  /** The farmer's farms; empty under demo sign-in. */
  farms: Farm[];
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
  const [view, setView] = useState<FieldsView>({
    fields: null,
    farms: [],
    savedAt: null,
    failed: false,
  });

  useFocusEffect(
    useCallback(() => {
      if (DEMO_AUTH) {
        setView({ fields: SAMPLE_FIELDS, farms: [], savedAt: null, failed: false });
        return;
      }
      if (!farmerId) return;
      let current = true;
      void (async () => {
        try {
          const { items: farms } = await api.farms();
          const lists = await Promise.all(farms.map((f) => api.fields(f.farm_id)));
          const fields = lists.flatMap((l) => l.items.map(toFieldSummary));
          if (current) setView({ fields, farms, savedAt: null, failed: false });
          await offline.saveFieldList(farmerId, fields, farms);
        } catch {
          const saved = await offline.savedFieldList(farmerId);
          if (!current) return;
          setView(
            saved
              ? {
                  fields: saved.fields,
                  farms: saved.farms ?? [],
                  savedAt: saved.saved_at,
                  failed: false,
                }
              : { fields: [], farms: [], savedAt: null, failed: true }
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

/**
 * The farm picked on the Fields tab, remembered on the phone; null for all farms. A saved farm
 * that is no longer in `farms` counts as all farms.
 */
export function useSelectedFarm(farms: Farm[]): [string | null, (farmId: string | null) => void] {
  const { session } = useAuth();
  const farmerId = session?.user.user_id;
  const [picked, setPicked] = useState<string | null>(null);

  useEffect(() => {
    if (!farmerId) return;
    let current = true;
    void offline.selectedFarm(farmerId).then((id) => {
      if (current) setPicked(id);
    });
    return () => {
      current = false;
    };
  }, [farmerId]);

  const select = useCallback(
    (farmId: string | null) => {
      setPicked(farmId);
      if (farmerId) void offline.selectFarm(farmerId, farmId);
    },
    [farmerId]
  );

  return [farms.some((f) => f.farm_id === picked) ? picked : null, select];
}
