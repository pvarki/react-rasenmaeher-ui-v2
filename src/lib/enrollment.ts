import { DeviceIdentity } from "@opendefence/native";
import { apiUrl } from "./api";
import {
  allDeployments,
  deploymentOrigin,
  draftOrigin,
  identityStatus,
  loadNativeState,
  restartAt,
  selectedDeployment,
  setDraftOrigin,
} from "./native";
import { loadSession, saveSession, sessionValue } from "./session";

/**
 * App mode: the enrollment sequence with a CSR from the device key.
 *
 * - "rejected": the deployment refused the callsign or the code. The user
 *   can try again with the same key, or go back to remove the key.
 * - "unreachable": the deployment did not answer, and it has no request
 *   from this device. The user can try again.
 * - "uncertain": the reply to the request is lost. The deployment can have
 *   the request, so the app keeps the key and sends no other CSR.
 * - "device": the device could not make the key or the CSR.
 */
export class EnrollmentError extends Error {
  kind: "rejected" | "unreachable" | "uncertain" | "device";
  statusCode?: number;
  /** The `code` of a plugin failure, for example HardwareUnavailable. */
  code?: string;

  constructor(
    kind: EnrollmentError["kind"],
    options: { statusCode?: number; code?: string } = {},
  ) {
    super(`Enrollment ${kind}`);
    this.name = "EnrollmentError";
    this.kind = kind;
    this.statusCode = options.statusCode;
    this.code = options.code;
  }
}

interface Request {
  code: string;
  codeType: "admin" | "user";
  callsign: string;
  /** Asked when the device can make only a software key. False stops here. */
  confirmSoftwareKey: () => Promise<boolean>;
}

// A one-time admin code gives its token only once. Keep the token for a
// second attempt with a different callsign.
let adminToken: { code: string; jwt: string } | undefined;

let active = false;

/**
 * Enroll and save the session. The result is the next route.
 * A second call while a request is active does nothing.
 */
export async function enrollWithDeviceKey(
  request: Request,
): Promise<"/waiting-room" | "/mtls-install" | undefined> {
  if (active) return undefined;
  active = true;
  try {
    return await enroll(request);
  } finally {
    active = false;
  }
}

