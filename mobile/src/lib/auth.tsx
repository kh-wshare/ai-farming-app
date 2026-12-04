// The signed-in farmer. The session is kept in secure storage so the farmer stays signed in
// across launches; the root layout shows the sign-in screen while there is none.
//
// TODO(FR-01): refresh the 15-minute access token with the refresh token once farm-api has
// /v1/auth/refresh.
import {
  createContext,
  type JSX,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";

import { api, type Session, setAccessToken } from "./api";
import { offline } from "./offline";
import { push } from "./push";
import { storage } from "./storage";

const STORAGE_KEY = "auth.session";

type Auth = {
  /** False until the saved session has been read. */
  isReady: boolean;
  session: Session | null;
  requestCode: (phone: string) => Promise<{ resend_after_secs: number }>;
  verifyCode: (phone: string, code: string) => Promise<void>;
  signOut: () => Promise<void>;
};

const AuthContext = createContext<Auth | null>(null);

export function AuthProvider({ children }: { children: ReactNode }): JSX.Element {
  const [isReady, setReady] = useState(false);
  const [session, setSession] = useState<Session | null>(null);

  useEffect(() => {
    storage
      .get(STORAGE_KEY)
      .then((raw) => {
        const saved = raw ? (JSON.parse(raw) as Session) : null;
        setAccessToken(saved?.access_token ?? null);
        setSession(saved);
      })
      .catch(() => setSession(null))
      .finally(() => setReady(true));
  }, []);

  const value = useMemo<Auth>(
    () => ({
      isReady,
      session,
      requestCode: (phone) => api.requestCode(phone),
      verifyCode: async (phone, code) => {
        const next = await api.verifyCode(phone, code);
        setAccessToken(next.access_token);
        await storage.set(STORAGE_KEY, JSON.stringify(next));
        setSession(next);
      },
      signOut: async () => {
        // The saved feed and queued answers are this farmer's data: don't leave them on the phone.
        if (session) await offline.clear(session.user.user_id);
        // While still signed in: removing the token needs the access token.
        await push.unregister();
        setAccessToken(null);
        await storage.remove(STORAGE_KEY);
        setSession(null);
      },
    }),
    [isReady, session]
  );

  // Register for push once signed in (again at every start, which keeps the token fresh).
  const userId = session?.user.user_id;
  const demo = session?.access_token === "demo";
  useEffect(() => {
    if (userId && !demo) void push.register();
  }, [userId, demo]);

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): Auth {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error("useAuth must be used inside <AuthProvider>");
  return ctx;
}
