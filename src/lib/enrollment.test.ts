import { beforeEach, expect, test, vi } from "vitest";

// A plugin that keeps one deployment list and one session, as the app does.
const device = vi.hoisted(() => {
  const state = {
    deployments: [] as {
      id: string;
      origin: string;
      name: string;
      color: number;
    }[],
    selected: undefined as string | undefined,
    sessions: {} as Record<string, string | undefined>,
    csrs: [] as string[],
    failCsr: undefined as string | undefined,
    failAdopt: undefined as string | undefined,
    adopted: [] as object[],
    keySecurity: "tee",
    phase: "csrReady",
    added: 0,
  };
  return {
    state,
    plugin: {
      listDeployments: async () => ({
        deployments: state.deployments,
        selected: state.selected,
      }),
      addDeployment: async ({ origin }: { origin: string }) => {
        const item = { id: `id-${++state.added}`, origin, name: "", color: 1 };
        state.deployments.push(item);
        state.selected = item.id;
        return item;
      },
      removeDeployment: async ({ id }: { id: string }) => {
        state.deployments = state.deployments.filter((item) => item.id !== id);
        state.sessions[id] = undefined;
        // As the plugin does: select the first deployment that is left.
        if (state.selected === id) state.selected = state.deployments[0]?.id;
      },
      prepareCsr: async ({ commonName }: { commonName: string }) => {
        if (state.failCsr) throw { code: state.failCsr };
        // The same common name gives the same request.
        const csrPem = `CSR for ${commonName}`;
        state.csrs.push(csrPem);
        return { phase: "csrReady", csrPem, keySecurity: state.keySecurity };
      },
      selectDeployment: async ({ id }: { id?: string }) => {
        state.selected = id;
      },
      status: async () => ({ phase: state.phase }),
      parseInvite: async ({ deployment }: { deployment: string }) => ({
        origin: `https://${deployment}`,
        code: "adopt",
        guidesOff: false,
      }),
      adoptSecurityKeySlot: async (options: {
        id: string;
        slot: string;
        rootPem: string;
        intermediatesPem: string;
      }) => {
        state.adopted.push(options);
        if (state.failAdopt) throw { code: state.failAdopt };
        return { phase: "ready", commonName: "Otter1" };
      },
      getSession: async ({ id }: { id: string }) => ({
        value: state.sessions[id],
      }),
      setSession: async ({ id, value }: { id: string; value?: string }) => {
        state.sessions[id] = value;
      },
    },
  };
});

vi.mock("@capacitor/core", () => ({
  Capacitor: { isNativePlatform: () => true, getPlatform: () => "ios" },
}));
vi.mock("@opendefence/native", () => ({
  DeviceIdentity: device.plugin,
  PrivacyCover: { setColor: () => Promise.resolve() },
}));

import {
  adoptSecurityKey,
  cancelEnrollment,
  enrollWithDeviceKey,
  openInvite,
  pollMustStop,
} from "./enrollment";
import {
  allDeployments,
  draftOrigin,
  loadNativeState,
  setDraftOrigin,
} from "./native";
import { sessionValue } from "./session";

const ORIGIN = "https://join.example.org";
const ID = "id-1";
const invite = {
  code: "INVITE01",
  codeType: "user" as const,
  callsign: "Otter1",
  confirmSoftwareKey: async () => true,
};

type Reply = { status: number; body?: unknown } | "offline";
let replies: Record<string, Reply[]>;
let requests: { path: string; body?: Record<string, string> }[];

beforeEach(() => {
  const web = new Map<string, string>();
  vi.stubGlobal("sessionStorage", {
    getItem: (key: string) => web.get(key) ?? null,
    setItem: (key: string, value: string) => web.set(key, value),
    removeItem: (key: string) => web.delete(key),
  });
  Object.assign(device.state, {
    deployments: [],
    selected: undefined,
    sessions: {},
    csrs: [],
    failCsr: undefined,
    failAdopt: undefined,
    adopted: [],
    keySecurity: "tee",
    phase: "csrReady",
    added: 0,
  });
  setDraftOrigin(ORIGIN);
  replies = { "/ca/public/root_ca.pem": [{ status: 200, body: "ROOT" }] };
  requests = [];
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    const path = url.replace(ORIGIN, "");
    requests.push({
      path,
      body: init?.body ? JSON.parse(init.body as string) : undefined,
    });
    const reply = replies[path]?.shift();
    if (!reply || reply === "offline") throw new TypeError("offline");
    const text =
      typeof reply.body === "string" ? reply.body : JSON.stringify(reply.body);
    return new Response(text, { status: reply.status });
  });
});

const ENROLL = "/api/v1/enrollment/invitecode/enroll";

