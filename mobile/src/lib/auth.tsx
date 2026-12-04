// The signed-in farmer. The session is kept in secure storage so the farmer stays signed in
// across launches; the root layout shows the sign-in screen while there is none.
//
// The access token lasts 15 minutes. When a request gets a 401, api.ts renews it with the
// refresh token (session-refresh.ts) and the new pair is saved here. When farm-api refuses the
// refresh token (30 days unused, or already used), the farmer is signed out and asked to sign in
// again.
import {
  createContext,
  type JSX,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";

import { api, type Session, setAccessToken, setSessionRefresher } from "./api";
import { offline } from "./offline";
import { push } from "./push";
import { SessionRefresher } from "./session-refresh";
import { storage } from "./storage";

const STORAGE_KEY = "auth.session";

type Auth = {
  /** False until the saved session has been read. */
  isReady: boolean;
  session: Session | null;
  /** The last session ended because it expired, not because the farmer signed out. */
  expired: boolean;
  requestCode: (phone: string) => Promise<{ resend_after_secs: number }>;
  verifyCode: (phone: string, code: string) => Promise<void>;
  signOut: () => Promise<void>;
};

const AuthContext = createContext<Auth | null>(null);

/** The demo session (api.ts DEMO_AUTH) has no real tokens to refresh. */
const refreshable = (s: Session | null) => (s && s.access_token !== "demo" ? s : null);

export function AuthProvider({ children }: { children: ReactNode }): JSX.Element {
  const [isReady, setReady] = useState(false);
  const [session, setSession] = useState<Session | null>(null);
  const [expired, setExpired] = useState(false);

  const [refresher] = useState(
    () =>
      new SessionRefresher<Session>({
        refresh: (token) => api.refresh(token),
        onRefreshed: async (next) => {
          setAccessToken(next.access_token);
          setSession(next);
          await storage.set(STORAGE_KEY, JSON.stringify(next));
        },
        onRejected: async (ended) => {
          // Same clean-up as signing out. The push token can't be removed without a valid
          // access token; it expires on the server after 60 days.
          setAccessToken(null);
          setSession(null);
          setExpired(true);
          await offline.clear(ended.user.user_id);
          await storage.remove(STORAGE_KEY);
        },
      })
  );

  useEffect(() => {
    setSessionRefresher(refresher);
    return () => setSessionRefresher(null);
  }, [refresher]);

  useEffect(() => {
    storage
      .get(STORAGE_KEY)
      .then((raw) => {
        const saved = raw ? (JSON.parse(raw) as Session) : null;
        setAccessToken(saved?.access_token ?? null);
        refresher.set(refreshable(saved));
        setSession(saved);
      })
      .catch(() => setSession(null))
      .finally(() => setReady(true));
  }, [refresher]);

  const value = useMemo<Auth>(
    () => ({
      isReady,
      session,
      expired,
      requestCode: (phone) => api.requestCode(phone),
      verifyCode: async (phone, code) => {
        const next = await api.verifyCode(phone, code);
        setAccessToken(next.access_token);
        refresher.set(refreshable(next));
        await storage.set(STORAGE_KEY, JSON.stringify(next));
        setExpired(false);
        setSession(next);
      },
      signOut: async () => {
        // The saved feed and queued answers are this farmer's data: don't leave them on the phone.
        if (session) await offline.clear(session.user.user_id);
        // While still signed in: removing the token needs the access token.
        await push.unregister();
        refresher.set(null);
        setAccessToken(null);
        await storage.remove(STORAGE_KEY);
        setSession(null);
      },
    }),
    [isReady, session, expired, refresher]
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
