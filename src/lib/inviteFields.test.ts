import { expect, test } from "vitest";
import { fillInvite, type InviteFields } from "./inviteFields";

const link = "https://join.example.org/login?code=INVITE1&guides=off";
const parse = async (input: string) =>
  input === link
    ? { origin: "https://join.example.org", code: "INVITE1" }
    : null;

test("accepts the same invite in either field and keeps the link options", async () => {
  for (const field of ["deployment", "code"] as (keyof InviteFields)[]) {
    expect(
      await fillInvite({ deployment: "", code: "" }, field, link, parse),
    ).toEqual({ deployment: link, code: "INVITE1" });
  }
});

test("keeps a conflicting deployment or code from the user in view", async () => {
  expect(
    await fillInvite(
      { deployment: "https://other.example.org", code: "" },
      "code",
      link,
      parse,
    ),
  ).toEqual({ deployment: "https://other.example.org", code: link });
  expect(
    await fillInvite(
      { deployment: "", code: "OTHER" },
      "deployment",
      link,
      parse,
    ),
  ).toEqual({ deployment: link, code: "OTHER" });
});

test("leaves regular typing alone", async () => {
  expect(
    await fillInvite(
      { deployment: "https://join.example.org", code: "" },
      "code",
      "ADMIN1",
      parse,
    ),
  ).toEqual({ deployment: "https://join.example.org", code: "ADMIN1" });
});
