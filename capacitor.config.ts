import type { CapacitorConfig } from "@capacitor/cli";

const config: CapacitorConfig = {
  appId: "fi.opendefence.enroll.rmapi",
  appName: "OpenDefence",
  webDir: "dist",
  plugins: {
    // Native HTTP has no CORS check for requests from https://localhost.
    CapacitorHttp: { enabled: true },
  },
};

export default config;
