import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { useTranslation } from "react-i18next";
import { KeyRound, Loader2 } from "lucide-react";
import { CompactHeader } from "@/components/CompactHeader";
import useHealthCheck from "@/hooks/helpers/useHealthcheck";
import { EnrollmentError, installCertificate } from "@/lib/enrollment";
import { WizardAction } from "./WizardParts";

const RETRY_MS = 3000;

/** App mode: get the certificate for the device key. The app has no PFX file to install. */
export function NativeInstallFlow() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { deployment } = useHealthCheck();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const attempt = async () => {
      try {
        const installed = await installCertificate();
        if (stopped) return;
        if (installed) navigate({ to: "/deployments" });
        else timer = setTimeout(() => void attempt(), RETRY_MS);
      } catch (error) {
        console.error("Certificate install failed:", error);
        if (!stopped) setFailed(error instanceof EnrollmentError);
      }
    };
    void attempt();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [navigate]);

  return (
    <div
      data-testid="mtls-install-page"
      data-mtls-layout="native"
      className="flex min-h-dvh flex-col bg-background px-4 pb-4 pt-4"
    >
      <div className="mx-auto flex min-h-0 w-full max-w-md flex-1 flex-col gap-5">
        <CompactHeader deployment={deployment} />

        <h1 className="flex items-center gap-3 text-3xl font-bold leading-tight">
          {!failed && <Loader2 className="size-8 flex-none animate-spin" />}
          {failed ? t("native.install.failed") : t("native.install.working")}
        </h1>

        <div
          role={failed ? "alert" : "status"}
          className="flex flex-1 flex-col items-center justify-center gap-4 text-center"
        >
          <KeyRound className="size-16 text-muted-foreground" />
          <p className="text-lg text-muted-foreground">
            {failed
              ? t("native.install.failedDescription")
              : t("native.install.explanation")}
          </p>
        </div>

        {failed && (
          <WizardAction
            data-testid="native-install-deployments"
            onClick={() => navigate({ to: "/deployments" })}
          >
            {t("native.deployments.title")}
          </WizardAction>
        )}
      </div>
    </div>
  );
}
