import type { PluginListenerHandle } from "@capacitor/core";

export interface Deployment {
  id: string;
  /** The https origin from the invite. */
  origin: string;
  /** Empty until the web UI sets it. */
  name: string;
  /** 0xRRGGBB. The plugin sets it. */
  color: number;
}

export type KeySecurity =
  "secureEnclave" | "strongBox" | "securityKey" | "tee" | "software";

export interface IdentityStatus {
  phase: "none" | "csrReady" | "ready";
  commonName?: string;
  algorithm?: "rsa4096" | "ecdsaP384" | "rsa2048";
  /** The protection that the platform reports. */
  keySecurity?: KeySecurity;
  /** Epoch milliseconds. Set when the phase is "ready". */
  notAfter?: number;
  /** Desktop, Android and iOS only: the security key that holds the device key is not plugged in. */
  keyMissing?: boolean;
  /** Desktop, Android and iOS only: the key came with its certificate from another device. Removing the entry keeps the key. */
  adopted?: boolean;
}

/**
 * A failed call rejects with one of these values in `code`:
 * InvalidInvite, InvalidCommonName, HardwareUnavailable, KeyUnavailable,
 * InvalidCertificate, NativeFailure, Busy, ActiveEnrollment,
 * StorageUnavailable, InvalidSignInLink, UnknownDeployment, WebViewTooOld,
 * InvalidUrl, IdentityFailed, Closed.
 */
export interface SecurityKeySlot {
  /** The PIV slot, "82" to "95". */
  slot: string;
  /** A deployment on this device uses the key, also before approval and after expiry. */
  inUse: boolean;
  /** The id of the deployment on this device that uses the key. */
  deployment?: string;
  /** From the certificate in the slot, if the app wrote one. */
  callsign?: string;
  issuer?: string;
  expired?: boolean;
}

export interface SecurityKey {
  present: boolean;
  slots: SecurityKeySlot[];
  /** Windows only: a YubiKey is plugged in, but its Yubico software is missing. */
  setupNeeded?: boolean;
}

export interface DeviceIdentityPlugin {
  /** A link in either field, or a URL and a code. */
  parseInvite(options: {
    deployment: string;
    code: string;
  }): Promise<{ origin: string; code: string; guidesOff: boolean }>;

  listDeployments(): Promise<{ deployments: Deployment[]; selected?: string }>;
  /**
   * Add an entry and select it. One deployment can have several entries, for
   * example an administrator and a user.
   */
  addDeployment(options: { origin: string }): Promise<Deployment>;
  renameDeployment(options: { id: string; name: string }): Promise<void>;
  selectDeployment(options: { id?: string }): Promise<void>;
  /** Remove the key, the saved state and the website data. */
  removeDeployment(options: { id: string }): Promise<void>;

  /**
   * Same id and common name: return the saved CSR and keep the key.
   * New common name: keep the key and make a new CSR.
   * Phase "ready": reject. Remove the deployment first.
   */
  prepareCsr(options: {
    id: string;
    commonName: string;
    rootPem: string;
  }): Promise<IdentityStatus & { csrPem: string }>;

  /** Check the chain against the saved root and the saved public key. */
  installChain(options: {
    id: string;
    chainPem: string;
  }): Promise<IdentityStatus>;

  status(options: { id: string }): Promise<IdentityStatus>;

  /** Desktop, Android and iOS only: the plugged-in security key and its retired slots in use. */
  securityKey(): Promise<SecurityKey>;

  /** iOS only. Read or change the device setting without scanning for tokens. */
  securityKeySetting(options?: {
    enabled: boolean;
  }): Promise<{ enabled: boolean }>;

  /**
   * Windows only: install the Yubico software that the plugged-in YubiKey
   * needs. Windows asks the user for administrator rights once.
   */
  installSecurityKeySupport(): Promise<void>;

  /**
   * Desktop, Android and iOS only: clear a retired slot that no deployment on this device uses.
   * A security key before firmware 5.7 gets a new key over the old one.
   */
  clearSecurityKeySlot(options: { slot: string }): Promise<void>;

  /**
   * Desktop, Android and iOS only: give an entry the key and the certificate in a slot that
   * another device enrolled. The certificate must lead to the root of the
   * entry's deployment. Removing the entry leaves the key on the security key.
   */
  adoptSecurityKeySlot(options: {
    id: string;
    slot: string;
    intermediatesPem: string;
    rootPem: string;
  }): Promise<IdentityStatus>;

  /** One protected text value for each deployment. The web UI owns the format. */
  getSession(options: { id: string }): Promise<{ value?: string }>;
  setSession(options: { id: string; value?: string }): Promise<void>;
}

/**
 * "deployments": the user selected the bar or went back from the first page.
 * "keyRemoved": the user removed the security key that holds the device key.
 */
export type BrowserCloseReason = "deployments" | "signInEnd" | "keyRemoved";

export interface DeploymentBrowserPlugin {
  /**
   * The URL must be inside the deployment domain.
   * With a probe, load the probe URL first and compare the JSON reply.
   * The call resolves when the first deployment page is visible. It rejects
   * with IdentityFailed when the probe reply does not match, and with
   * KeyUnavailable when the device key or the certificate is not usable.
   * It rejects with Closed when the browser closes before that page.
   */
  open(options: {
    id: string;
    url: string;
    probe?: { url: string; expect: Record<string, string> };
    /** The name of the bar action for a screen reader. */
    barLabel?: string;
  }): Promise<void>;
  /** Close the browser. This sends no "closed" event. */
  close(): Promise<void>;

  /** Check a handoff link. Return the entries of the deployment that it belongs to. */
  parseSignInLink(options: {
    link: string;
  }): Promise<{ ids: string[]; host: string }>;
  /**
   * Call only after the user confirms and selects the entry. The plugin parses
   * the link again and checks that the entry belongs to its deployment.
   */
  signIn(options: {
    link: string;
    id: string;
    barLabel?: string;
  }): Promise<void>;

  addListener(
    eventName: "closed",
    listener: (event: { id: string; reason: BrowserCloseReason }) => void,
  ): Promise<PluginListenerHandle>;

  /**
   * Desktop only: the app received an `odenroll://auth` link. The listener also
   * gets a link that started the app. Android and iOS send these links with the
   * `appUrlOpen` event of `@capacitor/app`.
   */
  addListener(
    eventName: "signInLink",
    listener: (event: { link: string }) => void,
  ): Promise<PluginListenerHandle>;
}

export interface PrivacyCoverPlugin {
  /**
   * Colour of the app switcher preview, 0xRRGGBB. No FLAG_SECURE. The desktop
   * app paints the title bar of the main window with the colour of the
   * selected deployment, or with the Windows theme colours.
   */
  setColor(options: { color: number }): Promise<void>;
}
