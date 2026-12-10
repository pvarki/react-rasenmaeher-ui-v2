import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { appLink } from "@/lib/openLink";
import { isNative } from "@/lib/native";

/** Browser mode: give this entry point to the OpenDefence app. */
export function ContinueInApp({
  action,
  url,
}: {
  action: "join" | "open";
  url?: string;
}) {
  const { t } = useTranslation();
  if (isNative) return null;
  return (
    <Button asChild variant="outline" className="w-full">
      <a
        data-testid="continue-in-app"
        href={appLink(action, url, `${window.location.origin}/`)}
      >
        {t("common.continueInApp")}
      </a>
    </Button>
  );
}
