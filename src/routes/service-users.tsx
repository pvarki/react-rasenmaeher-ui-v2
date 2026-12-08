"use client";

import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { TypeConfirmationModal } from "@/components/ConfirmationModals";
import { CreateServiceUserDialog } from "@/components/service-users/CreateServiceUserDialog";
import { ServiceUserItem } from "@/components/service-users/ServiceUserItem";
import { useUserType } from "@/hooks/auth/useUserType";
import { useLanguage } from "@/hooks/useLanguage";
import { useDeleteUser } from "@/hooks/api/useDeleteUser";
import { useGetProductDescriptions } from "@/hooks/api/useGetProductDescriptions";
import {
  type ServiceUser,
  useServiceUsers,
} from "@/hooks/api/serviceUsers/useServiceUsers";

export const Route = createFileRoute("/service-users")({
  component: ServiceUsersPage,
});

function ServiceUsersPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { currentLanguage } = useLanguage();
  const { userType, isLoading: userTypeLoading, callsign } = useUserType();
  const isAdmin = userType === "admin";

  const [createOpen, setCreateOpen] = useState(false);
  const [revokeTarget, setRevokeTarget] = useState<ServiceUser | null>(null);
  const [justCreated, setJustCreated] = useState<string | null>(null);

  const {
    data: serviceUsers,
    isLoading,
    refetch,
  } = useServiceUsers({ enabled: isAdmin });
  const { data: products } = useGetProductDescriptions(currentLanguage, {
    enabled: isAdmin,
  });
  const takAvailable = (products ?? []).some((p) => p.shortname === "tak");

  const deleteMutation = useDeleteUser({
    onSuccess: () => {
      toast.success(
        t("serviceUsers.messages.revoked", {
          callsign: revokeTarget?.callsign,
        }),
      );
      setRevokeTarget(null);
      refetch();
    },
    onError: (error) => {
      toast.error(
        t("serviceUsers.messages.revokeFailed", { error: error.message }),
      );
    },
  });

  useEffect(() => {
    if (!userTypeLoading && !callsign) {
      navigate({ to: "/login" });
    }
  }, [callsign, userTypeLoading, navigate]);

  useEffect(() => {
    if (!userTypeLoading && !isAdmin) {
      toast.error(t("adminTools.forbiddenAdminAccess"));
      navigate({ to: "/" });
    }
  }, [isAdmin, userTypeLoading, navigate, t]);

  if (!userTypeLoading && !isAdmin) {
    return (
      <div
        data-testid="service-users-forbidden"
        className="max-w-4xl mx-auto space-y-6 text-center py-12"
      >
        <h1 className="text-6xl font-bold text-destructive">403</h1>
        <p className="text-xl text-muted-foreground">
          {t("adminTools.forbiddenAdminAccess")}
        </p>
      </div>
    );
  }

  return (
    <div
      data-testid="service-users-page"
      className="max-w-4xl mx-auto space-y-6"
    >
      <div className="flex items-start justify-between gap-4 mt-4">
        <div className="space-y-2">
          <h1 className="text-3xl font-bold">{t("serviceUsers.title")}</h1>
          <p className="text-sm text-muted-foreground max-w-2xl">
            {t("serviceUsers.intro")}
          </p>
        </div>
        <Button
          data-testid="service-users-create-button"
          onClick={() => setCreateOpen(true)}
          className="shrink-0 rounded-xl"
        >
          <Plus className="w-4 h-4" />
          {t("serviceUsers.createButton")}
        </Button>
      </div>

      {isLoading || userTypeLoading ? (
        <div className="flex items-center justify-center py-12">
          <div className="w-8 h-8 border-4 border-primary border-t-transparent rounded-full animate-spin" />
        </div>
      ) : (serviceUsers ?? []).length === 0 ? (
        <div
          data-testid="service-users-empty"
          className="p-6 bg-card border border-border rounded-xl text-sm text-muted-foreground text-center"
        >
          {t("serviceUsers.empty")}
        </div>
      ) : (
        <div data-testid="service-users-list" className="space-y-3">
          {(serviceUsers ?? []).map((user) => (
            <ServiceUserItem
              key={user.callsign}
              user={user}
              takAvailable={takAvailable}
              highlighted={user.callsign === justCreated}
              onRevoke={setRevokeTarget}
            />
          ))}
        </div>
      )}

      <CreateServiceUserDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        onCreated={(user) => {
          setCreateOpen(false);
          setJustCreated(user.callsign);
          refetch();
        }}
      />

      <TypeConfirmationModal
        open={!!revokeTarget}
        onOpenChange={(open) => !open && setRevokeTarget(null)}
        title={t("serviceUsers.revokeModal.title")}
        description={t("serviceUsers.revokeModal.description", {
          callsign: revokeTarget?.callsign,
        })}
        onConfirm={() =>
          revokeTarget && deleteMutation.mutate(revokeTarget.callsign)
        }
        isLoading={deleteMutation.isLoading}
        isDangerous
        testId="service-user-revoke-modal"
      />
    </div>
  );
}
