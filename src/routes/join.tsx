import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { App } from "@capacitor/app";
import { DeviceIdentity } from "@opendefence/native";
import { QRScanner } from "@/components/approve-users/QRScanner";
import { LanguageSwitcher } from "@/components/auth/LanguageSwitcher";
import { LoginHeader } from "@/components/auth/LoginHeader";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { openInvite } from "@/lib/enrollment";
import {
  fillInvite,
  type InviteFields,
  type ParseLink,
} from "@/lib/inviteFields";
import { allDeployments, hasSecurityKeys, restartAt } from "@/lib/native";
import { SecurityKeySlots } from "@/components/SecurityKeySlots";

/** App mode only: enter, paste or scan an invite. */
export const Route = createFileRoute("/join")({
  component: JoinPage,
});

const isLink = (value: string) => value.includes("://") && value.includes("?");

const parseLink: ParseLink = async (input) => {
  if (!isLink(input)) return null;
  try {
    return await DeviceIdentity.parseInvite({ deployment: input, code: "" });
  } catch {
    return null;
  }
};

function JoinPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [fields, setFields] = useState<InviteFields>({
    deployment: "",
    code: "",
  });
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const active = useRef(false);
  // Counts the edits, so a late parser result does not replace newer input.
  const revision = useRef(0);

  // Wait for a full link before moving its code into the other field.
  useEffect(() => {
    const field = isLink(fields.code) ? "code" : "deployment";
    const value = fields[field];
    if (!isLink(value)) return;
    const current = revision.current;
    const timer = setTimeout(() => {
      void fillInvite(fields, field, value, parseLink).then((filled) => {
        if (
          revision.current === current &&
          (filled.code !== fields.code ||
            filled.deployment !== fields.deployment)
        ) {
          setFields(filled);
        }
      });
    }, 500);
    return () => clearTimeout(timer);
  }, [fields]);

  // Android: this page starts with no history, so the Back key has no target.
  useEffect(() => {
    if (allDeployments().length === 0) return;
    const listener = App.addListener("backButton", () => {
      void navigate({ to: "/deployments" });
    });
    return () => void listener.then((handle) => handle.remove());
  }, [navigate]);

  const change = (field: keyof InviteFields, value: string) => {
    revision.current++;
    setError("");
    setFields({ ...fields, [field]: value });
  };

  // One request for one button press, key press or scan.
  const open = async (input: InviteFields) => {
    if (active.current) return;
    active.current = true;
    setBusy(true);
    setError("");
    try {
      await openInvite(await DeviceIdentity.parseInvite(input));
    } catch {
      setError(t("native.join.invalid"));
    } finally {
      active.current = false;
      setBusy(false);
    }
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void open(fields);
  };

  return (
    <div
      data-testid="join-page"
      className="flex min-h-screen items-center justify-center bg-background p-4"
    >
      <div className="absolute top-4 right-4">
        <LanguageSwitcher />
      </div>
      <div className="w-full max-w-md space-y-8">
        <LoginHeader />
        <Card>
          <CardHeader>
            <CardTitle className="text-center text-2xl font-bold">
              {t("native.join.title")}
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="flex">
              <QRScanner
                onRead={(data) => {
                  void open({ deployment: data, code: "" });
                  return true;
                }}
                trigger={t("native.join.scan")}
                title={t("native.join.scan")}
                description={t("native.join.scanDescription")}
              />
            </div>
            <form onSubmit={submit}>
              <fieldset disabled={busy} className="space-y-4">
                <div className="space-y-2">
                  <Label htmlFor="join-deployment">
                    {t("native.join.deployment")}
                  </Label>
                  <Input
                    id="join-deployment"
                    data-testid="join-deployment"
                    inputMode="url"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    placeholder="https://deployment.example.org"
                    className="h-12 text-base"
                    value={fields.deployment}
                    onChange={(event) =>
                      change("deployment", event.target.value)
                    }
                  />
                </div>
                <div className="space-y-2">
                  <Label htmlFor="join-code">{t("login.enterCode")}</Label>
                  <Input
                    id="join-code"
                    data-testid="join-code"
                    autoCapitalize="characters"
                    autoCorrect="off"
                    spellCheck={false}
                    placeholder={t("login.codePlaceholder")}
                    className="h-12 font-mono text-base"
                    value={fields.code}
                    onChange={(event) => change("code", event.target.value)}
                  />
                </div>
                <p
                  role="alert"
                  data-testid="join-error"
                  className="text-sm text-destructive"
                >
                  {error}
                </p>
                <Button
                  type="submit"
                  variant="outline"
                  className="h-14 w-full bg-primary-light text-base font-semibold hover:bg-primary-light/90"
                  disabled={!fields.deployment.trim() && !fields.code.trim()}
                  data-testid="join-submit"
                >
                  {t("login.loginCode")}
                </Button>
              </fieldset>
            </form>
            {allDeployments().length > 0 && (
              <Button
                variant="ghost"
                className="w-full"
                onClick={() => navigate({ to: "/deployments" })}
              >
                {t("native.deployments.title")}
              </Button>
            )}
          </CardContent>
        </Card>
        {hasSecurityKeys && (
          <SecurityKeySlots onAdopted={() => restartAt("/deployments")} />
        )}
      </div>
    </div>
  );
}
