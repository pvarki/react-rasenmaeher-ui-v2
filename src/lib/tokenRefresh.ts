const REFRESH_PATH = "/api/v1/token/jwt/refresh";

function claims(token: string): { iat?: number; exp?: number } {
  try {
    const part = token.split(".")[1].replace(/-/g, "+").replace(/_/g, "/");
    return JSON.parse(atob(part)) as { iat?: number; exp?: number };
  } catch {
    return {};
  }
}

function stored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** True for a token that the deployment still accepts. */
export function tokenLive(token: string, now = Date.now()): boolean {
  const { exp } = claims(token);
  return !!exp && now / 1000 < exp;
}

/** True while an enrollment waits for approval with a live token. */
export function waitingForApproval(): boolean {
  const token = stored("token");
  return !!token && !!stored("approveCode") && tokenLive(token);
}

/**
 * True when less than a quarter of the lifetime of a live token is left: after
 * 3 h of a 4 h enrollment token, after 45 min of a 1 h refreshed token.
 */
export function refreshDue(token: string, now = Date.now()): boolean {
  const { iat, exp } = claims(token);
  return (
    typeof iat === "number" &&
    typeof exp === "number" &&
    now / 1000 >= exp - (exp - iat) / 4 &&
    now / 1000 < exp
  );
}

/** Refresh the enrollment token when it is due and still waits for approval. */
export async function refreshToken(): Promise<void> {
  const token = stored("token");
  if (!token || !stored("approveCode") || !refreshDue(token)) return;
  try {
    const reply = await fetch(REFRESH_PATH, {
      headers: { Authorization: `Bearer ${token}` },
    });
    if (!reply.ok) return;
    const { jwt } = (await reply.json()) as { jwt?: string };
    // The certificate replaces the token. Do not bring back a removed token.
    if (jwt && stored("token") === token) localStorage.setItem("token", jwt);
  } catch {
    return;
  }
}

/**
 * Check each minute, and when the page shows again after a sleep. Returns the
 * stop function, for a useEffect in the waiting room.
 */
export function startTokenRefresh(): () => void {
  const onVisible = () => {
    if (document.visibilityState === "visible") void refreshToken();
  };
  void refreshToken();
  const timer = setInterval(() => void refreshToken(), 60_000);
  document.addEventListener("visibilitychange", onVisible);
  return () => {
    clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisible);
  };
}
