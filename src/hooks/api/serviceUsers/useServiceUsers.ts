import {
  type UseMutationOptions,
  type UseQueryOptions,
  useMutation,
  useQuery,
} from "react-query";

export const SERVICE_ROLE = "service";
/** Same rule as the API (rasenmaeher_api enrollment schema validate_callsign) */
export const SERVICE_CALLSIGN_PATTERN =
  /^[A-Za-z0-9][A-Za-z0-9_-]{1,28}[A-Za-z0-9]$/;

export interface ServiceUser {
  callsign: string;
  description: string;
  created: string | null;
  created_by: string | null;
}

interface ServiceUserListResponse {
  service_users: ServiceUser[];
}

interface ErrorResponse {
  detail?: unknown;
}

async function errorFrom(res: Response, fallback: string): Promise<Error> {
  try {
    const data = (await res.json()) as ErrorResponse;
    if (typeof data.detail === "string") return new Error(data.detail);
  } catch {
    // Not JSON, use fallback
  }
  return new Error(fallback);
}

async function getServiceUsers(): Promise<ServiceUser[]> {
  const res = await fetch("/api/v1/people/service");
  if (!res.ok) throw await errorFrom(res, "Failed to fetch service users");
  const data = (await res.json()) as ServiceUserListResponse;
  return data.service_users;
}

export function useServiceUsers(
  options?: Omit<
    UseQueryOptions<ServiceUser[], Error, ServiceUser[], "serviceUsers">,
    "queryKey" | "queryFn"
  >,
) {
  return useQuery("serviceUsers", getServiceUsers, options);
}

export interface CreateServiceUserInput {
  callsign: string;
  description: string;
}

async function createServiceUser(
  input: CreateServiceUserInput,
): Promise<ServiceUser> {
  const res = await fetch("/api/v1/people/service", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(input),
  });
  if (!res.ok) throw await errorFrom(res, "Failed to create service user");
  return (await res.json()) as ServiceUser;
}

export function useCreateServiceUser(
  options?: UseMutationOptions<
    ServiceUser,
    Error,
    CreateServiceUserInput,
    unknown
  >,
) {
  return useMutation(createServiceUser, options);
}

/** TAK package variants as served by takintegration /tak-missionpackages/client-zip/{variant}.zip */
export const TAK_VARIANTS = ["atak", "itak", "tak-tracker"] as const;
export type TakVariant = (typeof TAK_VARIANTS)[number];

export function takPackageUrl(callsign: string, variant: TakVariant): string {
  return `/api/v1/product/proxy-as/${encodeURIComponent(callsign)}/tak/api/v1/tak-missionpackages/client-zip/${variant}.zip`;
}

export function servicePfxUrl(callsign: string): string {
  return `/api/v1/people/service/${encodeURIComponent(callsign)}/pfx`;
}

function filenameFromDisposition(header: string | null): string | null {
  if (!header) return null;
  const star = /filename\*=UTF-8''([^;]+)/i.exec(header);
  if (star) return decodeURIComponent(star[1]);
  const plain = /filename="?([^";]+)"?/i.exec(header);
  return plain ? plain[1] : null;
}

/** Fetch a file and hand it to the browser as a download, throws with server detail on failure */
export async function downloadFile(
  url: string,
  fallbackName: string,
): Promise<string> {
  const res = await fetch(url);
  if (!res.ok) throw await errorFrom(res, "Download failed");
  const blob = await res.blob();
  const filename =
    filenameFromDisposition(res.headers.get("Content-Disposition")) ??
    fallbackName;
  const objectUrl = URL.createObjectURL(blob);
  try {
    const link = document.createElement("a");
    link.href = objectUrl;
    link.download = filename;
    document.body.appendChild(link);
    link.click();
    link.remove();
  } finally {
    // Give the browser a moment to start the download before revoking
    setTimeout(() => URL.revokeObjectURL(objectUrl), 10000);
  }
  return filename;
}
