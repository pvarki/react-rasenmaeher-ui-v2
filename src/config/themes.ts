import THEME_CONFIG from "virtual-theme-config";
import type { CompleteTheme } from "@/types/theme";

let cachedCompleteTheme: CompleteTheme | null = null;

// App mode replaces the build-time theme with the theme of the deployment.
let activeConfig = THEME_CONFIG;

export function setThemeConfig(config: typeof THEME_CONFIG) {
  activeConfig = config;
  cachedCompleteTheme = null;
}

export function getThemeSync(): CompleteTheme {
  if (cachedCompleteTheme) {
    return cachedCompleteTheme;
  }

  const primaryColor = activeConfig.variables["primary"] || "#cc66bb";
  const accentColor = activeConfig.variables["accent"] || "#882255";
  const backgroundColor = activeConfig.variables["background"] || "#1a1a1a";

  const baseUrl = activeConfig.baseUrl;
  const assets = {
    logoUrl:
      (activeConfig.metadata.logo_url as string) ||
      `${baseUrl}/assets/logo.png`,
    shortcutIconUrl:
      (activeConfig.metadata.icon_192 as string) ||
      `${baseUrl}/icons/icon-192x192.png`,
    appleIconUrl:
      (activeConfig.metadata.icon_512 as string) ||
      `${baseUrl}/icons/icon-512x512.png`,
    faviconUrl:
      (activeConfig.metadata.favicon_url as string) ||
      `${baseUrl}/assets/favicon.ico`,
    icon192Url:
      (activeConfig.metadata.icon_192 as string) ||
      `${baseUrl}/icons/icon-192x192.png`,
    icon512Url:
      (activeConfig.metadata.icon_512 as string) ||
      `${baseUrl}/icons/icon-512x512.png`,
    ASSETS_DIR:
      (activeConfig.metadata.ASSETS_DIR as string) || `${baseUrl}/assets/`,
  };

  const completeTheme: CompleteTheme = {
    id: activeConfig.id,
    name: activeConfig.name,
    subName: activeConfig.short_name || activeConfig.description,
    primaryColor,
    accentColor,
    backgroundColor,
    assets,
    metadata: activeConfig.metadata,
    variables: activeConfig.variables,
    localization: activeConfig.localization,
  };

  cachedCompleteTheme = completeTheme;
  return completeTheme;
}

export function getTheme(): CompleteTheme {
  return getThemeSync();
}

export function applyThemeVariables() {
  const root = document.documentElement;
  const variables = getTheme().variables;
  Object.entries(variables).forEach(([key, value]) => {
    root.style.setProperty(`--${key}`, value as string);
  });
}

let runtimeLocalization: Record<string, unknown> = {};

export function setRuntimeLocalization(localization: Record<string, unknown>) {
  runtimeLocalization = localization;
}

export function getRuntimeLocalization() {
  return runtimeLocalization;
}

export const themes: Record<string, typeof THEME_CONFIG> = {
  default: THEME_CONFIG,
};
