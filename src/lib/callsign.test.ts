import { expect, test } from "vitest";
import { CALLSIGN_PATTERN } from "./callsign";

test("a callsign can have underscores inside", () => {
  for (const callsign of ["Sierra13", "32B_A2P_Sierra13", "a_b"]) {
    expect(CALLSIGN_PATTERN.test(callsign)).toBe(true);
  }
});

test("a callsign has no dash, space or edge underscore", () => {
  for (const callsign of ["_abc", "abc_", "a-b", "a b", "äbc", ""]) {
    expect(CALLSIGN_PATTERN.test(callsign)).toBe(false);
  }
});
