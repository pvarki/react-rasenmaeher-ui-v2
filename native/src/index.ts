import { registerPlugin } from "@capacitor/core";
import type {
  DeploymentBrowserPlugin,
  DeviceIdentityPlugin,
  PrivacyCoverPlugin,
} from "./definitions";

export * from "./definitions";

/**
 * Load an implementation once. Capacitor starts a new load for each call that
 * comes before the first load ends, so each of these calls got its own copy.
 */
function once<T>(load: () => Promise<T>): () => Promise<T> {
  let loaded: Promise<T> | undefined;
  return () => (loaded ??= load());
}

// No web implementation: Capacitor rejects each call in a browser. The Tauri
// shell names the platform "desktop" and loads ./desktop.
export const DeviceIdentity = registerPlugin<DeviceIdentityPlugin>(
  "DeviceIdentity",
  {
    desktop: once(() =>
      import("./desktop").then((m) => new m.DeviceIdentityDesktop()),
    ),
  },
);
export const DeploymentBrowser = registerPlugin<DeploymentBrowserPlugin>(
  "DeploymentBrowser",
  {
    desktop: once(() =>
      import("./desktop").then((m) => new m.DeploymentBrowserDesktop()),
    ),
  },
);
export const PrivacyCover = registerPlugin<PrivacyCoverPlugin>("PrivacyCover", {
  desktop: once(() =>
    import("./desktop").then((m) => new m.PrivacyCoverDesktop()),
  ),
});
