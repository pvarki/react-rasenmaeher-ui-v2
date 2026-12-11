import { type UseQueryOptions, useQuery } from "react-query";

/** EnrollmentState in rasenmaeher-api, -1 when the callsign has no enrollment. */
export const ENROLLMENT_APPROVED = 1;
export const ENROLLMENT_REJECTED = 2;

interface EnrollmentStatusResponse {
  status: number;
}

// have-i-been-accepted answers true for a rejection too, so ask for the state.
async function getEnrollmentStatus() {
  const jwt = localStorage.getItem("token");
  const callsign = localStorage.getItem("callsign");
  if (!jwt || !callsign) {
    return undefined;
  }
  const res = await fetch(
    `/api/v1/enrollment/status?callsign=${encodeURIComponent(callsign)}`,
    {
      method: "GET",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${jwt}`,
      },
    },
  );
  if (res.status !== 200) {
    throw new Error("Failed to check enrollment status");
  }

  const data = (await res.json()) as EnrollmentStatusResponse;

  return data.status;
}

type UseOwnEnrollmentStatusOptions = UseQueryOptions<
  number | undefined,
  Error,
  number | undefined,
  "enrollmentStatus"
>;

export function useOwnEnrollmentStatus(
  options?: UseOwnEnrollmentStatusOptions,
) {
  return useQuery("enrollmentStatus", getEnrollmentStatus, options);
}
