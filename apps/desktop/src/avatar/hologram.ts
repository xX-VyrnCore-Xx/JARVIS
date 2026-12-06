import type { AvatarState } from "./machine";

export const VERTEX = `
varying vec3 vNormal; varying vec3 vView;
uniform float uTime; uniform float uAmp; uniform float uPulse;
void main() {
  vec3 p = position * (1.0 + 0.04 * sin(uTime * uPulse) + 0.12 * uAmp);
  vec4 mv = modelViewMatrix * vec4(p, 1.0);
  vNormal = normalize(normalMatrix * normal);
  vView = normalize(-mv.xyz);
  gl_Position = projectionMatrix * mv;
}`;

export const FRAGMENT = `
varying vec3 vNormal; varying vec3 vView;
uniform vec3 uColor; uniform float uTime;
void main() {
  float fres = pow(1.0 - abs(dot(normalize(vNormal), normalize(vView))), 2.0);
  float scan = 0.65 + 0.35 * sin(gl_FragCoord.y * 0.6 + uTime * 3.0);
  gl_FragColor = vec4(uColor * (0.25 + fres) * scan, 0.35 + 0.65 * fres);
}`;

/** The inner core: a glowing body brighter toward its center, so it reads as a light source. */
export const CORE_FRAGMENT = `
varying vec3 vNormal; varying vec3 vView;
uniform vec3 uColor; uniform float uTime;
void main() {
  float face = pow(abs(dot(normalize(vNormal), normalize(vView))), 1.4);
  float flicker = 0.92 + 0.08 * sin(uTime * 7.0);
  gl_FragColor = vec4(mix(uColor, vec3(1.0), face * 0.55) * (0.5 + face) * flicker, 0.55 + 0.4 * face);
}`;

/** How each state moves: pulse speed and spin. Procedural, no assets. */
export const MOTION: Record<AvatarState, { pulse: number; spin: number }> = {
  idle: { pulse: 1.2, spin: 0.15 },
  listening: { pulse: 2.2, spin: 0.1 },
  thinking: { pulse: 3.4, spin: 0.6 },
  speaking: { pulse: 4.0, spin: 0.25 },
  working: { pulse: 2.8, spin: 0.9 },
  error: { pulse: 6.0, spin: 0.0 },
};

/** Colors come from the theme tokens, so the avatar follows the theme. */
export function colorFor(state: AvatarState, css: (name: string) => string): string {
  return state === "error" ? css("--c-danger") : css("--c-accent");
}

export function clamp01(x: number): number {
  return Number.isFinite(x) ? Math.min(1, Math.max(0, x)) : 0;
}

/** A soft glow behind the core: a plane that is bright in the middle and fades to nothing at its edge. */
export const HALO_VERTEX = `
varying vec2 vUv;
void main() { vUv = uv; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }`;
export const HALO_FRAGMENT = `
varying vec2 vUv; uniform vec3 uColor; uniform float uTime; uniform float uAmp;
void main() {
  float d = length(vUv - 0.5) * 2.0;
  float g = pow(max(0.0, 1.0 - d), 2.4) * (0.55 + 0.25 * sin(uTime * 1.3) + 0.5 * uAmp);
  gl_FragColor = vec4(uColor * g, g * 0.8);
}`;

/** What the equalizer ring and the core show while a sentence is spoken and no real audio level is
 *  available: a smooth, speech-like envelope (syllables of about 4 Hz, phrases of about 0.5 Hz). */
export function envelope(t: number): number {
  const syll = 0.5 + 0.5 * Math.sin(t * 25.0 + Math.sin(t * 3.1) * 2.0);
  const phrase = 0.55 + 0.45 * Math.sin(t * 3.3);
  return clamp01(0.15 + 0.85 * syll * phrase);
}

/** One bar of the equalizer ring in [0, 1]: `amp` drives it while speaking; listening ripples inward
 *  and outward; thinking sends one bright sweep around the ring; otherwise a quiet breath. */
export function barLevel(state: AvatarState, i: number, n: number, t: number, amp: number): number {
  const k = i / n;
  switch (state) {
    case "speaking": return clamp01(amp * (0.45 + 0.55 * Math.abs(Math.sin(k * 22 + t * 9))));
    case "listening": return clamp01(0.25 + 0.35 * Math.abs(Math.sin(k * 14 - t * 5)) + 0.15 * Math.sin(t * 2 + k * 40));
    case "thinking": { const d = ((k - (t * 0.45) % 1) + 1) % 1; return clamp01(d < 0.18 ? 1 - d / 0.18 : 0.08); }
    case "working": return clamp01(0.15 + 0.3 * Math.abs(Math.sin(k * 8 + t * 3)));
    case "error": return Math.sin(t * 8) > 0 ? 0.5 : 0.08;
    default: return 0.06 + 0.06 * Math.sin(t * 0.9 + k * 12);
  }
}
