import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";

import { KIND_LABEL } from "@/components/field/devices-card";

import { api, DEMO_AUTH } from "./api";
import { toDevice } from "./field-setup";
import { useI18n } from "./i18n";
import type { Device } from "./sample-data";

/**
 * A field's paired devices (`GET /v1/fields/{id}/devices`), fetched again when the screen comes
 * back into focus, so a device paired a moment ago shows up. `sample` stands in under demo
 * sign-in or when the server can't be reached. Null while it loads.
 */
export function useDevices(fieldId: string | undefined, sample: Device[] | null): Device[] | null {
  const { t } = useI18n();
  const [devices, setDevices] = useState<{ id: string; list: Device[] }>();

  useFocusEffect(
    useCallback(() => {
      if (!fieldId) return;
      if (DEMO_AUTH && sample) {
        setDevices({ id: fieldId, list: sample });
        return;
      }
      let current = true;
      api
        .devices(fieldId)
        .then(({ items }) => {
          const list = items.map((d) =>
            toDevice(d, `${t(KIND_LABEL[d.kind])} ${d.device_id.slice(0, 4).toUpperCase()}`)
          );
          if (current) setDevices({ id: fieldId, list });
        })
        .catch(() => {
          if (current) setDevices({ id: fieldId, list: sample ?? [] });
        });
      return () => {
        current = false;
      };
    }, [fieldId, sample, t])
  );

  return devices && devices.id === fieldId ? devices.list : null;
}