async function enroll({
  code,
  codeType,
  callsign,
  confirmSoftwareKey,
}: Request) {
  const origin = deploymentOrigin();
  if (!origin) throw new EnrollmentError("device");

  // Nothing is saved before this request, so its failure needs no cleanup.
  const rootPem = await send("/ca/public/root_ca.pem", { method: "GET" }).then(
    (reply) => reply.text(),
  );

  // Continue the selected entry when it is an enrollment of this deployment
  // that is not complete. Otherwise add an entry: one deployment can have
  // several, for example an administrator and a user.
  await loadNativeState();
  const current = selectedDeployment();
  const id =
    current?.origin === origin && identityStatus().phase !== "ready"
      ? current.id
      : (await DeviceIdentity.addDeployment({ origin })).id;
  await loadNativeState();
  // The session in memory must be the session of this deployment.
  await loadSession();

  const discard = () => removeEntry(id, origin);

  let csr: string;
  let software: boolean;
  try {
    const prepared = await DeviceIdentity.prepareCsr({
      id,
      commonName: callsign,
      rootPem,
    });
    csr = prepared.csrPem;
    software = prepared.keySecurity === "software";
  } catch (error) {
    const code = (error as { code?: string }).code;
    // A certificate is installed: keep the deployment.
    if (code !== "ActiveEnrollment") await discard();
    throw new EnrollmentError("device", { code });
  }
  // The user may expect a security chip or a security key. Nothing is sent yet.
  if (software && !(await confirmSoftwareKey())) {
    await discard();
    return undefined;
  }

  let token: string | undefined;
  if (codeType === "admin") {
    try {
      if (adminToken?.code !== code) {
        adminToken = { code, jwt: await exchange(code) };
      }
    } catch (error) {
      await discard();
      throw error;
    }
    token = adminToken.jwt;
  }

  // Save the pending state before the request. If the reply is lost, the
  // next start shows the user what to do.
  await saveSession({ pending: "true", callsign });
  try {
    if (codeType === "user") {
      const reply = await post("/api/v1/enrollment/invitecode/enroll", {
        invite_code: code,
        callsign,
        csr,
      });
      const data = (await reply.json()) as {
        jwt?: string;
        approvecode?: string;
      };
      if (!data.jwt || !data.approvecode)
        throw new EnrollmentError("uncertain");
      await saveSession({
        token: data.jwt,
        approveCode: data.approvecode,
        pending: null,
      });
      setDraftOrigin(null);
      return "/waiting-room" as const;
    }

    const reply = await post(
      "/api/v1/firstuser/add-admin",
      { callsign, csr },
      token,
    );
    const added = (await reply.json()) as {
      admin_added?: boolean;
      jwt_exchange_code?: string;
    };
    if (!added.admin_added || !added.jwt_exchange_code) {
      throw new EnrollmentError("uncertain");
    }
    // The deployment has the administrator now. Save the code first, so a
    // lost reply to the next request does not lose the certificate.
    await saveSession({ exchangeCode: added.jwt_exchange_code, pending: null });
    setDraftOrigin(null);
    adminToken = undefined;
    await finishAdminEnrollment().catch(() => {
      // The install step tries again.
    });
    return "/mtls-install" as const;
  } catch (error) {
    if (!(error instanceof EnrollmentError)) throw error;
    if (error.kind === "rejected") {
      // Keep the entry and its key for a new attempt: cancelEnrollment removes them.
      await saveSession({ pending: null });
      throw error;
    }
    // The deployment can have the request. Keep the key and the pending state.
    throw new EnrollmentError("uncertain", { statusCode: error.statusCode });
  }
}

/** An empty deployment must not stay in the list. */
async function removeEntry(id: string, origin: string) {
  await DeviceIdentity.removeDeployment({ id });
  // The plugin selects another deployment, but a new attempt goes to this one.
  await DeviceIdentity.selectDeployment({});
  setDraftOrigin(origin);
  await loadNativeState();
  await loadSession();
}

/**
 * The user leaves the callsign page. Remove the entry and the key of an
 * enrollment that the deployment does not have.
 */
export async function cancelEnrollment(): Promise<void> {
  const current = selectedDeployment();
  if (
    !current ||
    current.origin !== draftOrigin() ||
    identityStatus().phase === "ready" ||
    sessionValue("pending") ||
    sessionValue("token") ||
    sessionValue("exchangeCode")
  )
    return;
  await removeEntry(current.id, current.origin);
}

/** Exchange the saved code of a new administrator for the token. */
export async function finishAdminEnrollment(): Promise<void> {
  const exchangeCode = sessionValue("exchangeCode");
  if (!exchangeCode) return;
  await saveSession({
    token: await exchange(exchangeCode),
    exchangeCode: null,
  });
}

async function exchange(code: string): Promise<string> {
  const reply = await post("/api/v1/token/code/exchange", { code });
  const data = (await reply.json()) as { jwt?: string };
  if (!data.jwt) throw new EnrollmentError("uncertain");
  return data.jwt;
}

function post(path: string, body: unknown, token?: string): Promise<Response> {
  return send(path, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify(body),
  });
}

/** A 4xx reply is a refusal. A network failure or a 5xx reply is no answer. */
async function send(path: string, init: RequestInit): Promise<Response> {
  let reply: Response;
  try {
    reply = await fetch(apiUrl(path), init);
  } catch {
    throw new EnrollmentError("unreachable");
  }
  if (reply.ok) return reply;
  throw new EnrollmentError(
    reply.status >= 400 && reply.status < 500 ? "rejected" : "unreachable",
    { statusCode: reply.status },
  );
}

/**
 * Get the certificate and give it to the device key.
 * The result is false while the deployment does not have the certificate.
 */
