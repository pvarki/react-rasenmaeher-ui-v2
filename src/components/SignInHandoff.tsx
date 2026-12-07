import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { App } from "@capacitor/app";
import { DeploymentBrowser, DeviceIdentity } from "@opendefence/native";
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
import { deploymentLabel } from "@/lib/native";

interface Request {
  link: string;
  deployment: string;
  callsign: string;
  host: string;
}

/**
 * App mode: another app or a web page hands a sign-in to the app with an
 * `odenroll://auth` link. Any app can open such a link, so the user must
 * confirm the deployment and the callsign before the app uses the certificate.
 */
export function SignInHandoff() {
  const { t } = useTranslation();
  const [request, setRequest] = useState<Request>();

  useEffect(() => {
    const receive = async (link: string) => {
      try {
        const { id, host } = await DeploymentBrowser.parseSignInLink({ link });
        await DeploymentBrowser.close();
        const [{ deployments }, status] = await Promise.all([
          DeviceIdentity.listDeployments(),
          DeviceIdentity.status({ id }),
        ]);
        const deployment = deployments.find((item) => item.id === id);
        if (!deployment || status.phase !== "ready" || !status.commonName) {
          toast.error(t("native.signIn.notEnrolled"));
          return;
        }
        setRequest({
          link,
          deployment: deploymentLabel(deployment),
          callsign: status.commonName,
          host,
        });
      } catch {
        toast.error(t("native.signIn.invalid"));
      }
    };
    // Capacitor keeps a link from a cold start until this listener exists.
    const listener = App.addListener("appUrlOpen", ({ url }) => {
      void receive(url);
    });
    return () => {
      void listener.then((handle) => handle.remove());
    };
  }, [t]);

  const confirm = () => {
    if (!request) return;
    setRequest(undefined);
    DeploymentBrowser.signIn({
      link: request.link,
      barLabel: t("native.deployments.title"),
    }).catch(() => toast.error(t("native.signIn.invalid")));
  };

  return (
    <AlertDialog
      open={!!request}
      onOpenChange={(open) => !open && setRequest(undefined)}
    >
      <AlertDialogContent data-testid="sign-in-handoff">
        <AlertDialogHeader>
          <AlertDialogTitle>{t("native.signIn.title")}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("native.signIn.description", { ...request })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
          <AlertDialogAction onClick={confirm}>
            {t("native.signIn.confirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
