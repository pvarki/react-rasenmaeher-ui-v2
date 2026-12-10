import { setThemeConfig, themes } from "@/config/themes";
import { deploymentOrigin } from "./native";

/** The theme of the build. */
const THEME_CONFIG = themes.default;

/** The only form of ASSETS_DIR that names a theme of the bundle. */
const ASSETS_DIR = /^\/themes\/([A-Za-z0-9_-]+)\/assets\/$/;

/** Do not hold the first screen for a slow deployment. */
const MANIFEST_WAIT_MS = 3000;

export function themeNameFromManifest(manifest: unknown): string | undefined {
  const dir = (manifest as { ASSETS_DIR?: unknown } | null)?.ASSETS_DIR;
  return typeof dir === "string" ? ASSETS_DIR.exec(dir)?.[1] : undefined;
}

async function json(url: string): Promise<Record<string, unknown>> {
  const reply = await fetch(url);
  if (!reply.ok) throw new Error(`No ${url}`);
  return (await reply.json()) as Record<string, unknown>;
}

/**
 * App mode: the theme is a build-time value of each deployment, and the
 * bundle has the files of all themes. Read the theme name from the web app
 * manifest of the deployment, and load that theme from the bundle.
 */
export async function loadDeploymentTheme(): Promise<void> {
  const origin = deploymentOrigin();
  if (!origin) return;
  const saved = `native_theme_${origin}`;
  const fromDeployment = json(`${origin}/manifest.json`)
    .then((manifest) => {
      const name = themeNameFromManifest(manifest);
      if (name) localStorage.setItem(saved, name);
      return name;
    })
    .catch(() => undefined);
  // The saved name makes the next start fast. A changed theme shows one start later.
  const name =
    localStorage.getItem(saved) ??
    (await Promise.race([
      fromDeployment,
      new Promise<undefined>((done) => setTimeout(done, MANIFEST_WAIT_MS)),
    ]));
  if (!name || name === THEME_CONFIG.id) return;

  const base = `/themes/${name}`;
  try {
    const [variables, metadata] = await Promise.all([
      json(`${base}/theme.json`),
      json(`${base}/manifest.json`),
    ]);
    const localization: Record<string, Record<string, unknown>> = {};
    await Promise.all(
      ["en", "fi", "sv"].map(async (language) => {
        localization[language] = await json(
          `${base}/localization/${language}.json`,
        ).catch(() => ({}));
      }),
    );
    setThemeConfig({
      ...THEME_CONFIG,
      id: name,
      name: (metadata.name as string) ?? name,
      short_name: metadata.short_name as string,
      description: metadata.description as string,
      variables: variables as Record<string, string>,
      metadata,
      localization,
      baseUrl: base,
    });
  } catch {
    // The bundle does not have this theme. Use the theme of the build.
  }
}
