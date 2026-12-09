// Design tokens and themes (REQ-DESIGN-SYSTEM-001). Colors are the only thing a theme changes:
// spacing, radii, type scale and motion are shared, so switching themes cannot move the layout.

export const COLOR_KEYS = [
  "bg", "surface", "raised", "text", "muted", "accent", "onAccent",
  "danger", "warn", "ok", "border", "focus",
] as const;
export type ColorKey = (typeof COLOR_KEYS)[number];
export type Theme = Record<ColorKey, string>;

export const THEMES = {
  dark: {
    bg: "#0a0e14", surface: "#111827", raised: "#172033", text: "#e6edf6", muted: "#9fb0c6",
    accent: "#38bdf8", onAccent: "#04202e", danger: "#ff8a8a", warn: "#fbbf24", ok: "#34d399",
    border: "#5f7699", focus: "#7dd3fc",
  },
  midnight: {
    bg: "#070b1a", surface: "#0d1430", raised: "#141d42", text: "#e8eeff", muted: "#a5b4dc",
    accent: "#22d3ee", onAccent: "#03222a", danger: "#ff8f9a", warn: "#fcd34d", ok: "#4ade80",
    border: "#53669a", focus: "#67e8f9",
  },
  light: {
    bg: "#f4f7fb", surface: "#ffffff", raised: "#e8eef6", text: "#0b1220", muted: "#44546a",
    accent: "#0369a1", onAccent: "#ffffff", danger: "#b42318", warn: "#8a5a00", ok: "#0b6b3a",
    border: "#6b7f99", focus: "#0b5cad",
  },
  contrast: {
    bg: "#000000", surface: "#000000", raised: "#111111", text: "#ffffff", muted: "#d0d0d0",
    accent: "#00e5ff", onAccent: "#000000", danger: "#ff6b6b", warn: "#ffd400", ok: "#3dff8a",
    border: "#ffffff", focus: "#ffff00",
  },
} as const satisfies Record<string, Theme>;
export type ThemeName = keyof typeof THEMES;
export const DEFAULT_THEME: ThemeName = "dark";

/** Shared by every theme. */
export const LAYOUT = {
  "space-1": "0.25rem", "space-2": "0.5rem", "space-3": "0.75rem", "space-4": "1rem", "space-6": "1.5rem",
  "radius": "0.5rem", "font": "system-ui, -apple-system, 'Segoe UI', sans-serif",
  "font-mono": "ui-monospace, 'SF Mono', Menlo, monospace", "motion": "180ms",
} as const;

/** Relative luminance and contrast ratio as defined by WCAG 2.2. */
function lum(hex: string): number {
  const h = hex.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16) / 255)
    .map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
export function contrast(a: string, b: string): number {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

export function isThemeName(x: unknown): x is ThemeName {
  return typeof x === "string" && Object.prototype.hasOwnProperty.call(THEMES, x);
}

export interface Prefs {
  theme: ThemeName;
  /** Text scale, 1 = 100 %. Applied to the root font size; all sizes are in rem. */
  textScale: number;
  reducedMotion: boolean;
  /** Follow the system's light or dark setting instead of the chosen theme (the choice is kept). */
  followSystem: boolean;
}

export const MIN_SCALE = 0.8;
export const MAX_SCALE = 2;

/** Clamp and sanitize whatever was stored: a bad preference must never break the screen. */
export function parsePrefs(raw: unknown, systemReducedMotion: boolean): Prefs {
  const o = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const s = typeof o.textScale === "number" && Number.isFinite(o.textScale) ? o.textScale : 1;
  return {
    theme: isThemeName(o.theme) ? o.theme : DEFAULT_THEME,
    textScale: Math.min(MAX_SCALE, Math.max(MIN_SCALE, s)),
    reducedMotion: typeof o.reducedMotion === "boolean" ? o.reducedMotion : systemReducedMotion,
    followSystem: o.followSystem === true,
  };
}

/** The theme to draw: the chosen one, or light/dark from the system when following it. */
export function effectiveTheme(p: Prefs, systemLight: boolean): ThemeName {
  return p.followSystem ? (systemLight ? "light" : "dark") : p.theme;
}

export const THEME_LABELS: Record<ThemeName, string> = { dark: "Dark", midnight: "Midnight", light: "Light", contrast: "High contrast" };

/** Write the tokens on the root element. */
export function applyPrefs(root: HTMLElement, p: Prefs): void {
  const t: Theme = THEMES[p.theme];
  for (const k of COLOR_KEYS) root.style.setProperty(`--c-${k}`, t[k]);
  for (const [k, v] of Object.entries(LAYOUT)) root.style.setProperty(`--${k}`, v);
  root.style.fontSize = `${p.textScale * 100}%`;
  root.dataset.theme = p.theme;
  root.dataset.motion = p.reducedMotion ? "reduced" : "full";
  root.style.colorScheme = p.theme === "light" ? "light" : "dark";
}
