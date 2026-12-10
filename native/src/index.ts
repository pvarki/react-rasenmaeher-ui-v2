import { registerPlugin } from "@capacitor/core";
import type {
  DeploymentBrowserPlugin,
  DeviceIdentityPlugin,
  PrivacyCoverPlugin,
} from "./definitions";

export * from "./definitions";

// No web implementation: Capacitor rejects each call in a browser.
export const DeviceIdentity =
  registerPlugin<DeviceIdentityPlugin>("DeviceIdentity");
export const DeploymentBrowser =
  registerPlugin<DeploymentBrowserPlugin>("DeploymentBrowser");
export const PrivacyCover = registerPlugin<PrivacyCoverPlugin>("PrivacyCover");
