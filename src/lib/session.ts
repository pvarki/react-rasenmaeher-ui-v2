import { DeviceIdentity } from "@opendefence/native";
import { isNative, selectedDeployment } from "./native";

/**
 * The enrollment session: what the UI needs to continue an enrollment.
 * `pending` is set before the enroll request and cleared by its reply.
 * `exchangeCode` is the code that gives a new administrator the token.
 */
export type SessionKey =
  | "token"
  | "callsign"
  | "approveCode"
  | "cert_downloaded"
  | "pending"
  | "exchangeCode";

type Values = Partial<Record<SessionKey, string>>;

// App mode keeps the session in protected native storage, because the
// operating system can delete web storage. This is the copy for sync reads.
let values: Values = {};

/** App mode: read the session of the selected deployment before the router starts. */
export async function loadSession(): Promise<void> {
  const id = selectedDeployment()?.id;
  values = {};
  if (!isNative || !id) return;
  const { value } = await DeviceIdentity.getSession({ id });
  try {
    values = value ? (JSON.parse(value) as Values) : {};
  } catch {
    values = {};
  }
}

export function sessionValue(key: SessionKey): string | null {
  if (isNative) return values[key] ?? null;
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** Save the given values. A null value removes its key. */
export async function saveSession(
  changes: Partial<Record<SessionKey, string | null>>,
): Promise<void> {
  if (!isNative) {
    for (const [key, value] of Object.entries(changes)) {
      if (value === null) localStorage.removeItem(key);
      else if (value !== undefined) localStorage.setItem(key, value);
    }
    return;
  }
  const id = selectedDeployment()?.id;
  if (!id) throw new Error("No deployment is selected");
  const next: Values = { ...values };
  for (const [key, value] of Object.entries(changes)) {
    if (value === null) delete next[key as SessionKey];
    else if (value !== undefined) next[key as SessionKey] = value;
  }
  await DeviceIdentity.setSession({ id, value: JSON.stringify(next) });
  values = next;
}
