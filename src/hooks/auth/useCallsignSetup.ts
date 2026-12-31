import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { useTranslation } from "react-i18next";
import { useLoginAsAdmin } from "@/hooks/api/firstuser/useLoginAsAdmin";
import { useInitEnrollment } from "@/hooks/api/firstuser/useInitEnrollment";
import { EnrollmentError, enrollWithDeviceKey } from "@/lib/enrollment";
import { isNative } from "@/lib/native";
import { saveSession } from "@/lib/session";
import { useLoginCodeStore } from "@/store/LoginCodeStore";

interface StatusCodeError extends Error {
  statusCode?: number;
}

interface UseCallsignSetupOptions {
  code: string;
  codeType: "admin" | "user" | "unknown" | null;
}

export function useCallsignSetup({ code, codeType }: UseCallsignSetupOptions) {
  const navigate = useNavigate();
  const { t } = useTranslation();
  const [errorMessage, setErrorMessage] = useState("");
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [softwareKeyAnswer, setSoftwareKeyAnswer] =
    useState<(accept: boolean) => void>();

  const confirmSoftwareKey = () =>
    new Promise<boolean>((resolve) => setSoftwareKeyAnswer(() => resolve));
  const answerSoftwareKey = (accept: boolean) => {
    softwareKeyAnswer?.(accept);
    setSoftwareKeyAnswer(undefined);
  };

  const handleCommonError = (error: StatusCodeError) => {
    setIsSubmitting(false);
    if (error.statusCode === 400) {
      setErrorMessage(t("callsignSetup.errors.alreadyInUse"));
    } else {
      setErrorMessage(t("callsignSetup.errors.unexpected"));
    }
  };

  const clearError = () => setErrorMessage("");

  const { mutate: loginAsAdmin, isLoading: isLoadingAdmin } = useLoginAsAdmin({
    onSuccess: (jwt, variables) => {
      void saveSession({ token: jwt, callsign: variables.callsign });
      navigate({ to: "/mtls-install" });
    },
    onError: handleCommonError,
  });

  const { mutate: initEnrollment, isLoading: isLoadingEnrollment } =
    useInitEnrollment({
      onSuccess: (data) => {
        void saveSession({
          token: data.jwt,
          approveCode: data.approvecode,
          callsign: data.callsign,
        });
        navigate({ to: "/waiting-room" });
      },
      onError: handleCommonError,
    });

  // App mode: enroll with a CSR from the device key.
  const enrollNative = async (callsign: string) => {
    if (codeType !== "admin" && codeType !== "user") return;
    try {
      const next = await enrollWithDeviceKey({
        code,
        codeType,
        callsign,
        confirmSoftwareKey,
      });
      if (!next) return;
      // The invite code must not stay in the form. Clear it after this page
      // closes, because this page goes to /login when it has no code.
      await navigate({ to: next });
      useLoginCodeStore.getState().reset();
    } catch (error) {
      const kind = error instanceof EnrollmentError ? error.kind : "device";
      if (kind === "uncertain") {
        // The deployment list tells the user what to do.
        await navigate({ to: "/deployments" });
        useLoginCodeStore.getState().reset();
      } else if (kind === "rejected") {
        handleCommonError(error as EnrollmentError);
      } else {
        const tooOld = (error as EnrollmentError).code === "WebViewTooOld";
        setErrorMessage(t(`native.errors.${tooOld ? "webViewTooOld" : kind}`));
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  const submitCallsign = (callsign: string) => {
    setIsSubmitting(true);
    setErrorMessage("");

    if (isNative) {
      void enrollNative(callsign);
    } else if (codeType === "admin") {
      loginAsAdmin({ callsign, code });
    } else if (codeType === "user") {
      initEnrollment({ callsign, invite_code: code });
    }
  };

  const isLoading = isSubmitting || isLoadingAdmin || isLoadingEnrollment;

  return {
    errorMessage,
    isLoading,
    submitCallsign,
    clearError,
    askSoftwareKey: !!softwareKeyAnswer,
    answerSoftwareKey,
  };
}
