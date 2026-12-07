import { sessionValue } from "@/lib/session";
import { apiUrl } from "@/lib/api";
import { type UseQueryOptions, useQuery } from "react-query";

interface EnrollmentStatusResponse {
  have_i_been_accepted: boolean;
}

async function getEnrollmentStatus() {
  const jwt = sessionValue("token");
  if (!jwt) {
    return false;
  }
  const res = await fetch(apiUrl("/api/v1/enrollment/have-i-been-accepted"), {
    method: "GET",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${jwt}`,
    },
  });
  if (res.status !== 200) {
    throw Object.assign(new Error("Failed to login as accepted user"), {
      statusCode: res.status,
    });
  }

  const data = (await res.json()) as EnrollmentStatusResponse;

  return data.have_i_been_accepted;
}

type UseOwnEnrollmentStatusOptions = UseQueryOptions<
  boolean,
  Error & { statusCode?: number },
  boolean,
  "enrollmentStatus"
>;

export function useOwnEnrollmentStatus(
  options?: UseOwnEnrollmentStatusOptions,
) {
  return useQuery("enrollmentStatus", getEnrollmentStatus, options);
}
