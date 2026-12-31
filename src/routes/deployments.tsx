import { createFileRoute } from "@tanstack/react-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Loader2, Plus, Trash2 } from "lucide-react";
import {
  DeploymentBrowser,
  DeviceIdentity,
  type Deployment,
  type IdentityStatus,
} from "@opendefence/native";
import { LanguageSwitcher } from "@/components/auth/LanguageSwitcher";
import { getMtlsUrl } from "@/components/mtls/platformUtils";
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
import { Button } from "@/components/ui/button";
import { SecurityKeySlots } from "@/components/SecurityKeySlots";
import { withGuidePreference } from "@/hooks/useGuidePreferences";
import {
  allDeployments,
  hasSecurityKeys,
  deploymentLabel,
  loadNativeState,
  restartAt,
  selectedDeployment,
  setDraftOrigin,
} from "@/lib/native";
import { loadSession, sessionValue } from "@/lib/session";

/** App mode only: the deployments of this device. */
export const Route = createFileRoute("/deployments")({
  component: DeploymentsPage,
});

interface Row {
  deployment: Deployment;
  status: IdentityStatus;
}

/** One deployment can have several entries. The callsign tells them apart. */
function rowTitle({ deployment, status }: Row): string {
  const name = deploymentLabel(deployment);
  return status.commonName ? `${name} · ${status.commonName}` : name;
}

async function readRows(): Promise<Row[]> {
  await loadNativeState();
  await loadSession();
  return Promise.all(
    allDeployments().map(async (deployment) => ({
      deployment,
      status: await DeviceIdentity.status({ id: deployment.id }),
    })),
  );
}

/** Read the name that each deployment reports. True when a saved name changed. */
async function refreshNames(rows: Row[]): Promise<boolean> {
  const changes = await Promise.all(
    rows.map(async ({ deployment }) => {
      try {
        const reply = await fetch(`${deployment.origin}/api/v1/healthcheck`);
        const { deployment: name } = (await reply.json()) as {
          deployment?: string;
        };
        if (!reply.ok || !name || name === deployment.name) return false;
        await DeviceIdentity.renameDeployment({ id: deployment.id, name });
        return true;
      } catch {
        // Keep the saved name. The next visit reads the name again.
        return false;
      }
    }),
  );
  return changes.includes(true);
}

