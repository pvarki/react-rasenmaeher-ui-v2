import { registerPlugin } from "@capacitor/core";
import type {
  DeploymentBrowserPlugin,
  DeviceIdentityPlugin,
  PrivacyCoverPlugin,
} from "./definitions";

export * from "./definitions";

// No web implementation: Capacitor rejects each call in a browser. The Tauri
// shell names the platform "desktop" and loads ./desktop.
export const DeviceIdentity = registerPlugin<DeviceIdentityPlugin>(
  "DeviceIdentity",
  {
    desktop: () =>
      import("./desktop").then((m) => new m.DeviceIdentityDesktop()),
  },
);
export const DeploymentBrowser = registerPlugin<DeploymentBrowserPlugin>(
  "DeploymentBrowser",
  {
    desktop: () =>
      import("./desktop").then((m) => new m.DeploymentBrowserDesktop()),
  },
);
export const PrivacyCover = registerPlugin<PrivacyCoverPlugin>("PrivacyCover", {
  desktop: () => import("./desktop").then((m) => new m.PrivacyCoverDesktop()),
});
