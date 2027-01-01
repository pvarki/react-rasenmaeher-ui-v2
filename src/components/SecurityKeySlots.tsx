import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Loader2, MonitorDown, Trash2 } from "lucide-react";
import {
  DeviceIdentity,
  type SecurityKey,
  type SecurityKeySlot,
} from "@opendefence/native";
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
import { Input } from "@/components/ui/input";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { Label } from "@/components/ui/label";
import { isIOS } from "@/lib/native";
import { Switch } from "@/components/ui/switch";
import { adoptSecurityKey } from "@/lib/enrollment";

interface SlotProps {
  /** A deployment entry now uses a key that another device enrolled. */
  onAdopted?: () => void;
  /** Ask to remove the deployment on this device that has an expired key. */
  onRemove?: (id: string) => void;
}

export function SecurityKeySlots(props: SlotProps) {
  return isIOS ? <IOSSecurityKeys {...props} /> : <Slots {...props} />;
}

function IOSSecurityKeys(props: SlotProps) {
  const { t } = useTranslation();
  const [enabled, setEnabled] = useState<boolean>();
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    void DeviceIdentity.securityKeySetting()
      .then((result) => setEnabled(result.enabled))
      .catch(() => toast.error(t("native.securityKey.settingFailed")));
  }, [t]);

  const change = async (value: boolean) => {
    setSaving(true);
    try {
      const result = await DeviceIdentity.securityKeySetting({
        enabled: value,
      });
      setEnabled(result.enabled);
    } catch {
      toast.error(t("native.securityKey.settingFailed"));
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <section className="flex flex-col gap-2 rounded-xl border p-4">
        <div className="flex items-center justify-between gap-3">
          <Label htmlFor="yubikey">{t("native.securityKey.enable")}</Label>
          <Switch
            id="yubikey"
            checked={enabled ?? false}
            disabled={enabled === undefined || saving}
            aria-describedby="yubikey-info"
            onCheckedChange={change}
          />
        </div>
        <p id="yubikey-info" className="text-sm text-muted-foreground">
          {t("native.securityKey.permission")}
        </p>
      </section>
      {enabled && <Slots {...props} />}
    </>
  );
}

