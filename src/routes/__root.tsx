"use client";

import {
  createRootRoute,
  Navigate,
  Outlet,
  useLocation,
  useNavigate,
} from "@tanstack/react-router";
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { useUserType } from "@/hooks/auth/useUserType";
import { withGuidePreference } from "@/hooks/useGuidePreferences";
import { MtlsInfoModal } from "@/components/MtlsInfoModal";
import { useTranslation } from "react-i18next";
import { Sidebar } from "@/components/Sidebar";
import { Footer } from "@/components/Footer";
import { Header } from "@/components/Header";
import { useIsMobile } from "@/hooks/use-mobile";
import { useIsTablet } from "@/hooks/use-tablet";
import { APP_ROUTES, startRoute } from "@/lib/appStart";
import { isNative } from "@/lib/native";
import { NO_LOGIN_PATHS } from "@/lib/authPaths";
import { sessionValue } from "@/lib/session";
import { waitingForApproval } from "@/lib/tokenRefresh";

export const Route = createRootRoute({
  component: RootLayoutWrapper,
});

function RootLayoutWrapper() {
  return <RootLayout />;
}

function RootLayout() {
  const location = useLocation();
  const navigate = useNavigate();
  const [sidebarOpen, setSidebarOpen] = useState(() => {
    const saved = localStorage.getItem("sidebar-open");
    if (saved !== null) return saved === "true";
    return window.innerWidth >= 768;
  });
  const [mtlsModalOpen, setMtlsModalOpen] = useState(false);
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const isTablet = useIsTablet();

  const { userType, isLoading: userTypeLoading, isValidUser } = useUserType();

  const toggleSidebar = (open: boolean) => {
    setSidebarOpen(open);
    if (!isMobile && !isTablet) {
      localStorage.setItem("sidebar-open", String(open));
    }
  };

  useEffect(() => {
    const host = window.location.host;
    const isMtlsDomain = host.startsWith("mtls.");

    if (
      !userTypeLoading &&
      isValidUser &&
      !isMtlsDomain &&
      location.pathname === "/"
    ) {
      const certDownloaded = sessionValue("cert_downloaded") === "true";

      if (!certDownloaded) {
        navigate({ to: "/mtls-install" });
        return;
      }

      const mtlsHost = `mtls.${host}`;
      // mtls.* is a separate origin with its own localStorage, so carry the
      // guide choice across rather than losing it on the hop.
      window.location.href = withGuidePreference(
        `${window.location.protocol}//${mtlsHost}/`,
      );
      return;
    }
  }, [userTypeLoading, isValidUser, location.pathname, navigate]);

  useEffect(() => {
    if (isMobile || isTablet) {
      setSidebarOpen(false);
    }
  }, [location.pathname, isMobile, isTablet]);

  // /approve-user has no app frame, but it needs an admin login.
  const isAuthPage =
    NO_LOGIN_PATHS.includes(location.pathname) ||
    location.pathname === "/approve-user";

  const isProductPage = location.pathname.startsWith("/product/");

  useEffect(() => {
    if (!userTypeLoading && isValidUser) {
      const adminPaths = [
        "/approve-users",
        "/manage-users",
        "/add-users",
        "/admin-tools",
      ];
      const isAdminPath = adminPaths.some((path) =>
        location.pathname.startsWith(path),
      );

      if (isAdminPath && userType !== "admin") {
        toast.error(t("common.forbiddenAdminAccess"));
        navigate({ to: "/" });
      }
    }
  }, [userType, userTypeLoading, isValidUser, location.pathname, navigate, t]);

  // A browser that was closed while it waited for approval continues there,
  // on any path. App mode: the start routing does this.
  if (
    !isNative &&
    location.pathname !== "/waiting-room" &&
    waitingForApproval()
  ) {
    return <Navigate to="/waiting-room" replace />;
  }

  // App mode: the bundle shows the enrollment routes only. The deployment
  // serves each other page in the deployment browser.
  if (isNative) {
    return APP_ROUTES.includes(location.pathname) ? (
      <Outlet />
    ) : (
      <Navigate to={startRoute()} replace />
    );
  }

  if (isAuthPage) {
    return <Outlet />;
  }

  if (userTypeLoading) {
    return (
      <div className="min-h-screen flex items-center justify-center bg-background">
        <div className="text-center space-y-4">
          <div className="w-12 h-12 border-4 border-primary border-t-transparent rounded-full animate-spin mx-auto" />
          <p className="text-muted-foreground">{t("common.authenticating")}</p>
        </div>
      </div>
    );
  }

  if (!isValidUser) {
    navigate({ to: "/login" });
    return null;
  }

  return (
    <div className="h-dvh flex flex-col bg-background text-foreground">
      <Header
        sidebarOpen={sidebarOpen}
        onToggleSidebar={() => toggleSidebar(!sidebarOpen)}
      />

      <div className="flex flex-1 min-h-0 overflow-hidden relative">
        {isMobile && sidebarOpen && (
          <div
            className="absolute inset-0 bg-black/50 z-40"
            onClick={() => toggleSidebar(false)}
          />
        )}

        <Sidebar
          isOpen={sidebarOpen}
          onClose={() => toggleSidebar(false)}
          isMobile={isMobile}
        />

        <div className="flex-1 flex flex-col min-w-0 overflow-hidden">
          <main className="flex-1 overflow-y-auto flex flex-col">
            <div
              className={`flex-1 ${isProductPage ? "p-2 md:p-4" : "p-4 md:p-8"}`}
            >
              <Outlet />
            </div>
            {!isProductPage && (
              <Footer onMtlsInfoClick={() => setMtlsModalOpen(true)} />
            )}
          </main>
        </div>
      </div>

      <MtlsInfoModal open={mtlsModalOpen} onOpenChange={setMtlsModalOpen} />
    </div>
  );
}
