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
  host: string;
  /** The enrolled entries of the deployment. A device can have several. */
  identities: { id: string; callsign: string }[];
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
        // The deployment browser covers this UI, also the error message.
        await DeploymentBrowser.close();
        const { ids, host } = await DeploymentBrowser.parseSignInLink({ link });
        const { deployments } = await DeviceIdentity.listDeployments();
        const deployment = deployments.find((item) => ids.includes(item.id));
        const statuses = await Promise.all(
          ids.map(async (id) => ({
            id,
            status: await DeviceIdentity.status({ id }),
          })),
        );
        const identities = statuses.flatMap(({ id, status }) =>
          status.phase === "ready" && status.commonName
            ? [{ id, callsign: status.commonName }]
            : [],
        );
        if (!deployment || identities.length === 0) {
          toast.error(t("native.signIn.notEnrolled"));
          return;
        }
        setRequest({
          link,
          deployment: deploymentLabel(deployment),
          host,
          identities,
        });
      } catch {
        toast.error(t("native.signIn.invalid"));
      }
    };
    // Capacitor keeps a link from a cold start until this listener exists.
    const listener = App.addListener("appUrlOpen", ({ url }) => {
      void receive(url);
    });
    // The desktop app sends its links with the browser plugin.
    const desktop = DeploymentBrowser.addListener("signInLink", ({ link }) => {
      void receive(link);
    });
    return () => {
      void listener.then((handle) => handle.remove());
      void desktop.then((handle) => handle.remove());
    };
  }, [t]);

  const confirm = (id: string) => {
    if (!request) return;
    setRequest(undefined);
    DeploymentBrowser.signIn({
      link: request.link,
      id,
      barLabel: t("native.deployments.title"),
    }).catch((error: { code?: string }) => {
      if (error.code !== "Closed") toast.error(t("native.signIn.invalid"));
    });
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
            {t("native.signIn.description", {
              host: request?.host,
              deployment: request?.deployment,
            })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
          {request?.identities.map(({ id, callsign }) => (
            <AlertDialogAction key={id} onClick={() => confirm(id)}>
              {t("native.signIn.confirm", { callsign })}
            </AlertDialogAction>
          ))}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
