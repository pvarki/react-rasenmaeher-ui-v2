import { describe, expect, it } from "vitest";
import { appLink, parseJoinLink, parseOpenLink } from "./openLink";

const deployments = [
  { id: "a", origin: "https://example.org", name: "", color: 0 },
  { id: "b", origin: "https://rm.example.org", name: "", color: 0 },
  { id: "c", origin: "https://rm.example.org", name: "", color: 0 },
];
const link = (url: string) => `odenroll://open?url=${encodeURIComponent(url)}`;

describe("parseOpenLink", () => {
  it("keeps the fragment and selects the most specific deployment", () => {
    const page = "https://cryptpad.rm.example.org/pad/#/2/pad/edit/k+e%y/";
    expect(parseOpenLink(link(page), deployments)).toEqual({
      url: page,
      host: "cryptpad.rm.example.org",
      ids: ["b", "c"],
    });
    expect(
      parseOpenLink(link("https://example.org/"), deployments)?.ids,
    ).toEqual(["a"]);
  });

  it("rejects links that are not for an enrolled deployment", () => {
    for (const bad of [
      link("https://other.org/"),
      link("https://badexample.org/"),
      link("http://example.org/"),
      link("https://user:pw@example.org/"), // pragma: allowlist secret
      link("not a url"),
      `${link("https://example.org/")}&x=1`,
      "odenroll://auth?url=https%3A%2F%2Fexample.org%2F",
      "odenroll://open?",
    ]) {
      expect(parseOpenLink(bad, deployments), bad).toBeUndefined();
    }
  });
});

describe("parseJoinLink", () => {
  it("returns the invite link, or empty without one", () => {
    const invite = "https://example.org/login?code=ABC&guides=off";
    expect(
      parseJoinLink(`odenroll://join?url=${encodeURIComponent(invite)}`),
    ).toBe(invite);
    expect(parseJoinLink("odenroll://join")).toBe("");
    expect(parseJoinLink("odenroll://join?url=x&y=1")).toBeUndefined();
    expect(parseJoinLink("odenroll://open?url=x")).toBeUndefined();
  });
});

describe("appLink", () => {
  const page = "https://cryptpad.example.org/pad/#/2/k";
  it("names the app on Android and keeps the fragment", () => {
    expect(appLink("open", page, "https://example.org/", "iPhone")).toBe(
      `odenroll://open?url=${encodeURIComponent(page)}`,
    );
    expect(
      appLink("join", undefined, "https://example.org/", "Android 14"),
    ).toBe(
      "intent://join#Intent;scheme=odenroll;package=fi.opendefence.enroll.rmapi;S.browser_fallback_url=https%3A%2F%2Fexample.org%2F;end",
    );
  });
});
