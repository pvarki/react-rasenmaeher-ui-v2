import { WebPlugin } from "@capacitor/core";
import { invoke } from "@tauri-apps/api/core";
import type {
  DeploymentBrowserPlugin,
  DeviceIdentityPlugin,
  PrivacyCoverPlugin,
} from "./definitions";

// The Tauri shell names the platform "desktop". Its commands reject with
// `{ code, message }`, the same codes as the Android and iOS plugins.

interface DesktopError {
  code?: string;
  message?: string;
}

async function call<T>(command: string, args?: object): Promise<T> {
  try {
    return await invoke<T>(command, args as Record<string, unknown>);
  } catch (raw) {
    const error = (raw ?? {}) as DesktopError;
    throw Object.assign(new Error(error.message ?? String(raw)), {
      code: error.code ?? "NativeFailure",
    });
  }
}

export class DeviceIdentityDesktop
  extends WebPlugin
  implements DeviceIdentityPlugin
{
  parseInvite(options: { deployment: string; code: string }) {
    return call<{ origin: string; code: string; guidesOff: boolean }>(
      "parse_invite",
      options,
    );
  }
  listDeployments() {
    return call<Awaited<ReturnType<DeviceIdentityPlugin["listDeployments"]>>>(
      "list_deployments",
    );
  }
  addDeployment(options: { origin: string }) {
    return call<Awaited<ReturnType<DeviceIdentityPlugin["addDeployment"]>>>(
      "add_deployment",
      options,
    );
  }
  renameDeployment(options: { id: string; name: string }) {
    return call<void>("rename_deployment", options);
  }
  selectDeployment(options: { id?: string }) {
    return call<void>("select_deployment", { id: options.id ?? null });
  }
  removeDeployment(options: { id: string }) {
    return call<void>("remove_deployment", options);
  }
  prepareCsr(options: { id: string; commonName: string; rootPem: string }) {
    return call<Awaited<ReturnType<DeviceIdentityPlugin["prepareCsr"]>>>(
      "prepare_csr",
      options,
    );
  }
  installChain(options: { id: string; chainPem: string }) {
    return call<Awaited<ReturnType<DeviceIdentityPlugin["installChain"]>>>(
      "install_chain",
      options,
    );
  }
  status(options: { id: string }) {
    return call<Awaited<ReturnType<DeviceIdentityPlugin["status"]>>>(
      "status",
      options,
    );
  }
  getSession(options: { id: string }) {
    return call<{ value?: string }>("get_session", options);
  }
  setSession(options: { id: string; value?: string }) {
    return call<void>("set_session", {
      id: options.id,
      value: options.value ?? null,
    });
  }
}

const notYet = () =>
  Promise.reject(
    Object.assign(new Error("The desktop app cannot open deployments yet."), {
      code: "NativeFailure",
    }),
  );

/** Phase 2 adds the deployment web view. */
export class DeploymentBrowserDesktop extends WebPlugin {
  open = notYet;
  close = () => Promise.resolve();
  parseSignInLink = notYet;
  signIn = notYet;
}

/** A desktop window has no app switcher preview to cover. */
export class PrivacyCoverDesktop
  extends WebPlugin
  implements PrivacyCoverPlugin
{
  async setColor() {}
}

export const deploymentBrowser =
  new DeploymentBrowserDesktop() as unknown as DeploymentBrowserPlugin;
