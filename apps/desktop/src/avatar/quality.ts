// Adaptive quality (REQ-AVATAR-002): the avatar renders less when the machine is under pressure, and
// never touches the voice: audio is not part of this module or of the avatar component tree.

export type Quality = "full" | "medium" | "low" | "static";
export const ORDER: Quality[] = ["static", "low", "medium", "full"]; // worst to best

/** fps: frames per second wanted; dpr: device pixel ratio cap; detail: sphere subdivisions. */
export const PROFILE: Record<Exclude<Quality, "static">, { fps: number; dpr: number; detail: number; antialias: boolean }> = {
  full: { fps: 60, dpr: 2, detail: 24, antialias: true },
  medium: { fps: 30, dpr: 1.5, detail: 12, antialias: false },
  low: { fps: 12, dpr: 1, detail: 4, antialias: false },
};

export interface HostState { level: string; pressure: string; thermal: string }

/** What the host's state allows, before hysteresis. Unknown values are treated as pressure, not as calm. */
export function allowed(h: HostState | null): Quality {
  if (!h) return "medium";
  const calm = (v: string, ok: string[]) => ok.includes(v);
  if (h.level === "PAUSED" || h.pressure === "Critical" || h.thermal === "Critical") return "static";
  if (h.level === "REDUCED" || h.pressure === "Warn" || h.thermal === "Serious") return "low";
  if (!calm(h.pressure, ["Normal"]) || !calm(h.thermal, ["Nominal", "Fair"]) || !calm(h.level, ["NORMAL"])) return "low";
  if (h.thermal === "Fair") return "medium";
  return "full";
}

export interface Conditions { gpu: boolean; hidden: boolean; reducedMotion: boolean }

/** What is drawn now: nothing while hidden, a still picture without a GPU, and at most "low" with
 *  reduced motion (a pose that is redrawn only when the state changes). */
export function target(h: HostState | null, c: Conditions): Quality | "paused" {
  if (c.hidden) return "paused";
  if (!c.gpu) return "static";
  const q = allowed(h);
  return c.reducedMotion && ORDER.indexOf(q) > ORDER.indexOf("low") ? "low" : q;
}

/** Quality goes down at once and up one step after `upAfter` consecutive better readings, so a
 *  machine hovering around a threshold does not make the picture flicker between levels. */
export class Governor {
  private level: Quality = "medium";
  private better = 0;
  constructor(private readonly upAfter = 3) {}
  get current(): Quality { return this.level; }
  next(want: Quality): Quality {
    const [cur, w] = [ORDER.indexOf(this.level), ORDER.indexOf(want)];
    if (w < cur) { this.level = want; this.better = 0; }
    else if (w > cur) {
      this.better += 1;
      if (this.better >= this.upAfter) { this.level = ORDER[cur + 1]; this.better = 0; }
    } else this.better = 0;
    return this.level;
  }
}
