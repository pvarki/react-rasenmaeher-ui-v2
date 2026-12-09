import { expect, test } from "vitest";
import { NO_LOGIN_PATHS } from "./authPaths";

test("the error page and the login flow do not redirect to login", () => {
  for (const path of ["/error", "/login", "/mtls-install"]) {
    expect(NO_LOGIN_PATHS).toContain(path);
  }
});

test("admin pages still redirect to login", () => {
  for (const path of ["/approve-user", "/approve-users", "/"]) {
    expect(NO_LOGIN_PATHS).not.toContain(path);
  }
});
