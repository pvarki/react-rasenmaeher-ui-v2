"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import {
  SERVICE_CALLSIGN_PATTERN,
  type ServiceUser,
  useCreateServiceUser,
} from "@/hooks/api/serviceUsers/useServiceUsers";

interface CreateServiceUserDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (user: ServiceUser) => void;
}

export function CreateServiceUserDialog({
  open,
  onOpenChange,
  onCreated,
}: CreateServiceUserDialogProps) {
  const { t } = useTranslation();
  const [callsign, setCallsign] = useState("");
  const [description, setDescription] = useState("");
  const [touched, setTouched] = useState(false);

  const valid = SERVICE_CALLSIGN_PATTERN.test(callsign);

  const reset = () => {
    setCallsign("");
    setDescription("");
    setTouched(false);
  };

  const createMutation = useCreateServiceUser({
    onSuccess: (user) => {
      toast.success(
        t("serviceUsers.messages.created", { callsign: user.callsign }),
      );
      reset();
      onCreated(user);
    },
    onError: (error) => {
      toast.error(
        t("serviceUsers.messages.createFailed", { error: error.message }),
      );
    },
  });

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    setTouched(true);
    if (!valid || createMutation.isLoading) return;
    createMutation.mutate({ callsign, description: description.trim() });
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) reset();
        onOpenChange(next);
      }}
    >
      <DialogContent
        data-testid="create-service-user-dialog"
        className="sm:max-w-md"
      >
        <form onSubmit={handleSubmit} className="space-y-4">
          <DialogHeader>
            <DialogTitle>{t("serviceUsers.create.title")}</DialogTitle>
            <DialogDescription>
              {t("serviceUsers.create.description")}
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-2">
            <Label htmlFor="service-user-callsign">
              {t("serviceUsers.create.callsignLabel")}
            </Label>
            <Input
              id="service-user-callsign"
              data-testid="create-service-user-callsign"
              value={callsign}
              autoFocus
              autoComplete="off"
              maxLength={30}
              placeholder="TAK-BRIDGE-01"
              onChange={(e) => setCallsign(e.target.value)}
              onBlur={() => setTouched(true)}
              aria-invalid={touched && !valid}
            />
            <p
              className={
                touched && !valid
                  ? "text-xs text-destructive"
                  : "text-xs text-muted-foreground"
              }
            >
              {t("serviceUsers.create.callsignHint")}
            </p>
          </div>

          <div className="space-y-2">
            <Label htmlFor="service-user-description">
              {t("serviceUsers.create.descriptionLabel")}
            </Label>
            <Textarea
              id="service-user-description"
              data-testid="create-service-user-description"
              value={description}
              maxLength={200}
              rows={2}
              placeholder={t("serviceUsers.create.descriptionPlaceholder")}
              onChange={(e) => setDescription(e.target.value)}
            />
          </div>

          <DialogFooter className="flex gap-2 sm:gap-2">
            <Button
              type="button"
              variant="ghost"
              className="flex-1"
              onClick={() => onOpenChange(false)}
              disabled={createMutation.isLoading}
            >
              {t("common.cancel")}
            </Button>
            <Button
              type="submit"
              data-testid="create-service-user-submit"
              className="flex-1"
              disabled={createMutation.isLoading || (touched && !valid)}
            >
              {createMutation.isLoading
                ? t("common.processing")
                : t("serviceUsers.create.submit")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
