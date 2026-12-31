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
import { openInvite } from "@/lib/enrollment";
import { deploymentLabel, restartAt } from "@/lib/native";
import { parseJoinLink, parseOpenLink } from "@/lib/openLink";

interface Request {
  link: string;
  deployment: string;
  host: string;
  /** The enrolled entries of the deployment. A device can have several. */
  identities: { id: string; callsign: string }[];
  /** Set for an `odenroll://open` link: the page to open. */
  page?: string;
}

/**
 * App mode: another app or a web page hands a sign-in to the app with an
 * `odenroll://auth` link. Any app can open such a link, so the user must
 * confirm the deployment and the callsign before the app uses the certificate.
 * An `odenroll://open` link comes from a deployment page that a browser
 * without the certificate could not open. The app opens that page.
 * An `odenroll://join` link gives the app an invite link. The user still
 * selects the callsign, as with a scanned invite.
 */
export function SignInHandoff() {
  const { t } = useTranslation();
  const [request, setRequest] = useState<Request>();

  useEffect(() => {
    const receive = async (link: string) => {
      try {
        // The deployment browser covers this UI, also the error message.
        await DeploymentBrowser.close();
        const join = parseJoinLink(link);
        if (join !== undefined) {
          if (!join) return restartAt("/join");
          const invite = await DeviceIdentity.parseInvite({
            deployment: join,
            code: "",
          }).catch(() => undefined);
          if (invite) await openInvite(invite);
          else toast.error(t("native.join.invalid"));
          return;
        }
        const { deployments } = await DeviceIdentity.listDeployments();
        // The plugin rejects every link that is not a sign-in link.
        const open = parseOpenLink(link, deployments);
        const { ids, host } =
          open ?? (await DeploymentBrowser.parseSignInLink({ link }));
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
          page: open?.url,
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
    const barLabel = t("native.deployments.title");
    (request.page
      ? DeploymentBrowser.open({ id, url: request.page, barLabel })
      : DeploymentBrowser.signIn({ link: request.link, id, barLabel })
    ).catch((error: { code?: string }) => {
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
          <AlertDialogTitle>
            {t(
              request?.page ? "native.signIn.openTitle" : "native.signIn.title",
            )}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {t(
              request?.page
                ? "native.signIn.openDescription"
                : "native.signIn.description",
              {
                host: request?.host,
                deployment: request?.deployment,
              },
            )}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
          {request?.identities.map(({ id, callsign }) => (
            <AlertDialogAction key={id} onClick={() => confirm(id)}>
              {t(
                request.page
                  ? "native.signIn.openConfirm"
                  : "native.signIn.confirm",
                { callsign },
              )}
            </AlertDialogAction>
          ))}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
