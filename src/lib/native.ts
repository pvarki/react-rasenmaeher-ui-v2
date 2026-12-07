import { Capacitor } from "@capacitor/core";
import {
  DeviceIdentity,
  type Deployment,
  type IdentityStatus,
} from "@opendefence/native";

/**
 * True inside the Capacitor app (app mode). Keep the mode check in this
 * module: do not read the user agent or `window.Capacitor` in other files.
 */
export const isNative = Capacitor.isNativePlatform();

let deployments: Deployment[] = [];
let selected: Deployment | undefined;
let identity: IdentityStatus = { phase: "none" };

/** Read the deployment list and the identity of the selected deployment. */
export async function loadNativeState(): Promise<void> {
  if (!isNative) return;
  const list = await DeviceIdentity.listDeployments();
  deployments = list.deployments;
  selected = deployments.find((item) => item.id === list.selected);
  identity = selected
    ? await DeviceIdentity.status({ id: selected.id })
    : { phase: "none" };
}

export function allDeployments(): Deployment[] {
  return deployments;
}

/** The saved deployment that the user selected. Always undefined in browser mode. */
export function selectedDeployment(): Deployment | undefined {
  return selected;
}

export function identityStatus(): IdentityStatus {
  return identity;
}

const DRAFT_KEY = "native_join_origin";

/**
 * The origin of an invite whose deployment is not saved yet. Web storage is
 * enough here: if the system deletes it, the user starts again at /join.
 */
export function draftOrigin(): string | null {
  try {
    return sessionStorage.getItem(DRAFT_KEY);
  } catch {
    return null;
  }
}

export function setDraftOrigin(origin: string | null): void {
  try {
    if (origin) sessionStorage.setItem(DRAFT_KEY, origin);
    else sessionStorage.removeItem(DRAFT_KEY);
  } catch {
    // The join form asks for the deployment again.
  }
}

/** The origin that the bundle talks to. Always undefined in browser mode. */
export function deploymentOrigin(): string | undefined {
  return selected?.origin ?? (isNative ? draftOrigin() : null) ?? undefined;
}

/** The name of a deployment, or its host before the app reads the name. */
export function deploymentLabel(deployment: Deployment): string {
  return deployment.name || new URL(deployment.origin).host;
}

/**
 * Load a bundle route again from the start. The session, the API address and
 * the query cache belong to one deployment, so a new selection starts clean.
 */
export function restartAt(path: string): void {
  window.location.replace(path);
}
