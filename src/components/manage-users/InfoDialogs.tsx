import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useTranslation } from "react-i18next";
import { DisableGuidesButton } from "@/components/guides/DisableGuidesButton";
import { ScrollArea } from "@/components/ui/scroll-area";

interface WalkthroughDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function WalkthroughDialog({
  open,
  onOpenChange,
}: WalkthroughDialogProps) {
  const { t } = useTranslation();

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="manage-users-walkthrough-dialog"
        className="sm:max-w-lg"
      >
        <DialogHeader>
          <DialogTitle>{t("manageUsers.walkthrough.title")}</DialogTitle>
          <DialogDescription>
            {t("manageUsers.walkthrough.description")}
          </DialogDescription>
        </DialogHeader>
        <ScrollArea className="h-[330px] rounded-md">
          <div className="space-y-4 py-4">
            <div className="space-y-2">
              <h4 className="font-semibold text-sm">
                {t("manageUsers.walkthrough.promotingTitle")}
              </h4>
              <p className="text-sm text-muted-foreground">
                {t("manageUsers.walkthrough.promotingDesc")}
              </p>
            </div>
            <div className="space-y-2">
              <h4 className="font-semibold text-sm">
                {t("manageUsers.walkthrough.removingTitle")}
              </h4>
              <p className="text-sm text-muted-foreground">
                {t("manageUsers.walkthrough.removingDesc")}
              </p>
            </div>
            <div className="space-y-2">
              <h4 className="font-semibold text-sm">
                {t("manageUsers.walkthrough.notesTitle")}
              </h4>
              <p className="text-sm text-muted-foreground">
                • {t("manageUsers.walkthrough.note1")}
                <br />• {t("manageUsers.walkthrough.note2")}
              </p>
            </div>
          </div>
        </ScrollArea>
        <DisableGuidesButton onDismiss={() => onOpenChange(false)} />
        <DialogFooter>
          <Button
            data-testid="manage-users-walkthrough-got-it-button"
            onClick={() => onOpenChange(false)}
            variant={"outline"}
            className="w-full bg-primary-light hover:bg-primary-light/90"
          >
            {t("manageUsers.walkthrough.gotIt")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
