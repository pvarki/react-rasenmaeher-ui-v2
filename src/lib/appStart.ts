import { PrivacyCover } from "@opendefence/native";
import {
  allDeployments,
  draftOrigin,
  identityStatus,
  loadNativeState,
  selectedDeployment,
} from "./native";
import { loadSession, sessionValue } from "./session";

/** The routes that the bundle shows. The deployment serves each other page. */
export const APP_ROUTES = [
  "/join",
  "/login",
  "/callsign-setup",
  "/waiting-room",
  "/mtls-install",
  "/deployments",
];

/** The colour of the app switcher preview when no deployment is selected. */
const NEUTRAL_COLOR = 0x1a1a1a;

/** The route for the state of the selected deployment. */
export function startRoute(): string {
  if (!selectedDeployment()) {
    if (draftOrigin()) return "/login";
    return allDeployments().length ? "/deployments" : "/join";
  }
  if (identityStatus().phase === "ready") return "/deployments";
  if (sessionValue("token")) {
    return sessionValue("approveCode") ? "/waiting-room" : "/mtls-install";
  }
  if (sessionValue("exchangeCode")) return "/mtls-install";
  // The reply to the enroll request is lost. The deployment list tells the
  // user what to do.
  if (sessionValue("pending")) return "/deployments";
  return "/login";
}

export function showSelectedColor(): void {
  void PrivacyCover.setColor({
    color: selectedDeployment()?.color ?? NEUTRAL_COLOR,
  });
}

/** App mode: read the saved state and select the first route. Call it before the router starts. */
export async function startApp(): Promise<void> {
  await loadNativeState();
  await loadSession();
  showSelectedColor();
  if (!APP_ROUTES.includes(window.location.pathname)) {
    window.history.replaceState(null, "", startRoute());
  }
}
