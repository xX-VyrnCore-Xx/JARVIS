/** When the window talks to made-up data instead of the core: in development at `#demo`, or in the
 *  macOS interface preview build (ADR-034), which has no core and exists only to look at the graphics.
 *  A release build sets neither, so it can never show demo data. */
export function wantsDemo(env: { DEV?: boolean; VITE_PREVIEW?: string }, hash: string): boolean {
  return env.VITE_PREVIEW === "1" || (env.DEV === true && hash === "#demo");
}
