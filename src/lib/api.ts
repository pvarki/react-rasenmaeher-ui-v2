import { deploymentOrigin } from "./native";

/**
 * The address of an API path. Browser mode: the path, on the current origin.
 * App mode: the path on the origin of the deployment.
 */
export function apiUrl(path: string): string {
  const origin = deploymentOrigin();
  return origin ? `${origin}${path}` : path;
}
