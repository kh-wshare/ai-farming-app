import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";

import { type Alert, api, DEMO_AUTH } from "./api";

export type AlertsView = {
  /** The last week's notifications, newest first; empty while loading or offline. */
  alerts: Alert[];
  refresh: () => Promise<void>;
};

/**
 * The notifications sent to the signed-in farmer (`GET /v1/alerts`), fetched again when the
 * screen comes back into focus. Demo sign-in has no server, so it has none.
 */
export function useAlerts(): AlertsView {
  const [alerts, setAlerts] = useState<Alert[]>([]);

  const load = useCallback(async (isCurrent: () => boolean = () => true) => {
    if (DEMO_AUTH) return;
    try {
      const { items } = await api.alerts();
      if (isCurrent()) setAlerts(items);
    } catch {
      // Offline or the server is down: keep what is shown. Severe alerts also go by SMS.
    }
  }, []);

  useFocusEffect(
    useCallback(() => {
      let current = true;
      void load(() => current);
      return () => {
        current = false;
      };
    }, [load])
  );

  return { alerts, refresh: () => load() };
}
