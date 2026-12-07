import type { CapacitorConfig } from "@capacitor/cli";

const config: CapacitorConfig = {
  appId: "fi.opendefence.enroll.rmapi",
  appName: "OpenDefence",
  webDir: "dist",
  // The background of the default theme, for the areas behind the system bars.
  backgroundColor: "#1a1a1a",
  plugins: {
    SystemBars: { style: "DARK" },
    // Native HTTP has no CORS check for requests from https://localhost.
    CapacitorHttp: { enabled: true },
  },
};

export default config;
