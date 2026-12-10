import { describe, expect, it } from "vitest";
import { parseOpenLink } from "./openLink";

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
