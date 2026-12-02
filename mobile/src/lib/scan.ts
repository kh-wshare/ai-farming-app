// Leaf scan (FR-13).
//
// TODO(FR-13): upload with POST /v1/fields/{field_id}/photos (202 + job id), then wait for the
// push or poll GET /v1/jobs/{id}. Neither route exists yet, so every scan returns the sample.
import { SAMPLE_SCAN, type ScanResult } from "./sample-data";

export type Scan = { result: ScanResult; isSample: boolean };

export async function analyseLeaf(_fieldId: string, _photoUri: string): Promise<Scan> {
  await new Promise((resolve) => setTimeout(resolve, 1200));
  return { result: SAMPLE_SCAN, isSample: true };
}
