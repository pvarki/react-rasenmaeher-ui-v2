import { expect, test, vi } from "vitest";

vi.mock("@/config/themes", () => ({
  themes: { default: { id: "default" } },
  setThemeConfig: () => {},
}));
vi.mock("@capacitor/core", () => ({
  Capacitor: { isNativePlatform: () => true, getPlatform: () => "ios" },
}));
vi.mock("@opendefence/native", () => ({}));

import { themeNameFromManifest } from "./appTheme";

test("accepts only a theme directory of the bundle", () => {
  expect(themeNameFromManifest({ ASSETS_DIR: "/themes/fdf/assets/" })).toBe(
    "fdf",
  );
  for (const dir of [
    "/themes/../assets/",
    "/themes/a/b/assets/",
    "https://evil.example/themes/fdf/assets/",
    "/themes/fdf/assets/x",
    "themes/fdf/assets/",
    7,
  ]) {
    expect(themeNameFromManifest({ ASSETS_DIR: dir })).toBeUndefined();
  }
  expect(themeNameFromManifest(null)).toBeUndefined();
});
