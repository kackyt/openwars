import { createTheme, type MantineProviderProps, v8CssVariablesResolver } from "@mantine/core";

/**
 * アプリ全体の Mantine の設定
 * Mantine 9 で既定の角丸と、light・subtle の配色が変わったので、これまでの見た目を保つ。
 */
export const MANTINE_SETTINGS = {
  defaultColorScheme: "dark",
  theme: createTheme({ defaultRadius: "sm" }),
  cssVariablesResolver: v8CssVariablesResolver,
} satisfies Partial<MantineProviderProps>;
