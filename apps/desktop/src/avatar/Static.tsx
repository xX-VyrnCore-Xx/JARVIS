import type { AvatarState } from "./machine";

const WORDS: Record<AvatarState, string> = {
  idle: "Ready", listening: "Listening", thinking: "Thinking", speaking: "Speaking", working: "Working", error: "Needs attention",
};
export const stateWords = (s: AvatarState): string => WORDS[s];

const TICKS = Array.from({ length: 72 }, (_, i) => i);
const BARS = Array.from({ length: 36 }, (_, i) => i);
const pt = (r: number, deg: number): [number, number] => [100 + r * Math.cos((deg * Math.PI) / 180), 100 + r * Math.sin((deg * Math.PI) / 180)];
const arc = (r: number, a: number, b: number): string => {
  const [x1, y1] = pt(r, a), [x2, y2] = pt(r, b);
  return `M${x1.toFixed(2)} ${y1.toFixed(2)}A${r} ${r} 0 ${b - a > 180 ? 1 : 0} 1 ${x2.toFixed(2)} ${y2.toFixed(2)}`;
};
const MOTES = Array.from({ length: 14 }, (_, i) => i);
const DOTS = Array.from({ length: 24 }, (_, i) => i);
const BRACKETS = [[8, 8, 1, 1], [192, 8, -1, 1], [8, 192, 1, -1], [192, 192, -1, -1]] as const;
const hex = (r: number): string => Array.from({ length: 6 }, (_, i) => pt(r, i * 60 - 90).map((v) => v.toFixed(2)).join(" ")).join("L");

/** The picture that needs no GPU: a reactor core drawn in layers (tick ring, three arcs with an opening at
 *  the top, a counter-rotating segmented ring, a scanner, a hexagon frame, orbiting points and a pulsing
 *  core). Each layer moves at a speed set by the state, and a still picture is the same drawing with the
 *  motion off. Always available as the fallback; it carries no text, the state is written beside it.
 *  A change of state is marked once by a ring that spreads out and four corner brackets that lock in
 *  (both are drawn again, with `key`, each time the state changes); in thinking and working a ring of
 *  dots runs around the core. */
