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
