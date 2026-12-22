import type React from "react";
import {
  loadRemote,
  registerRemotes,
} from "@module-federation/enhanced/runtime";
import { RemoteComponentFallback } from "./RemoteComponentFallback";

export interface RemoteComponentProps {
  data?: unknown;
  shortname?: string;
  onNavigate?: (options: { to: string }) => void;
  [key: string]: unknown;
}

type RemoteModule = { default: React.ComponentType<RemoteComponentProps> };

export async function loadRemoteComponent(
  shortname: string,
  entry: string,
): Promise<RemoteModule> {
  const name = `${shortname}-integration`;
  const fallback = { default: RemoteComponentFallback };
  try {
    registerRemotes([{ name, type: "module", entry }]);
    const remote = await loadRemote<RemoteModule>(`${name}/remote-ui`);
    return remote?.default ? remote : fallback;
  } catch {
    return fallback;
  }
}
