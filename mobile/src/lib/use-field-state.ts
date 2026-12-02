import { useEffect, useState } from "react";

import { api, type FieldState } from "./api";

/**
 * A field's live state from farm-api (`GET /v1/fields/{id}/state`), or null while it loads or
 * when the server can't be reached; screens then fall back to the sample data.
 */
export function useFieldState(fieldId: string | undefined): FieldState | null {
  const [state, setState] = useState<FieldState | null>(null);

  useEffect(() => {
    if (!fieldId) return;
    let current = true;
    api
      .fieldState(fieldId)
      .then((s) => {
        if (current) setState(s);
      })
      .catch(() => undefined);
    return () => {
      current = false;
    };
  }, [fieldId]);

  return state?.field_id === fieldId ? state : null;
}
