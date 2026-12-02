import type { JSX } from "react";

import { ComingSoon } from "@/components/coming-soon";

export default function AlertsTab(): JSX.Element {
  return <ComingSoon title="Alerts" body="Alerts feed with offline state, pending sync and severe weather warnings (design screen 6, FR-12, FR-17)." />;
}