test("an invite enrollment sends the request of the device key and saves the session", async () => {
  replies[ENROLL] = [
    {
      status: 200,
      body: { jwt: "a.b.c", approvecode: "APPROVE1", callsign: "Otter1" },
    },
  ];
  expect(await enrollWithDeviceKey(invite)).toBe("/waiting-room");
  expect(requests[1]).toEqual({
    path: ENROLL,
    body: {
      invite_code: "INVITE01",
      callsign: "Otter1",
      csr: "CSR for Otter1",
    },
  });
  expect(sessionValue("token")).toBe("a.b.c");
  expect(sessionValue("approveCode")).toBe("APPROVE1");
  expect(sessionValue("pending")).toBeNull();
  expect(draftOrigin()).toBeNull();
});

test("a lost reply keeps the deployment, the key and the pending state", async () => {
  replies[ENROLL] = ["offline"];
  await expect(enrollWithDeviceKey(invite)).rejects.toMatchObject({
    kind: "uncertain",
  });
  expect(allDeployments().map((item) => item.id)).toEqual([ID]);
  // The pending state was saved before the request.
  expect(JSON.parse(device.state.sessions[ID]!)).toEqual({
    pending: "true",
    callsign: "Otter1",
  });
});

test("a 5xx reply to the enroll request is a lost reply", async () => {
  replies[ENROLL] = [{ status: 502, body: "" }];
  await expect(enrollWithDeviceKey(invite)).rejects.toMatchObject({
    kind: "uncertain",
  });
  expect(sessionValue("pending")).toBe("true");
});

test("a refused callsign keeps the entry for a new attempt", async () => {
  device.state.deployments.push({
    id: "other",
    origin: "https://other.example.org",
    name: "",
    color: 1,
  });
  replies[ENROLL] = [
    {
      status: 400,
      body: { detail: "Error. callsign/callsign already taken." },
    },
    { status: 200, body: { jwt: "a.b.c", approvecode: "APPROVE1" } },
  ];
  replies["/ca/public/root_ca.pem"].push({ status: 200, body: "ROOT" });
  await expect(enrollWithDeviceKey(invite)).rejects.toMatchObject({
    kind: "rejected",
    statusCode: 400,
  });
  expect(allDeployments().map((item) => item.id)).toEqual(["other", ID]);
  expect(sessionValue("pending")).toBeNull();
  expect(await enrollWithDeviceKey({ ...invite, callsign: "Otter2" })).toBe(
    "/waiting-room",
  );
  // The same entry, so the plugin keeps its key.
  expect(device.state.added).toBe(1);
  expect(requests.every((item) => item.path.startsWith("/"))).toBe(true);
});

test("going back after a refused callsign removes the entry", async () => {
  replies[ENROLL] = [{ status: 400, body: { detail: "callsign taken" } }];
  await expect(enrollWithDeviceKey(invite)).rejects.toMatchObject({
    kind: "rejected",
  });
  await cancelEnrollment();
  expect(allDeployments()).toEqual([]);
  expect(draftOrigin()).toBe(ORIGIN);
});

test("going back keeps an enrollment that the deployment has", async () => {
  replies[ENROLL] = [
    { status: 200, body: { jwt: "a.b.c", approvecode: "APPROVE1" } },
  ];
  await enrollWithDeviceKey(invite);
  setDraftOrigin(ORIGIN);
  await cancelEnrollment();
  expect(allDeployments().map((item) => item.id)).toEqual([ID]);
});

test("a failure before the enroll request removes a new deployment", async () => {
  device.state.failCsr = "HardwareUnavailable";
  await expect(enrollWithDeviceKey(invite)).rejects.toMatchObject({
    kind: "device",
    code: "HardwareUnavailable",
  });
  expect(device.state.deployments).toEqual([]);
  expect(requests.map((request) => request.path)).toEqual([
    "/ca/public/root_ca.pem",
  ]);
});

test("a refused software key sends nothing and leaves no deployment", async () => {
  device.state.keySecurity = "software";
  let asked = 0;
  const refuse = async () => (asked++, false);
  expect(
    await enrollWithDeviceKey({ ...invite, confirmSoftwareKey: refuse }),
  ).toBeUndefined();
  expect(asked).toBe(1);
  expect(requests.map((item) => item.path)).not.toContain(ENROLL);
  expect(device.state.deployments).toEqual([]);
});

test("a hardware key does not ask", async () => {
  replies[ENROLL] = [
    { status: 200, body: { jwt: "a.b.c", approvecode: "A1" } },
  ];
  const ask = vi.fn(async () => false);
  expect(
    await enrollWithDeviceKey({ ...invite, confirmSoftwareKey: ask }),
  ).toBe("/waiting-room");
  expect(ask).not.toHaveBeenCalled();
});

test("an unreachable deployment saves nothing", async () => {
  replies["/ca/public/root_ca.pem"] = ["offline"];
  await expect(enrollWithDeviceKey(invite)).rejects.toMatchObject({
    kind: "unreachable",
  });
  expect(device.state.deployments).toEqual([]);
});

