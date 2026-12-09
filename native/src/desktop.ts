import {
  WebPlugin,
  type ListenerCallback,
  type PluginListenerHandle,
} from "@capacitor/core";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  BrowserCloseReason,
  DeploymentBrowserPlugin,
  DeviceIdentityPlugin,
  IdentityStatus,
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
  securityKey() {
    return call<Awaited<ReturnType<DeviceIdentityPlugin["securityKey"]>>>(
      "security_key",
    );
  }
  async installSecurityKeySupport() {
    await call("install_security_key_support");
  }
  async clearSecurityKeySlot(options: { slot: string }) {
    await call("clear_security_key_slot", options);
  }
  adoptSecurityKeySlot(options: {
    id: string;
    slot: string;
    intermediatesPem: string;
    rootPem: string;
  }) {
    return call<IdentityStatus>("adopt_security_key_slot", options);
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

/**
 * Deployment pages open in a second window with the client certificate. The
 * main window is hidden while it is open.
 */
export class DeploymentBrowserDesktop
  extends WebPlugin
  implements Omit<DeploymentBrowserPlugin, "addListener">
{
  constructor() {
    super();
    void listen<{ id: string; reason: BrowserCloseReason }>(
      "deployment-browser-closed",
      (event) => this.notifyListeners("closed", event.payload),
    );
    void listen("sign-in-link", () => void this.deliverLinks());
  }

  private pending: string[] = [];

  async addListener(
    eventName: string,
    listener: ListenerCallback,
  ): Promise<PluginListenerHandle> {
    const handle = await super.addListener(eventName, listener);
    // A link can arrive before the web UI listens, such as a link that started the app.
    if (eventName === "signInLink") void this.deliverLinks();
    return handle;
  }

  /**
   * Keep links until a listener exists. React can add a listener and remove it
   * again at once, so the delivery waits for the listeners to settle.
   */
  private async deliverLinks() {
    this.pending.push(...(await call<string[]>("take_sign_in_links")));
    await new Promise((resolve) => setTimeout(resolve, 100));
    if (!this.hasListeners("signInLink")) return;
    const links = this.pending.splice(0);
    for (const link of links) this.notifyListeners("signInLink", { link });
  }

  open(options: {
    id: string;
    url: string;
    probe?: { url: string; expect: Record<string, string> };
    barLabel?: string;
  }) {
    return call<void>("browser_open", {
      id: options.id,
      url: options.url,
      probe: options.probe ?? null,
      barLabel: options.barLabel ?? null,
    });
  }
  close() {
    return call<void>("browser_close");
  }
  parseSignInLink(options: { link: string }) {
    return call<{ ids: string[]; host: string }>(
      "browser_parse_sign_in_link",
      options,
    );
  }
  signIn(options: { link: string; id: string; barLabel?: string }) {
    return call<void>("browser_sign_in", {
      link: options.link,
      id: options.id,
      barLabel: options.barLabel ?? null,
    });
  }
}

/** A desktop window has no app switcher preview to cover. */
export class PrivacyCoverDesktop
  extends WebPlugin
  implements PrivacyCoverPlugin
{
  // The app reads the selected deployment itself. With no selection, the
  // title bar has the colours of the Windows theme.
  async setColor() {
    await call("set_window_color");
  }
}
