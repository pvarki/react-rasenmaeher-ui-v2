import { DeviceIdentity } from "@opendefence/native";
import { apiUrl } from "./api";
import { allDeployments, isNative, selectedDeployment } from "./native";
import { saveSession, sessionValue } from "./session";

const REFRESH_PATH = "/api/v1/token/jwt/refresh";

function claims(token: string): { iat?: number; exp?: number } {
  try {
    const part = token.split(".")[1].replace(/-/g, "+").replace(/_/g, "/");
    return JSON.parse(atob(part)) as { iat?: number; exp?: number };
  } catch {
    return {};
  }
}

/** True for a token that the deployment still accepts. */
export function tokenLive(token: string, now = Date.now()): boolean {
  const { exp } = claims(token);
  return !!exp && now / 1000 < exp;
}

/** True while an enrollment waits for approval with a live token. */
export function waitingForApproval(): boolean {
  const token = sessionValue("token");
  return !!token && !!sessionValue("approveCode") && tokenLive(token);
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

async function refreshed(
  url: string,
  token: string,
): Promise<string | undefined> {
  try {
    const reply = await fetch(url, {
      headers: { Authorization: `Bearer ${token}` },
    });
    if (!reply.ok) return;
    return ((await reply.json()) as { jwt?: string }).jwt;
  } catch {
    return;
  }
}

async function refreshSelected(): Promise<void> {
  const token = sessionValue("token");
  if (!token || !sessionValue("approveCode") || !refreshDue(token)) return;
  const jwt = await refreshed(apiUrl(REFRESH_PATH), token);
  // The certificate replaces the token. Do not bring back a removed token.
  if (jwt && sessionValue("token") === token) await saveSession({ token: jwt });
}

/** App mode: an enrollment of a deployment that is not selected. */
async function refreshOther(id: string, origin: string): Promise<void> {
  const read = async () => {
    const { value } = await DeviceIdentity.getSession({ id });
    return value ? (JSON.parse(value) as Record<string, string>) : {};
  };
  const { token, approveCode } = await read();
  if (!token || !approveCode || !refreshDue(token)) return;
  const jwt = await refreshed(`${origin}${REFRESH_PATH}`, token);
  const values = await read();
  if (jwt && values.token === token) {
    await DeviceIdentity.setSession({
      id,
      value: JSON.stringify({ ...values, token: jwt }),
    });
  }
}

/**
 * Refresh the enrollment tokens that are due and still wait for approval. App
 * mode: of each deployment, so that enrollments that wait for approval at the
 * same time keep their sessions.
 */
export async function refreshTokens(): Promise<void> {
  await refreshSelected().catch(() => undefined);
  if (!isNative) return;
  const selected = selectedDeployment()?.id;
  for (const { id, origin } of allDeployments()) {
    if (id !== selected) await refreshOther(id, origin).catch(() => undefined);
  }
}

/**
 * Check each minute, and when the page shows again after a sleep. Returns the
 * stop function, for a useEffect in the waiting room.
 */
export function startTokenRefresh(): () => void {
  const onVisible = () => {
    if (document.visibilityState === "visible") void refreshTokens();
  };
  void refreshTokens();
  const timer = setInterval(() => void refreshTokens(), 60_000);
  document.addEventListener("visibilitychange", onVisible);
  return () => {
    clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisible);
  };
}
