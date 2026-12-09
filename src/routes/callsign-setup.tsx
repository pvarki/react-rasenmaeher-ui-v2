"use client";

import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { useEffect } from "react";
import { useLoginCodeStore } from "@/store/LoginCodeStore";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { useTranslation } from "react-i18next";
import { LanguageSwitcher } from "@/components/auth/LanguageSwitcher";
import useHealthCheck from "@/hooks/helpers/useHealthcheck";
import { LoginHeader } from "@/components/auth/LoginHeader";
import { CallsignForm } from "@/components/callsign-setup";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { useCallsignSetup } from "@/hooks/auth/useCallsignSetup";
import { isNative } from "@/lib/native";
import { cancelEnrollment } from "@/lib/enrollment";
import { Loader2 } from "lucide-react";

export const Route = createFileRoute("/callsign-setup")({
  component: CallsignSetupPage,
});

function CallsignSetupPage() {
  const navigate = useNavigate();
  const { code, codeType } = useLoginCodeStore();
  const { deployment } = useHealthCheck();
  const { t } = useTranslation();

  const {
    errorMessage,
    isLoading,
    submitCallsign,
    clearError,
    askSoftwareKey,
    answerSoftwareKey,
  } = useCallsignSetup({
    code: code || "",
    codeType,
  });

  useEffect(() => {
    if (!code || !codeType) {
      navigate({ to: "/login" });
    }
  }, [code, codeType, navigate]);

  return (
    <div className="flex min-h-screen items-center justify-center bg-background p-4">
      <div className="absolute top-4 right-4">
        <LanguageSwitcher />
      </div>
      <div className="w-full max-w-md space-y-8">
        <LoginHeader deployment={deployment} />
        <Card className="w-full max-w-md">
          <CardHeader className="space-y-3">
            <CardTitle className="text-2xl font-bold text-center">
              {t("callsignSetup.title")}
            </CardTitle>
            <CardDescription className="text-center">
              {codeType === "admin"
                ? t("callsignSetup.usingAdmin", { code })
                : t("callsignSetup.usingInvite", { code })}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <CallsignForm
              onSubmit={submitCallsign}
              onBack={async () => {
                if (isNative) await cancelEnrollment().catch(() => {});
                await navigate({ to: "/login" });
              }}
              errorMessage={errorMessage}
              onErrorClear={clearError}
              isLoading={isLoading}
            />
            {isNative && isLoading && (
              <p
                role="status"
                className="mt-4 flex items-start gap-2 text-sm text-muted-foreground"
              >
                <Loader2 className="mt-0.5 size-4 shrink-0 animate-spin" />
                {t("callsignSetup.makingKey")}
              </p>
            )}
          </CardContent>
        </Card>
      </div>
      <AlertDialog
        open={askSoftwareKey}
        onOpenChange={(open) => !open && answerSoftwareKey(false)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("callsignSetup.softwareKey.title")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("callsignSetup.softwareKey.description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={(event) => {
                event.preventDefault();
                answerSoftwareKey(true);
              }}
            >
              {t("callsignSetup.softwareKey.continue")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

export default CallsignSetupPage;