function Slots({ onAdopted, onRemove }: SlotProps) {
  const { t } = useTranslation();
  const [key, setKey] = useState<SecurityKey>();
  const [clearing, setClearing] = useState<SecurityKeySlot>();
  const [adopting, setAdopting] = useState<SecurityKeySlot>();
  const [address, setAddress] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setKey(await DeviceIdentity.securityKey());
    } catch {
      setKey(undefined);
    }
  }, []);

  // A security key can be plugged in or removed at any time.
  useEffect(() => {
    void load();
    const timer = setInterval(() => void load(), 3000);
    return () => clearInterval(timer);
  }, [load]);

  const clear = async (slot: SecurityKeySlot) => {
    setBusy(true);
    try {
      await DeviceIdentity.clearSecurityKeySlot({ slot: slot.slot });
      toast.success(t("native.securityKey.deleted"));
    } catch {
      toast.error(t("native.securityKey.deleteFailed"));
    } finally {
      setBusy(false);
      setClearing(undefined);
      void load();
    }
  };

  const install = async () => {
    setBusy(true);
    try {
      await DeviceIdentity.installSecurityKeySupport();
      toast.success(t("native.securityKey.setupDone"));
    } catch {
      toast.error(t("native.securityKey.setupFailed"));
    } finally {
      setBusy(false);
      void load();
    }
  };

  const adopt = async (slot: SecurityKeySlot) => {
    setBusy(true);
    try {
      await adoptSecurityKey(address, slot.slot);
      toast.success(t("native.securityKey.adopted"));
      setAdopting(undefined);
      onAdopted?.();
    } catch (error) {
      const code = (error as { code?: string }).code;
      toast.error(
        t(
          code === "InvalidInvite"
            ? "native.securityKey.adoptAddress"
            : code === "InvalidCertificate"
              ? "native.securityKey.adoptOtherDeployment"
              : "native.securityKey.adoptFailed",
        ),
      );
    } finally {
      setBusy(false);
      void load();
    }
  };

  if (key?.setupNeeded) {
    return (
      <section
        data-testid="security-key-setup"
        className="flex flex-col gap-2 rounded-xl border p-4"
      >
        <h2 className="text-lg font-semibold">
          {t("native.securityKey.setupTitle")}
        </h2>
        <p className="text-sm text-muted-foreground">
          {t("native.securityKey.setupDescription")}
        </p>
        <Button
          className="self-start"
          disabled={busy}
          onClick={() => void install()}
        >
          {busy && <Loader2 className="mr-2 size-4 animate-spin" />}
          {t("native.securityKey.setupInstall")}
        </Button>
      </section>
    );
  }

  if (!key?.present || key.slots.length === 0) return null;

  return (
    <section
      data-testid="security-key-slots"
      className="flex flex-col gap-2 rounded-xl border p-4"
    >
      <h2 className="text-lg font-semibold">{t("native.securityKey.title")}</h2>
      <ul className="flex flex-col gap-2">
        {key.slots.map((slot) => (
          <li
            key={slot.slot}
            className="flex items-center justify-between gap-2"
          >
            <div className="min-w-0">
              <p className="truncate font-medium">
                {t("native.securityKey.slot", { slot: slot.slot })}
                {" · "}
                {slot.callsign ?? t("native.securityKey.unknown")}
              </p>
              <p className="truncate text-sm text-muted-foreground">
                {slot.inUse
                  ? t("native.securityKey.inUse")
                  : (slot.issuer ?? t("native.securityKey.noCertificate"))}
                {slot.expired && ` · ${t("native.securityKey.expired")}`}
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {!slot.inUse && slot.callsign && !slot.expired && (
                <Tooltip delayDuration={700}>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t("native.securityKey.adopt")}
                      data-testid="security-key-adopt"
                      disabled={busy}
                      onClick={() => {
                        setAddress("");
                        setAdopting(slot);
                      }}
                    >
                      <MonitorDown className="size-5" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>
                    {t("native.securityKey.adoptHelp")}
                  </TooltipContent>
                </Tooltip>
              )}
              {slot.inUse && slot.expired && slot.deployment && onRemove && (
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t("native.deployments.remove")}
                  data-testid="security-key-remove-deployment"
                  disabled={busy}
                  onClick={() => slot.deployment && onRemove(slot.deployment)}
                >
                  <Trash2 className="size-5" />
                </Button>
              )}
              {!slot.inUse && (
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t("native.securityKey.delete", {
                    slot: slot.slot,
                  })}
                  data-testid="security-key-delete"
                  disabled={busy}
                  onClick={() => setClearing(slot)}
                >
                  <Trash2 className="size-5" />
                </Button>
              )}
            </div>
          </li>
        ))}
      </ul>

      <AlertDialog
        open={!!adopting}
        onOpenChange={(open) => !open && !busy && setAdopting(undefined)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("native.securityKey.adoptTitle", {
                callsign: adopting?.callsign,
              })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("native.securityKey.adoptDescription")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <div className="space-y-2">
            <Label htmlFor="adopt-address">
              {t("native.securityKey.adoptAddressLabel")}
            </Label>
            <Input
              id="adopt-address"
              value={address}
              placeholder="example.pvarki.fi"
              autoComplete="url"
              onChange={(event) => setAddress(event.target.value)}
            />
          </div>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>
              {t("common.cancel")}
            </AlertDialogCancel>
            <AlertDialogAction
              disabled={busy || !address.trim()}
              onClick={(event) => {
                event.preventDefault();
                if (adopting) void adopt(adopting);
              }}
            >
              {busy && <Loader2 className="mr-2 size-4 animate-spin" />}
              {t("native.securityKey.adoptConfirm")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={!!clearing}
        onOpenChange={(open) => !open && !busy && setClearing(undefined)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("native.securityKey.deleteTitle", { slot: clearing?.slot })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("native.securityKey.deleteDescription")}{" "}
              {t("native.securityKey.overwrite")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>
              {t("common.cancel")}
            </AlertDialogCancel>
            <AlertDialogAction
              disabled={busy}
              onClick={(event) => {
                event.preventDefault();
                if (clearing) void clear(clearing);
              }}
            >
              {busy && <Loader2 className="mr-2 size-4 animate-spin" />}
              {t("native.securityKey.confirmDelete")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
