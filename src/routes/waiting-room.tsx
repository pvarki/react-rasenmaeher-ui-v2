"use client";

import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { useOwnEnrollmentStatus } from "@/hooks/api/useOwnEnrollmentStatus";
import useHealthCheck from "@/hooks/helpers/useHealthcheck";
import { CompactHeader } from "@/components/CompactHeader";
import { ApprovalHandoff } from "@/components/waiting-room/ApprovalHandoff";
import { ApprovalStatus } from "@/components/waiting-room/ApprovalStatus";
import { Button } from "@/components/ui/button";
import { apiUrl } from "@/lib/api";
import { pollMustStop } from "@/lib/enrollment";
import { isNative } from "@/lib/native";
import { saveSession, sessionValue } from "@/lib/session";

export const Route = createFileRoute("/waiting-room")({
  component: WaitingRoomPage,
});

function WaitingRoomPage() {
  const navigate = useNavigate();
  const { t } = useTranslation();
  const { deployment } = useHealthCheck();

  const callsign = sessionValue("callsign") ?? undefined;
  // Read once: approval removes the stored code before the page changes.
  const [approveCode] = useState(
    () => sessionValue("approveCode") ?? undefined,
  );

  // The base domain asks for no certificate. Its page offers the app or the mTLS host.
  const approvalUrl = new URL(
    apiUrl(
      `/approve-user?callsign=${callsign ?? ""}&approvalcode=${approveCode ?? ""}`,
    ),
    window.location.href,
  ).href;

  useEffect(() => {
    if (!approveCode || !callsign) {
      navigate({ to: "/login" });
    }
  }, [approveCode, callsign, navigate]);

  const [shouldPoll, setShouldPoll] = useState(true);

  const {
    data: enrolled,
    dataUpdatedAt,
    isError,
    failureCount,
    error,
  } = useOwnEnrollmentStatus({
    refetchInterval: shouldPoll ? 5000 : false,
  });

  // App mode: the deployment refused the token. More requests do not help.
  const refused = isNative && pollMustStop(error?.statusCode);
  useEffect(() => {
    if (refused) setShouldPoll(false);
  }, [refused]);

  useEffect(() => {
    if (enrolled && shouldPoll) {
      setShouldPoll(false);
      toast.success(t("waitingRoom.approvedToast"));
      // App mode: stay in the bundle. A page load would lose the router state.
      if (isNative) navigate({ to: "/mtls-install" });
      // Browser mode: the session no longer waits, so no path leads back here.
      else
        void saveSession({ approveCode: null }).then(() =>
          window.location.replace("/mtls-install"),
        );
    }
  }, [enrolled, shouldPoll, t, navigate]);

  return (
    <div
      data-testid="waiting-room-page"
      className="flex min-h-dvh flex-col bg-background p-4 md:p-8"
    >
      <div className="mx-auto flex w-full max-w-md flex-1 flex-col gap-6 md:max-w-4xl md:gap-8">
        <CompactHeader deployment={deployment} />

        <div className="flex flex-col gap-4 md:my-auto md:gap-6">
          <div className="space-y-1 text-center">
            <h1 className="text-3xl font-bold leading-tight tracking-tight text-balance md:text-4xl">
              {t("waitingRoom.title")}
            </h1>
            <p className="text-base leading-snug text-muted-foreground text-balance md:text-lg">
              {t("waitingRoom.description")}
            </p>
          </div>

          <ApprovalHandoff
            approvalUrl={approvalUrl}
            callsign={callsign || ""}
          />

          {/* isError only flips after react-query's retries run out. */}
          <ApprovalStatus
            callsign={callsign || ""}
            approveCode={approveCode || ""}
            approvalUrl={approvalUrl}
            lastCheckedAt={dataUpdatedAt}
            failing={isError || failureCount > 0}
            className="mx-auto w-full max-w-md"
          />

          {/* App mode: an administrator on this device can approve from its own entry. */}
          {isNative && (
            <Button
              variant="ghost"
              className="mx-auto"
              data-testid="waiting-room-deployments"
              onClick={() => navigate({ to: "/deployments" })}
            >
              {t("native.deployments.title")}
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

export default WaitingRoomPage;
