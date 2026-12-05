/** Whether the Compact server shows its lenses, kept between visits. */
export const SETTINGS = {
  lenses: {
    label: "Circuit lenses",
    description: "Over each exported circuit: call it, and its size once profiled.",
    type: "boolean",
    default: true,
    commands: { on: "Show circuit lenses", off: "Hide circuit lenses" },
  },
} as const;

export function serverSettings(settings: { lenses: boolean }): Record<string, unknown> {
  return { codeLens: { run: settings.lenses } };
}
