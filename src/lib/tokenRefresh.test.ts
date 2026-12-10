import { describe, expect, it } from "vitest";
import { refreshDue, tokenLive } from "./tokenRefresh";

const HOUR = 3600;
const jwt = (claims: object) =>
  `x.${btoa(JSON.stringify(claims)).replace(/=+$/, "")}.y`;
// A 4 h enrollment token from t=0.
const token = jwt({ sub: "TESTER1", iat: 0, exp: 4 * HOUR });
const at = (seconds: number) => seconds * 1000;

describe("token refresh", () => {
  it("refreshes after three quarters of the lifetime", () => {
    expect(refreshDue(token, at(3 * HOUR - 1))).toBe(false);
    expect(refreshDue(token, at(3 * HOUR))).toBe(true);
    // A 1 h refreshed token: after 45 min.
    const short = jwt({ iat: 0, exp: HOUR });
    expect(refreshDue(short, at(44 * 60))).toBe(false);
    expect(refreshDue(short, at(45 * 60))).toBe(true);
  });

  it("does not refresh an expired or broken token", () => {
    expect(refreshDue(token, at(4 * HOUR))).toBe(false);
    expect(tokenLive(token, at(4 * HOUR - 1))).toBe(true);
    expect(tokenLive(token, at(4 * HOUR))).toBe(false);
    for (const bad of ["", "x.y.z", jwt({ sub: "no times" })]) {
      expect(refreshDue(bad)).toBe(false);
      expect(tokenLive(bad)).toBe(false);
    }
  });
});
