import type { Deployment } from "@opendefence/native";

const PREFIX = "odenroll://open?";

/**
 * Check an `odenroll://open?url=` link. A deployment page gives this link to a
 * browser that has no certificate. Return the page URL and the entries of the
 * enrolled deployment that it belongs to. The plugin checks the URL again when
 * it opens it.
 */
export function parseOpenLink(
  link: string,
  deployments: Deployment[],
): { url: string; host: string; ids: string[] } | undefined {
  if (!link.toLowerCase().startsWith(PREFIX)) return;
  const params = new URLSearchParams(link.slice(PREFIX.length));
  const target = params.get("url");
  if ([...params.keys()].length !== 1 || !target || target.length > 8192) {
    return;
  }
  let url: URL;
  try {
    url = new URL(target);
  } catch {
    return;
  }
  if (url.protocol !== "https:" || url.username || url.password) return;
  const host = url.hostname;
  // The most specific deployment wins: rm.example.org before example.org.
  const origin = deployments
    .map((item) => item.origin)
    .filter((origin) => {
      const domain = new URL(origin).hostname;
      return host === domain || host.endsWith(`.${domain}`);
    })
    .sort((a, b) => b.length - a.length)[0];
  if (!origin) return;
  const ids = deployments
    .filter((item) => item.origin === origin)
    .map((item) => item.id);
  return { url: url.href, host, ids };
}
