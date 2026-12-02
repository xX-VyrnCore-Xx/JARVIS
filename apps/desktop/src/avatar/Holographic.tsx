import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import { AdditiveBlending, Color, type Mesh, ShaderMaterial } from "three";
import { clamp01, colorFor, FRAGMENT, MOTION, VERTEX } from "./hologram";
import type { AvatarState } from "./machine";
import { PROFILE, type Quality } from "./quality";

const css = (n: string) => getComputedStyle(document.documentElement).getPropertyValue(n).trim() || "#38bdf8";

function Orb({ state, amplitude, fps, still, detail }: { state: AvatarState; amplitude: () => number; fps: number; still: boolean; detail: number }) {
  const mesh = useRef<Mesh>(null);
  const invalidate = useThree((s) => s.invalidate);
  const mat = useMemo(() => new ShaderMaterial({
    vertexShader: VERTEX, fragmentShader: FRAGMENT, transparent: true, wireframe: true, blending: AdditiveBlending, depthWrite: false,
    uniforms: { uTime: { value: 0 }, uAmp: { value: 0 }, uPulse: { value: 1 }, uColor: { value: new Color(css("--c-accent")) } },
  }), []);
  useEffect(() => () => mat.dispose(), [mat]);
  // The frame rate is ours to set: ask for a frame at `fps`, none at all when the picture is still.
  useEffect(() => {
    invalidate();
    if (still) return;
    const id = setInterval(invalidate, 1000 / fps);
    return () => clearInterval(id);
  }, [fps, still, invalidate, state]);
  useFrame((s) => {
    const m = MOTION[state];
    const u = mat.uniforms;
    u.uTime.value = still ? 0 : s.clock.elapsedTime;
    u.uPulse.value = m.pulse;
    u.uAmp.value = state === "speaking" ? clamp01(amplitude()) : 0;
    (u.uColor.value as Color).set(colorFor(state, css));
    if (mesh.current) mesh.current.rotation.y = still ? 0.4 : s.clock.elapsedTime * m.spin;
  });
  return <mesh ref={mesh} material={mat}><icosahedronGeometry args={[1, detail]} /></mesh>;
}

/** The 3D avatar. `quality` picks the frame rate, pixel ratio and detail; `paused` stops drawing. */
export default function Holographic(props: {
  state: AvatarState; quality: Exclude<Quality, "static">; paused: boolean; still: boolean;
  amplitude: () => number; onLost: () => void;
}) {
  const p = PROFILE[props.quality];
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  return (
    <Canvas
      aria-hidden="true" frameloop={props.paused ? "never" : "demand"} dpr={p.dpr}
      gl={{ antialias: p.antialias, alpha: true, powerPreference: props.quality === "full" ? "high-performance" : "low-power" }}
      camera={{ position: [0, 0, 3.2], fov: 45 }}
      onCreated={({ gl }) => gl.domElement.addEventListener("webglcontextlost", (e) => { e.preventDefault(); if (alive.current) props.onLost(); })}
    >
      <Orb state={props.state} amplitude={props.amplitude} fps={p.fps} still={props.still} detail={p.detail} />
    </Canvas>
  );
}
