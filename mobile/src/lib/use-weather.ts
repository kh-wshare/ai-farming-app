import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";

import { api, DEMO_AUTH } from "./api";
import { SAMPLE_WEATHER, type Weather } from "./sample-data";

/**
 * The weather at a field (`GET /v1/fields/{id}/weather`), fetched again when the screen comes
 * back into focus. Null while it loads, when there is no forecast yet, or when the server can't
 * be reached: an old reading would show the wrong hour, so nothing is saved for offline use.
 * Demo sign-in has no server, so it shows the sample weather.
 */
export function useWeather(fieldId: string | undefined): Weather | null {
  const [found, setFound] = useState<{ id: string; weather: Weather | null }>();

  useFocusEffect(
    useCallback(() => {
      if (!fieldId || DEMO_AUTH) return;
      let current = true;
      api
        .fieldWeather(fieldId)
        .then((weather) => {
          if (current) setFound({ id: fieldId, weather });
        })
        .catch(() => {
          if (current) setFound({ id: fieldId, weather: null });
        });
      return () => {
        current = false;
      };
    }, [fieldId])
  );

  if (DEMO_AUTH) return SAMPLE_WEATHER;
  return found && found.id === fieldId ? found.weather : null;
}
