import { apiUrl } from "@/lib/api";
import { useQuery, type UseQueryOptions } from "react-query";
import type { ProductDescription } from "@/hooks/api/useGetProductDescriptions";

async function getAdminProductDescriptions(language: string) {
  const res = await fetch(apiUrl(`/api/v2/admin/descriptions/${language}`));

  if (!res.ok) {
    throw new Error("Failed to fetch product descriptions");
  }

  const data = await res.json();
  return data as ProductDescription[];
}

type UseGetAdminProductDescriptionsOptions = Omit<
  UseQueryOptions<ProductDescription[], Error, ProductDescription[], string[]>,
  "queryKey" | "queryFn"
>;

export function useGetAdminProductDescriptions(
  language: string,
  options?: UseGetAdminProductDescriptionsOptions,
) {
  return useQuery(
    ["adminProductDescriptions", language],
    () => getAdminProductDescriptions(language),
    options,
  );
}