test("a second press while a request is active starts no second request", async () => {
  replies[ENROLL] = [
    { status: 200, body: { jwt: "a.b.c", approvecode: "A1" } },
  ];
  const [first, second] = await Promise.all([
    enrollWithDeviceKey(invite),
    enrollWithDeviceKey(invite),
  ]);
  expect([first, second]).toEqual(["/waiting-room", undefined]);
  expect(requests.filter((request) => request.path === ENROLL)).toHaveLength(1);
});

test("an admin code enrollment keeps the exchange code until it has the token", async () => {
  const EXCHANGE = "/api/v1/token/code/exchange";
  replies[EXCHANGE] = [{ status: 200, body: { jwt: "admin.b.c" } }, "offline"];
  replies["/api/v1/firstuser/add-admin"] = [
    { status: 200, body: { admin_added: true, jwt_exchange_code: "NEXT0001" } },
  ];
  expect(
    await enrollWithDeviceKey({
      ...invite,
      code: "ADMIN001",
      codeType: "admin",
    }),
  ).toBe("/mtls-install");
  expect(requests[2].body).toEqual({
    callsign: "Otter1",
    csr: "CSR for Otter1",
  });
  expect(sessionValue("exchangeCode")).toBe("NEXT0001");
  expect(sessionValue("token")).toBeNull();
});

test("an invite continues an enrollment that is not complete", async () => {
  const replace = vi.fn();
  vi.stubGlobal("window", { location: { replace } });
  device.state.deployments = [{ id: ID, origin: ORIGIN, name: "", color: 1 }];
  await loadNativeState();
  setDraftOrigin(null);
  const other = "https://other.example.org";
  await openInvite({ origin: other, code: "INVITE02", guidesOff: true });
  expect(device.state.selected).toBeUndefined();
  expect(draftOrigin()).toBe(other);
  expect(replace).toHaveBeenLastCalledWith("/login?code=INVITE02&guides=off");

  await openInvite({ origin: ORIGIN, code: "INVITE01", guidesOff: false });
  expect(device.state.selected).toBe(ID);
  expect(draftOrigin()).toBeNull();
  expect(replace).toHaveBeenLastCalledWith("/");
});

test("an invite for an enrolled deployment adds one more identity", async () => {
  const replace = vi.fn();
  vi.stubGlobal("window", { location: { replace } });
  replies[ENROLL] = [
    { status: 200, body: { jwt: "a.b.c", approvecode: "A1" } },
    { status: 200, body: { jwt: "d.e.f", approvecode: "A2" } },
  ];
  replies["/ca/public/root_ca.pem"].push({ status: 200, body: "ROOT" });
  await enrollWithDeviceKey(invite);
  device.state.phase = "ready";
  await loadNativeState();

  await openInvite({ origin: ORIGIN, code: "INVITE01", guidesOff: false });
  expect(device.state.selected).toBeUndefined();
  expect(draftOrigin()).toBe(ORIGIN);
  expect(replace).toHaveBeenLastCalledWith("/login?code=INVITE01");
  await loadNativeState();

  device.state.phase = "csrReady";
  await enrollWithDeviceKey({ ...invite, callsign: "Otter2" });
  expect(allDeployments().map((item) => item.origin)).toEqual([ORIGIN, ORIGIN]);
  expect(JSON.parse(device.state.sessions["id-2"]!).callsign).toBe("Otter2");
  expect(JSON.parse(device.state.sessions[ID]!).callsign).toBe("Otter1");
});

test("the approval poll stops only when the deployment refuses the token", () => {
  expect([401, 403].map(pollMustStop)).toEqual([true, true]);
  expect([undefined, 404, 500, 502].map(pollMustStop)).toEqual([
    false,
    false,
    false,
    false,
  ]);
});

test("adopting a security key slot gives the entry the CA files of its deployment", async () => {
  replies["/ca/public/intermediate_ca.pem"] = [{ status: 200, body: "INTER" }];
  expect(await adoptSecurityKey("join.example.org", "8a")).toBe(ID);
  expect(device.state.adopted).toEqual([
    { id: ID, slot: "8a", rootPem: "ROOT", intermediatesPem: "INTER" },
  ]);
  expect(allDeployments().map((item) => item.origin)).toEqual([ORIGIN]);
  expect(sessionValue("callsign")).toBe("Otter1");
});

test("a slot of another deployment leaves no entry", async () => {
  replies["/ca/public/intermediate_ca.pem"] = [{ status: 200, body: "INTER" }];
  device.state.failAdopt = "InvalidCertificate";
  await expect(
    adoptSecurityKey("join.example.org", "8a"),
  ).rejects.toMatchObject({ code: "InvalidCertificate" });
  expect(allDeployments()).toEqual([]);
});
