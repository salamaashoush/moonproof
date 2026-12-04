import { indigoTheme, neutralTheme } from "@barqjs/arc";

/** Moonproof Midnight Playground chrome: the IDE's type scale and an indigo accent. */
export const THEME = {
  base: neutralTheme,
  accent: indigoTheme,
  radius: "0.375rem",
  scale: "ide",
} as const;