export async function installCertificate(): Promise<boolean> {
  const id = selectedDeployment()?.id;
  const callsign = sessionValue("callsign");
  if (!id || !callsign) throw new EnrollmentError("device");
  try {
    await finishAdminEnrollment();
  } catch (error) {
    if ((error as EnrollmentError).kind === "unreachable") return false;
    throw error;
  }
  const token = sessionValue("token");
  if (!token) throw new EnrollmentError("rejected");

  let reply: Response;
  try {
    reply = await fetch(apiUrl(`/api/v1/enduserpfx/${callsign}.pem`), {
      headers: { Authorization: `Bearer ${token}` },
    });
  } catch {
    return false;
  }
  if (reply.status === 404 || reply.status >= 500) return false;
  if (!reply.ok) {
    // The deployment gives this reply for a short time after the approval.
    const detail = await reply
      .json()
      .then((body: { detail?: string }) => body.detail)
      .catch(() => undefined);
    if (reply.status === 403 && detail === "Invalid userid in payload") {
      return false;
    }
    throw new EnrollmentError("rejected", { statusCode: reply.status });
  }
  try {
    await DeviceIdentity.installChain({ id, chainPem: await reply.text() });
  } catch (error) {
    throw new EnrollmentError("device", {
      code: (error as { code?: string }).code,
    });
  }
  // The certificate replaces the token.
  await saveSession({
    token: null,
    approveCode: null,
    cert_downloaded: "true",
  });
  await loadNativeState();
  return true;
}

/**
 * Go to the deployment of an invite. An enrollment of that deployment that
 * is not complete continues. A complete enrollment stays, and the invite
 * starts one more identity for the same deployment.
 */
export async function openInvite(invite: {
  origin: string;
  code: string;
  guidesOff: boolean;
}): Promise<void> {
  for (const saved of allDeployments()) {
    if (saved.origin !== invite.origin) continue;
    const { phase } = await DeviceIdentity.status({ id: saved.id });
    if (phase === "ready") continue;
    await DeviceIdentity.selectDeployment({ id: saved.id });
    setDraftOrigin(null);
    restartAt("/");
    return;
  }
  await DeviceIdentity.selectDeployment({});
  setDraftOrigin(invite.origin);
  const search = new URLSearchParams({ code: invite.code });
  if (invite.guidesOff) search.set("guides", "off");
  restartAt(`/login?${search}`);
}

/**
 * Give a new entry the key and the certificate in a security key slot that
 * another device enrolled. The result is the id of the entry. The probe of the
 * deployment window then checks that the deployment accepts the key.
 */
export async function adoptSecurityKey(
  deployment: string,
  slot: string,
): Promise<string> {
  // parseInvite checks and completes the address. Adoption needs no code.
  const { origin } = await DeviceIdentity.parseInvite({
    deployment,
    code: "adopt",
  });
  const { id } = await DeviceIdentity.addDeployment({ origin });
  await loadNativeState();
  await loadSession();
  try {
    const [rootPem, intermediatesPem] = await Promise.all(
      ["/ca/public/root_ca.pem", "/ca/public/intermediate_ca.pem"].map((path) =>
        send(path, { method: "GET" }).then((reply) => reply.text()),
      ),
    );
    const status = await DeviceIdentity.adoptSecurityKeySlot({
      id,
      slot,
      rootPem,
      intermediatesPem,
    });
    await saveSession({
      callsign: status.commonName ?? null,
      cert_downloaded: "true",
    });
    return id;
  } catch (error) {
    // The entry has no key of its own: removing it leaves the security key alone.
    await DeviceIdentity.removeDeployment({ id });
    await DeviceIdentity.selectDeployment({});
    await loadNativeState();
    await loadSession();
    throw error;
  }
}

/** Stop the approval poll when the deployment refuses the token. */
export function pollMustStop(statusCode: number | undefined): boolean {
  return statusCode === 401 || statusCode === 403;
}