function DeploymentsPage() {
  const { t } = useTranslation();
  const [rows, setRows] = useState<Row[]>();
  const [opening, setOpening] = useState<string>();
  const [removing, setRemoving] = useState<Row>();
  const active = useRef(false);

  const refresh = useCallback(async () => {
    const next = await readRows();
    setRows(next);
    return next;
  }, []);

  const refreshWithNames = useCallback(
    () =>
      void refresh()
        .then(refreshNames)
        .then((changed) => {
          if (changed) void refresh();
        }),
    [refresh],
  );
  useEffect(refreshWithNames, [refreshWithNames]);

  // A security key can be plugged in or removed at any time.
  const watchKeys = !!rows?.some(
    ({ status }) => status.keySecurity === "securityKey",
  );
  useEffect(() => {
    if (!watchKeys) return;
    const timer = setInterval(() => void refresh(), 2000);
    return () => clearInterval(timer);
  }, [watchKeys, refresh]);

  useEffect(() => {
    const listener = DeploymentBrowser.addListener("closed", ({ reason }) => {
      if (reason === "keyRemoved") {
        toast.warning(t("native.deployments.keyRemoved"));
      }
      void refresh();
    });
    return () => void listener.then((handle) => handle.remove());
  }, [t, refresh]);

  // One operation for one button press.
  const run = async (operation: () => Promise<void>) => {
    if (active.current) return;
    active.current = true;
    try {
      await operation();
    } finally {
      active.current = false;
      setOpening(undefined);
    }
  };

  const open = ({ deployment, status }: Row) =>
    run(async () => {
      setOpening(deployment.id);
      try {
        await DeviceIdentity.selectDeployment({ id: deployment.id });
        await refresh();
        const mtlsUrl = getMtlsUrl();
        await DeploymentBrowser.open({
          id: deployment.id,
          url: withGuidePreference(mtlsUrl),
          // The server must see the callsign of this device.
          probe: {
            url: `${mtlsUrl}api/v1/check-auth/mtls`,
            expect: { CN: status.commonName ?? "" },
          },
          barLabel: t("native.deployments.title"),
        });
      } catch (error) {
        const code = (error as { code?: string }).code;
        // The user closed the browser before its first page was visible.
        if (code === "Closed") return;
        toast.error(
          t(
            code === "IdentityFailed"
              ? "native.deployments.identityFailed"
              : code === "WebViewTooOld"
                ? "native.errors.webViewTooOld"
                : code === "ReconnectSecurityKey"
                  ? "native.deployments.reconnectSecurityKey"
                  : "native.deployments.keyUnavailable",
          ),
        );
      }
    });

  const resume = (deployment: Deployment) =>
    run(async () => {
      await DeviceIdentity.selectDeployment({ id: deployment.id });
      restartAt("/");
    });

  const add = () =>
    run(async () => {
      await DeviceIdentity.selectDeployment({});
      setDraftOrigin(null);
      restartAt("/join");
    });

  const remove = (deployment: Deployment) =>
    run(async () => {
      setRemoving(undefined);
      try {
        await DeviceIdentity.removeDeployment({ id: deployment.id });
      } catch {
        toast.error(t("native.deployments.removeFailed"));
      }
      if ((await refresh()).length === 0) restartAt("/join");
    });

  // The enroll request of the selected deployment has no reply.
  const replyLost = (deployment: Deployment) =>
    deployment.id === selectedDeployment()?.id &&
    !!sessionValue("pending") &&
    !sessionValue("token");

  return (
    <div
      data-testid="deployments-page"
      className="flex min-h-dvh flex-col bg-background p-4"
    >
      <div className="mx-auto flex w-full max-w-md flex-1 flex-col gap-4">
        <div className="flex items-center justify-between">
          <h1 className="text-2xl font-bold">
            {t("native.deployments.title")}
          </h1>
          <LanguageSwitcher />
        </div>

        {!rows && <Loader2 className="mx-auto size-8 animate-spin" />}

        <ul className="flex flex-col gap-3">
          {rows?.map((row) => {
            const { deployment, status } = row;
            const ready = status.phase === "ready";
            const lost = replyLost(deployment);
            return (
              <li
                key={deployment.id}
                data-testid="deployment-row"
                data-ready={ready ? "true" : "false"}
                className="overflow-hidden rounded-xl border"
              >
                <div
                  className="h-2"
                  style={{
                    backgroundColor: `#${deployment.color.toString(16).padStart(6, "0")}`,
                  }}
                />
                <div className="flex flex-col gap-3 p-4">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <p className="truncate text-lg font-semibold">
                        {rowTitle({ deployment, status })}
                      </p>
                      <p className="break-words text-sm text-muted-foreground">
                        {ready
                          ? status.keyMissing
                            ? t("native.deployments.keyMissing")
                            : status.keySecurity &&
                              t(`native.keySecurity.${status.keySecurity}`)
                          : lost
                            ? t("native.deployments.replyLost", {
                                callsign: sessionValue("callsign"),
                              })
                            : t("native.deployments.notComplete")}
                      </p>
                    </div>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t("native.deployments.remove")}
                      data-testid="deployment-remove"
                      onClick={() => setRemoving({ deployment, status })}
                    >
                      <Trash2 className="size-5" />
                    </Button>
                  </div>
                  {!lost && (
                    <Button
                      variant="outline"
                      className="h-14 w-full bg-primary-light text-base font-semibold hover:bg-primary-light/90"
                      disabled={!!opening || (ready && status.keyMissing)}
                      data-testid="deployment-open"
                      onClick={() =>
                        void (ready ? open(row) : resume(deployment))
                      }
                    >
                      {opening === deployment.id && (
                        <Loader2 className="mr-2 size-5 animate-spin" />
                      )}
                      {opening === deployment.id
                        ? t("native.deployments.checking")
                        : ready
                          ? t("login.certificate")
                          : t("native.deployments.continue")}
                    </Button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>

        <Button
          variant="outline"
          className="h-12 w-full"
          data-testid="deployment-add"
          onClick={() => void add()}
        >
          <Plus className="mr-2 size-5" />
          {t("native.deployments.add")}
        </Button>

        {hasSecurityKeys && (
          <SecurityKeySlots
            onAdopted={refreshWithNames}
            onRemove={(id) =>
              setRemoving(rows?.find((row) => row.deployment.id === id))
            }
          />
        )}
      </div>

      <AlertDialog
        open={!!removing}
        onOpenChange={(open) => !open && setRemoving(undefined)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("native.deployments.removeTitle", {
                deployment: removing ? rowTitle(removing) : "",
              })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              <Trans
                i18nKey={
                  removing?.status.adopted
                    ? "native.deployments.removeAdoptedDescription"
                    : "native.deployments.removeDescription"
                }
                components={{
                  b: (
                    <strong
                      className={
                        removing?.status.adopted
                          ? undefined
                          : "text-destructive"
                      }
                    />
                  ),
                }}
              />
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              data-testid="deployment-remove-confirm"
              onClick={() => removing && void remove(removing.deployment)}
            >
              {t("native.deployments.remove")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
