import type { Deployment } from "@opendefence/native";

const PREFIX = "odenroll://open?";

/**
 * Check an `odenroll://join` link. Return its invite link, an empty string for
 * a link without one, or undefined for any other link. The plugin checks the
 * invite link.
 */
export function parseJoinLink(link: string): string | undefined {
  const lower = link.toLowerCase();
  if (lower === "odenroll://join" || lower === "odenroll://join/") return "";
  if (!lower.startsWith("odenroll://join?")) return;
  const params = new URLSearchParams(link.slice("odenroll://join?".length));
  const url = params.get("url");
  return [...params.keys()].length === 1 && url ? url : undefined;
}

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

/**
 * Browser mode: a link that gives a URL to the OpenDefence app. `join` takes an
 * invite link, `open` a page of an enrolled deployment. On Android the link
 * names the app, so that no other app gets it. Without the app, Android opens
 * the fallback page.
 */
export function appLink(
  action: "join" | "open",
  url: string | undefined,
  fallback: string,
  userAgent = navigator.userAgent,
): string {
  const target = url ? `${action}?url=${encodeURIComponent(url)}` : action;
  if (!/Android/.test(userAgent)) return `odenroll://${target}`;
  return `intent://${target}#Intent;scheme=odenroll;package=fi.opendefence.enroll.rmapi;S.browser_fallback_url=${encodeURIComponent(fallback)};end`;
}
