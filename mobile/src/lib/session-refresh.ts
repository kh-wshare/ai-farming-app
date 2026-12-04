// Renews the 15-minute access token with the refresh token (FR-01). Pure logic, so `npm test`
// can check it; api.ts calls `renew` when a request gets a 401.
//
// farm-api's refresh tokens work once: using one deletes it and issues a new pair. So requests
// that fail together must share one refresh. A second refresh with the old token would be
// refused and sign the farmer out.

export type Tokens = { access_token: string; refresh_token: string };

export type RefreshDeps<S extends Tokens> = {
  /** Calls the refresh route. Null when the server refuses the token (expired, used, revoked). */
  refresh: (refreshToken: string) => Promise<S | null>;
  /** Save the new session. */
  onRefreshed: (session: S) => Promise<void> | void;
  /** The session is over: show the sign-in screen. */
  onRejected: (ended: S) => Promise<void> | void;
};

export class SessionRefresher<S extends Tokens> {
  private session: S | null = null;
  private inFlight: Promise<S | null> | null = null;
  private readonly deps: RefreshDeps<S>;

  // A plain field, not a parameter property: `npm test` runs with type stripping only.
  constructor(deps: RefreshDeps<S>) {
    this.deps = deps;
  }

  /** The current session, after sign-in, sign-out or a refresh done elsewhere. */
  set(session: S | null): void {
    this.session = session;
  }

  /**
   * A fresh access token after a 401 to a request sent with `usedToken`, or null when there is
   * no session any more. A request that used an older token gets the current one without a new
   * refresh. Throws when the server can't be reached; the session is kept, so the next request
   * tries again.
   */
  async renew(usedToken: string | null): Promise<string | null> {
    const session = this.session;
    if (!session) return null;
    if (usedToken !== session.access_token) return session.access_token;
    this.inFlight ??= this.run(session).finally(() => {
      this.inFlight = null;
    });
    return (await this.inFlight)?.access_token ?? null;
  }

  private async run(session: S): Promise<S | null> {
    const next = await this.deps.refresh(session.refresh_token);
    // Signed out, or signed in again, while the refresh ran: that session wins.
    if (this.session !== session) return this.session;
    this.session = next;
    if (next) await this.deps.onRefreshed(next);
    else await this.deps.onRejected(session);
    return next;
  }
}
