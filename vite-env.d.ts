declare module "virtual-theme-config" {
  const theme: Pick<
    import("./src/types/theme").CompleteTheme,
    "id" | "name" | "variables" | "metadata" | "localization"
  > & {
    short_name?: string;
    description?: string;
    baseUrl: string;
  };
  export default theme;
}