export function StaticAvatar({ state }: { state: AvatarState }) {
  return (
    <svg className={`reactor reactor-${state}`} data-avatar="static" viewBox="0 0 200 200" aria-hidden="true" focusable="false">
      <defs>
        <radialGradient id="av-glow" cx="50%" cy="50%" r="50%">
          <stop offset="0%" stopColor="currentColor" stopOpacity="0.55" />
          <stop offset="45%" stopColor="currentColor" stopOpacity="0.14" />
          <stop offset="100%" stopColor="currentColor" stopOpacity="0" />
        </radialGradient>
        <radialGradient id="av-body" cx="38%" cy="34%" r="75%">
          <stop offset="0%" stopColor="white" stopOpacity="0.95" />
          <stop offset="40%" stopColor="currentColor" stopOpacity="0.95" />
          <stop offset="100%" stopColor="currentColor" stopOpacity="0.55" />
        </radialGradient>
        <linearGradient id="av-gloss" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="white" stopOpacity="0.5" />
          <stop offset="55%" stopColor="white" stopOpacity="0" />
        </linearGradient>
        <linearGradient id="av-sweep" x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="currentColor" stopOpacity="0" />
          <stop offset="100%" stopColor="currentColor" stopOpacity="0.5" />
        </linearGradient>
      </defs>
      <circle className="av-halo" cx="100" cy="100" r="98" fill="url(#av-glow)" />
      <circle className="av-depth" cx="100" cy="100" r="76" fill="url(#av-glow)" />
      <g className="av-motes">
        {MOTES.map((i) => {
          const [x, y] = pt(40 + ((i * 11) % 52), i * 47);
          return <circle key={i} className="av-mote" style={{ animationDelay: `${i * -0.7}s`, animationDuration: `${6 + (i % 5)}s` }} cx={x.toFixed(2)} cy={y.toFixed(2)} r={0.6 + (i % 3) * 0.35} />;
        })}
      </g>
      <circle key={`burst-${state}`} className="av-burst" cx="100" cy="100" r="96" fill="none" strokeWidth="1.6" />
      <g key={`lock-${state}`} className="av-brackets">
        {BRACKETS.map(([x, y, dx, dy]) => <path key={`${x}-${y}`} d={`M${x + 16 * dx} ${y}L${x} ${y}L${x} ${y + 16 * dy}`} strokeWidth="1.8" strokeLinecap="round" />)}
      </g>
      <g className="av-ticks">
        {TICKS.map((i) => {
          const [x1, y1] = pt(95, i * 5), [x2, y2] = pt(i % 6 === 0 ? 88 : 91.5, i * 5);
          return <line key={i} x1={x1.toFixed(2)} y1={y1.toFixed(2)} x2={x2.toFixed(2)} y2={y2.toFixed(2)} strokeWidth={i % 6 === 0 ? 1.6 : 0.7} />;
        })}
      </g>
      <g className="av-arcs">
        <path d={arc(82, -60, 40)} strokeWidth="3.2" />
        <path d={arc(82, 52, 150)} strokeWidth="3.2" />
        <path d={arc(82, 162, 252)} strokeWidth="3.2" />
      </g>
      <g className="av-segments">
        <circle cx="100" cy="100" r="70" strokeWidth="1.4" strokeDasharray="14 6 3 6" />
        <circle cx="100" cy="100" r="64" strokeWidth="0.6" strokeDasharray="1.5 4" />
      </g>
      <g className="av-bars">
        {BARS.map((i) => {
          const [x1, y1] = pt(58, i * 10), [x2, y2] = pt(58 + 7 + ((i * 7) % 5), i * 10);
          return <line key={i} className="av-bar" style={{ animationDelay: `${(i % 9) * -0.11}s` }} x1={x1.toFixed(2)} y1={y1.toFixed(2)} x2={x2.toFixed(2)} y2={y2.toFixed(2)} strokeWidth="1.8" />;
        })}
      </g>
      <path className="av-sweep" d="M100 100L100 36A64 64 0 0 1 150 56Z" fill="url(#av-sweep)" stroke="none" />
      <g className="av-dots">
        {DOTS.map((i) => {
          const [x, y] = pt(53, i * 15);
          return <circle key={i} className="av-dot" style={{ animationDelay: `${i * -0.09}s` }} cx={x.toFixed(2)} cy={y.toFixed(2)} r="1.3" />;
        })}
      </g>
      <g className="av-frame"><path d={`M${hex(46)}Z`} strokeWidth="1.2" /><path d={`M${hex(36)}Z`} strokeWidth="0.7" /></g>
      <g className="av-orbit av-orbit-1"><circle cx="100" cy="22" r="2.6" /></g>
      <g className="av-orbit av-orbit-2"><circle cx="100" cy="30" r="1.9" /></g>
      <g className="av-orbit av-orbit-3"><circle cx="100" cy="40" r="1.4" /></g>
      <circle className="av-wave av-wave-1" cx="100" cy="100" r="30" fill="none" strokeWidth="1.2" />
      <circle className="av-wave av-wave-2" cx="100" cy="100" r="30" fill="none" strokeWidth="1.2" />
      <circle className="av-core" cx="100" cy="100" r="22" />
      <circle className="av-core-in" cx="100" cy="100" r="10" />
      <path className="av-gloss" d="M84 88A22 22 0 0 1 112 80A26 26 0 0 0 88 100Z" fill="url(#av-gloss)" stroke="none" />
      <g className="av-reflect"><path d={arc(88, -20, 20)} strokeWidth="1" /><path d={arc(88, 160, 200)} strokeWidth="1" /></g>
    </svg>
  );
}
