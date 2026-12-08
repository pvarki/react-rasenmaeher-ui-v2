"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Download, KeyRound, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import {
  downloadFile,
  servicePfxUrl,
  TAK_VARIANTS,
  takPackageUrl,
  type ServiceUser,
  type TakVariant,
} from "@/hooks/api/serviceUsers/useServiceUsers";

interface ServiceUserItemProps {
  user: ServiceUser;
  takAvailable: boolean;
  highlighted?: boolean;
  onRevoke: (user: ServiceUser) => void;
}

const VARIANT_LABEL_KEYS: Record<TakVariant, string> = {
  atak: "serviceUsers.item.atak",
  itak: "serviceUsers.item.itak",
  "tak-tracker": "serviceUsers.item.tracker",
};

export function ServiceUserItem({
  user,
  takAvailable,
  highlighted = false,
  onRevoke,
}: ServiceUserItemProps) {
  const { t } = useTranslation();
  // Which download is running, one at a time per user keeps this simple
  const [busy, setBusy] = useState<string | null>(null);

  const runDownload = async (key: string, url: string, fallback: string) => {
    setBusy(key);
    try {
      const filename = await downloadFile(url, fallback);
      toast.success(t("serviceUsers.messages.downloaded", { filename }));
    } catch (error) {
      toast.error(
        t("serviceUsers.messages.downloadFailed", {
          error: error instanceof Error ? error.message : String(error),
        }),
      );
    } finally {
      setBusy(null);
    }
  };

  const created = user.created ? new Date(user.created) : null;

  return (
    <div
      data-testid="service-user-item"
      data-callsign={user.callsign}
      className={
        "p-4 bg-card border-2 rounded-xl space-y-3 transition-colors " +
        (highlighted ? "border-primary" : "border-border")
      }
    >
      <div className="flex items-start gap-3">
        <div className="flex-1 min-w-0">
          <p className="font-medium break-all">{user.callsign}</p>
          {user.description && (
            <p className="text-sm text-muted-foreground break-words">
              {user.description}
            </p>
          )}
          {(created || user.created_by) && (
            <p className="text-xs text-muted-foreground mt-1">
              {t("serviceUsers.item.createdMeta", {
                date: created ? created.toLocaleString() : "?",
                admin: user.created_by ?? "?",
              })}
            </p>
          )}
        </div>
        <Button
          data-testid="service-user-revoke"
          variant="ghost"
          size="icon"
          title={t("serviceUsers.item.revoke")}
          aria-label={t("serviceUsers.item.revoke")}
          onClick={() => onRevoke(user)}
          disabled={busy !== null}
        >
          <Trash2 className="w-4 h-4" />
        </Button>
      </div>

      <div className="flex flex-wrap gap-2">
        {takAvailable &&
          TAK_VARIANTS.map((variant) => (
            <Button
              key={variant}
              data-testid={`service-user-download-${variant}`}
              variant="outline"
              size="sm"
              disabled={busy !== null}
              onClick={() =>
                runDownload(
                  variant,
                  takPackageUrl(user.callsign, variant),
                  `${user.callsign}_${variant}.zip`,
                )
              }
            >
              {busy === variant ? (
                <Spinner className="w-4 h-4" />
              ) : (
                <Download className="w-4 h-4" />
              )}
              {t(VARIANT_LABEL_KEYS[variant])}
            </Button>
          ))}
        <Button
          data-testid="service-user-download-pfx"
          variant="outline"
          size="sm"
          disabled={busy !== null}
          title={t("serviceUsers.item.pfxHint", { callsign: user.callsign })}
          onClick={() =>
            runDownload(
              "pfx",
              servicePfxUrl(user.callsign),
              `${user.callsign}.pfx`,
            )
          }
        >
          {busy === "pfx" ? (
            <Spinner className="w-4 h-4" />
          ) : (
            <KeyRound className="w-4 h-4" />
          )}
          {t("serviceUsers.item.pfx")}
        </Button>
      </div>
    </div>
  );
}
