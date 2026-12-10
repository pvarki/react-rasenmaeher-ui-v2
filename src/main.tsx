import React from "react";
import ReactDOM from "react-dom/client";
import App from "./app";
import "./index.css";
import { Toaster } from "sonner";
import { QueryClient, QueryClientProvider } from "react-query";
import "@/config/i18n";
import { I18nextProvider } from "react-i18next";
import i18n from "@/config/i18n";
import {
  loadCompleteTheme,
  applyThemeVariables,
  getActiveThemeName,
} from "@/config/asset-loader";
import { setRuntimeLocalization } from "@/config/localization";
import { UserTypeFetcher } from "./hooks/auth/userTypeFetcher";
import { BrowserGuard } from "@/components/BrowserGuard";
import { isNative } from "@/lib/native";
import { applyGuidePreferenceFromUrl } from "@/hooks/useGuidePreferences";
import { startApp } from "@/lib/appStart";
import { loadDeploymentTheme } from "@/lib/appTheme";
import { getTheme } from "@/config/themes";
import { SignInHandoff } from "@/components/SignInHandoff";
import { startTokenRefresh } from "@/lib/tokenRefresh";

const initializeApp = async () => {
  // App mode: the saved deployment decides the API address and the first route.
  if (isNative) await startApp();
  // App mode: enrollments of other deployments can wait for approval while
  // this one is open. The browser refreshes in the waiting room only.
  if (isNative) startTokenRefresh();

  // Before anything renders, and on every origin: the invite link carries the
  // choice from the base domain to the mtls host, which is a separate origin with its own localStorage.
  applyGuidePreferenceFromUrl();

  if (isNative) await loadDeploymentTheme();

  const themeName = getActiveThemeName();
  const theme = isNative ? getTheme() : await loadCompleteTheme(themeName);

  applyThemeVariables(theme.variables);

  // Apply theme localization overrides
  const currentLang = localStorage.getItem("language") || "en";
  const themeLocalization = theme.localization?.[currentLang];
  if (themeLocalization) {
    setRuntimeLocalization(themeLocalization);
  }

  const favicon = document.querySelector('link[rel="icon"]') as HTMLLinkElement;
  const faviconUrl =
    theme.assets?.faviconUrl || `${theme.metadata.favicon_url || "/icon.svg"}`;
  if (favicon) {
    favicon.href = faviconUrl;
  }

  // Manifest is now served statically via Vite plugin
  if (!isNative) {
    const manifestLink = document.createElement("link");
    manifestLink.rel = "manifest";
    manifestLink.href = "/manifest.json";
    document.head.appendChild(manifestLink);
  }

  if (!isNative && "serviceWorker" in navigator) {
    try {
      await navigator.serviceWorker.register("/sw.js");
    } catch {
      console.debug("Service worker registration not available");
    }
  }

  const queryClient = new QueryClient();

  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <I18nextProvider i18n={i18n}>
        <QueryClientProvider client={queryClient}>
          <BrowserGuard>
            <UserTypeFetcher>
              <App />
              {isNative && <SignInHandoff />}
              <Toaster position="top-center" richColors />
            </UserTypeFetcher>
          </BrowserGuard>
        </QueryClientProvider>
      </I18nextProvider>
    </React.StrictMode>,
  );
};

// A start failure, such as unreadable native state, shows its message instead of a blank page.
const showStartError = (error: unknown) => {
  console.error("Failed to initialize app:", error);
  const root = document.getElementById("root") as HTMLElement;
  const alert = document.createElement("div");
  alert.setAttribute("role", "alert");
  alert.style.padding = "2rem";
  const title = document.createElement("h1");
  title.textContent = i18n.t("error.default.title");
  const message = document.createElement("p");
  message.textContent = error instanceof Error ? error.message : String(error);
  alert.append(title, message);
  root.replaceChildren(alert);
};

// Ensure DOM is ready before initializing
if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", () => {
    initializeApp().catch(showStartError);
  });
} else {
  initializeApp().catch(showStartError);
}
