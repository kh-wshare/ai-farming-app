// Country the pilot runs in. The design still shows a placeholder (+00); the pilot region is an
// open question (requirements §9). Change it here: the sign-in screen and phone checks follow.
export const COUNTRY = {
  name: "Cambodia",
  dialCode: "+855",
  /** National number length without the leading 0. */
  minDigits: 8,
  maxDigits: 9,
};

/** National digits typed by the farmer → E.164, or null if the length is wrong. */
export function toE164(national: string): string | null {
  const digits = national.replace(/\D/g, "").replace(/^0+/, "");
  if (digits.length < COUNTRY.minDigits || digits.length > COUNTRY.maxDigits) return null;
  return `${COUNTRY.dialCode}${digits}`;
}
