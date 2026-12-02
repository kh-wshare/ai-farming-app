// App text in every supported language (NFR-14: local languages).
//
// English is the source: add a key there first, and TypeScript then requires it in every other
// language. Placeholders look like {name}. Text that comes from the server (field names, advice
// titles) is translated by the server, not here.
//
// Which languages ship at launch is an open question (requirements §9). The Khmer strings are a
// first draft and must be checked by a native speaker before the pilot.
import {
  createContext,
  type JSX,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";

import { storage } from "./storage";

const en = {
  "lang.label": "Language",

  "signIn.tagline": "Timely advice for every field, from your own farm data.",
  "signIn.phone": "Phone number",
  "signIn.phonePlaceholder": "Phone number",
  "signIn.phoneInvalid": "Enter your phone number, without the country code.",
  "signIn.code": "Code from SMS",
  "signIn.codeSentTo": "We sent a 6-digit code to {phone}.",
  "signIn.codeWrong": "That code is not right. Check the SMS and try again.",
  "signIn.resendIn": "Resend in {time}",
  "signIn.resend": "Send a new code",
  "signIn.changeNumber": "Change number",
  "signIn.sendCode": "Send code",
  "signIn.continue": "Continue",
  "signIn.privacy": "Your farm data belongs to you. You can export or delete it at any time.",
  "signIn.smsOnly": "No smartphone? Advice can also come by SMS.",
  "signIn.demo": "Demo mode: no SMS is sent. Use code {code}.",

  "error.network": "Can't reach the server. Check your connection and try again.",
  "error.generic": "Something went wrong. Please try again.",

  "home.morning": "Good morning",
  "home.afternoon": "Good afternoon",
  "home.evening": "Good evening",
  "home.alerts": "Alerts",
  "home.account": "Account",
  "home.attention": "Needs your attention",
  "home.newCount": "{count} new",
  "home.allDone": "Nothing needs you right now. We'll let you know when something does.",
  "home.confidentAgo": "{percent}% confident · {ago}",
  "home.aboutMinutes": "About {minutes} min",
  "home.startWatering": "Start watering",
  "home.later": "Later",
  "home.details": "See why",
  "home.yourFields": "Your fields",
  "home.seeAll": "See all",
  "home.moisture": "Soil moisture {percent}%",
  "home.offlineTitle": "You are offline.",
  "home.offlineBody": "Showing sample data until the server can be reached.",
  "home.sampleTitle": "Sample advice",
  "home.sampleBody": "Connect to the server to act on real advice.",
  "home.startedTitle": "Watering started",
  "home.snoozedTitle": "We'll remind you later",
  "home.sendFailed": "Couldn't send. Please try again.",
  "home.detailsSoon": "The full advice screen is coming soon.",
  "home.signOutTitle": "Sign out of this phone?",
  "home.signOut": "Sign out",
  "home.cancel": "Cancel",

  "advice.irrigation": "Irrigation",
  "advice.pest": "Pests",
  "advice.fertilizer": "Fertilizer",

  "weather.clear": "Sunny",
  "weather.partly_cloudy": "Partly cloudy",
  "weather.cloudy": "Cloudy",
  "weather.rain": "Rain",
  "weather.storm": "Storm",
  "weather.noRainDays": "No rain expected for {days} days",
  "weather.rainIn": "Rain expected in {hours} h",
  "weather.humidity": "Humidity {percent}%",
  "weather.wind": "Wind {speed} km/h",

  "time.justNow": "just now",
  "time.minutesAgo": "{n} min ago",
  "time.hoursAgo": "{n} h ago",
  "time.daysAgo": "{n} d ago",
} as const;

export type MessageKey = keyof typeof en;
type Messages = Record<MessageKey, string>;

const km: Messages = {
  "lang.label": "ភាសា",

  "signIn.tagline": "ដំបូន្មានទាន់ពេលសម្រាប់គ្រប់ស្រែចម្ការ ពីទិន្នន័យកសិដ្ឋានរបស់អ្នកផ្ទាល់។",
  "signIn.phone": "លេខទូរស័ព្ទ",
  "signIn.phonePlaceholder": "លេខទូរស័ព្ទ",
  "signIn.phoneInvalid": "សូមបញ្ចូលលេខទូរស័ព្ទរបស់អ្នក ដោយមិនបាច់ដាក់លេខកូដប្រទេស។",
  "signIn.code": "លេខកូដពីសារ SMS",
  "signIn.codeSentTo": "យើងបានផ្ញើលេខកូដ ៦ ខ្ទង់ទៅ {phone}។",
  "signIn.codeWrong": "លេខកូដមិនត្រឹមត្រូវទេ។ សូមពិនិត្យសារ SMS ហើយព្យាយាមម្ដងទៀត។",
  "signIn.resendIn": "ផ្ញើម្ដងទៀតក្នុងរយៈពេល {time}",
  "signIn.resend": "ផ្ញើលេខកូដថ្មី",
  "signIn.changeNumber": "ប្ដូរលេខ",
  "signIn.sendCode": "ផ្ញើលេខកូដ",
  "signIn.continue": "បន្ត",
  "signIn.privacy": "ទិន្នន័យកសិដ្ឋានជារបស់អ្នក។ អ្នកអាចនាំចេញ ឬលុបវាបានគ្រប់ពេល។",
  "signIn.smsOnly": "គ្មានស្មាតហ្វូនទេ? ដំបូន្មានក៏អាចផ្ញើតាមសារ SMS បានដែរ។",
  "signIn.demo": "របៀបសាកល្បង៖ មិនមានការផ្ញើសារ SMS ទេ។ សូមប្រើលេខកូដ {code}។",

  "error.network": "មិនអាចភ្ជាប់ទៅម៉ាស៊ីនមេបានទេ។ សូមពិនិត្យការតភ្ជាប់ ហើយព្យាយាមម្ដងទៀត។",
  "error.generic": "មានបញ្ហាកើតឡើង។ សូមព្យាយាមម្ដងទៀត។",

  "home.morning": "អរុណសួស្តី",
  "home.afternoon": "ទិវាសួស្តី",
  "home.evening": "សាយណ្ហសួស្តី",
  "home.alerts": "ការជូនដំណឹង",
  "home.account": "គណនី",
  "home.attention": "ត្រូវការការយកចិត្តទុកដាក់",
  "home.newCount": "ថ្មី {count}",
  "home.allDone": "ពេលនេះមិនមានអ្វីត្រូវធ្វើទេ។ យើងនឹងប្រាប់អ្នកនៅពេលមាន។",
  "home.confidentAgo": "ជឿជាក់ {percent}% · {ago}",
  "home.aboutMinutes": "ប្រហែល {minutes} នាទី",
  "home.startWatering": "ចាប់ផ្ដើមស្រោចទឹក",
  "home.later": "ពេលក្រោយ",
  "home.details": "មើលមូលហេតុ",
  "home.yourFields": "ស្រែចម្ការរបស់អ្នក",
  "home.seeAll": "មើលទាំងអស់",
  "home.moisture": "សំណើមដី {percent}%",
  "home.offlineTitle": "អ្នកមិនមានអ៊ីនធឺណិតទេ។",
  "home.offlineBody": "កំពុងបង្ហាញទិន្នន័យគំរូ រហូតដល់អាចភ្ជាប់ម៉ាស៊ីនមេបាន។",
  "home.sampleTitle": "ដំបូន្មានគំរូ",
  "home.sampleBody": "សូមភ្ជាប់ម៉ាស៊ីនមេ ដើម្បីអនុវត្តតាមដំបូន្មានពិត។",
  "home.startedTitle": "បានចាប់ផ្ដើមស្រោចទឹក",
  "home.snoozedTitle": "យើងនឹងរំលឹកអ្នកពេលក្រោយ",
  "home.sendFailed": "ផ្ញើមិនបានទេ។ សូមព្យាយាមម្ដងទៀត។",
  "home.detailsSoon": "ទំព័រដំបូន្មានលម្អិតនឹងមកដល់ឆាប់ៗនេះ។",
  "home.signOutTitle": "ចាកចេញពីទូរស័ព្ទនេះ?",
  "home.signOut": "ចាកចេញ",
  "home.cancel": "បោះបង់",

  "advice.irrigation": "ការស្រោចស្រព",
  "advice.pest": "សត្វល្អិត",
  "advice.fertilizer": "ជី",

  "weather.clear": "មានពន្លឺថ្ងៃ",
  "weather.partly_cloudy": "មានពពកខ្លះ",
  "weather.cloudy": "មានពពក",
  "weather.rain": "ភ្លៀង",
  "weather.storm": "ព្យុះ",
  "weather.noRainDays": "មិនមានភ្លៀងរយៈពេល {days} ថ្ងៃខាងមុខ",
  "weather.rainIn": "អាចមានភ្លៀងក្នុងរយៈពេល {hours} ម៉ោង",
  "weather.humidity": "សំណើម {percent}%",
  "weather.wind": "ខ្យល់ {speed} គ.ម/ម៉ោង",

  "time.justNow": "អម្បាញ់មិញ",
  "time.minutesAgo": "{n} នាទីមុន",
  "time.hoursAgo": "{n} ម៉ោងមុន",
  "time.daysAgo": "{n} ថ្ងៃមុន",
};

export const LANGUAGES = [
  { code: "en", name: "English", locale: "en-GB", messages: en as Messages },
  { code: "km", name: "ខ្មែរ", locale: "km-KH", messages: km },
] as const;

export type LanguageCode = (typeof LANGUAGES)[number]["code"];
export type Vars = Record<string, string | number>;

const STORAGE_KEY = "app.language";

function languageFor(code: string | null | undefined) {
  return LANGUAGES.find((l) => l.code === code) ?? LANGUAGES[0];
}

type I18n = {
  language: LanguageCode;
  /** BCP 47 tag for dates and numbers, e.g. `en-GB`. */
  locale: string;
  setLanguage: (code: LanguageCode) => void;
  t: (key: MessageKey, vars?: Vars) => string;
};

const I18nContext = createContext<I18n | null>(null);

export function I18nProvider({ children }: { children: ReactNode }): JSX.Element {
  const [language, setLanguageState] = useState<LanguageCode>("en");

  useEffect(() => {
    storage.get(STORAGE_KEY).then((saved) => setLanguageState(languageFor(saved).code));
  }, []);

  const value = useMemo<I18n>(() => {
    const lang = languageFor(language);
    return {
      language: lang.code,
      locale: lang.locale,
      setLanguage: (code) => {
        setLanguageState(code);
        void storage.set(STORAGE_KEY, code);
      },
      t: (key, vars) => format(lang.messages[key] ?? en[key], vars),
    };
  }, [language]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18n {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error("useI18n must be used inside <I18nProvider>");
  return ctx;
}

function format(template: string, vars?: Vars): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in vars ? String(vars[name]) : match
  );
}

/** "2 min ago" style label for an ISO timestamp. */
export function timeAgo(iso: string, t: I18n["t"], now = Date.now()): string {
  const minutes = Math.floor((now - Date.parse(iso)) / 60_000);
  if (!Number.isFinite(minutes) || minutes < 1) return t("time.justNow");
  if (minutes < 60) return t("time.minutesAgo", { n: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t("time.hoursAgo", { n: hours });
  return t("time.daysAgo", { n: Math.floor(hours / 24) });
}
