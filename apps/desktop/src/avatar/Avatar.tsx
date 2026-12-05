import { Component, lazy, Suspense, useEffect, useRef, useState, type ReactNode } from "react";
import { gpuAvailable } from "./capability";
import { stateOf, step, START, type AvatarEvent, type Facts } from "./machine";
import { Governor, target, type HostState, type Quality } from "./quality";
import { StaticAvatar, stateWords } from "./Static";

const Holographic = lazy(() => import("./Holographic"));

class Fallback extends Component<{ children: ReactNode; fallback: ReactNode; onError: () => void }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  componentDidCatch() { this.props.onError(); }
  render() { return this.state.failed ? this.props.fallback : this.props.children; }
}

/** Page visibility as a boolean, so a window nobody can see draws nothing. */
export function useHidden(): boolean {
  const [h, setH] = useState(() => document.visibilityState === "hidden");
  useEffect(() => {
    const on = () => setH(document.visibilityState === "hidden");
    document.addEventListener("visibilitychange", on);
    return () => document.removeEventListener("visibilitychange", on);
  }, []);
  return h;
}

/** The facts the avatar shows, advanced by typed events. */
export function useAvatarFacts(events: AvatarEvent[]): Facts {
  const [facts, setFacts] = useState<Facts>(START);
  const seen = useRef(0);
  useEffect(() => {
    if (events.length < seen.current) seen.current = 0;
    const fresh = events.slice(seen.current);
    seen.current = events.length;
    if (fresh.length) setFacts((f) => fresh.reduce(step, f));
  }, [events]);
  return facts;
}

/** Draws the avatar: 3D when the window has a GPU, is visible and the host allows it, otherwise the
 *  still picture. Whatever happens here, the state is also written as text and the voice is not touched. */
export function Avatar(props: {
  facts: Facts; host: HostState | null; reducedMotion: boolean; amplitude?: () => number;
  /** Test seam: pretend the window has (or has not) a GPU. */
  gpu?: boolean;
}) {
  const state = stateOf(props.facts);
  const hidden = useHidden();
  const [gpu] = useState(() => props.gpu ?? gpuAvailable());
  const [lost, setLost] = useState(false);
  const gov = useRef(new Governor(3));
  const want = target(props.host, { gpu: gpu && !lost, hidden, reducedMotion: props.reducedMotion });
  const [quality, setQuality] = useState<Quality>("medium");
  // One reading per host sample (not per render), so recovery takes a few calm samples in a row.
  useEffect(() => {
    if (want !== "paused") setQuality(gov.current.next(want));
  }, [want, props.host]);
  const words = stateWords(state);
  const still = <StaticAvatar state={state} />;
  const draw = want !== "static" && quality !== "static";
  // Tearing the canvas down makes WebGL report a lost context; that is not a failure of the GPU.
  const drawing = useRef(draw);
  drawing.current = draw;
  const lose = () => { if (drawing.current) setLost(true); };
  // The still picture leans a little toward the pointer, which gives it depth. CSS turns this off under reduced motion.
  const lean = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    if (!r.width || !r.height) return;
    const clamp = (v: number) => Math.max(-1, Math.min(1, v));
    e.currentTarget.style.setProperty("--tx", clamp(((e.clientX - r.left) / r.width - 0.5) * 2).toFixed(2));
    e.currentTarget.style.setProperty("--ty", clamp(((e.clientY - r.top) / r.height - 0.5) * 2).toFixed(2));
  };
  const level = (e: React.PointerEvent<HTMLDivElement>) => { e.currentTarget.style.setProperty("--tx", "0"); e.currentTarget.style.setProperty("--ty", "0"); };
  return (
    <div className="avatar" role="img" aria-label={`JARVIS: ${words}`} data-quality={want === "paused" ? "paused" : quality} data-state={state} onPointerMove={lean} onPointerLeave={level}>
      {draw ? (
        <Fallback fallback={still} onError={lose}>
          <Suspense fallback={still}>
            <Holographic state={state} quality={quality as Exclude<Quality, "static">} paused={want === "paused"}
              still={props.reducedMotion || quality === "low"} amplitude={props.amplitude ?? (() => 0)} onLost={lose} />
          </Suspense>
        </Fallback>
      ) : still}
    </div>
  );
}
