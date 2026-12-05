import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import {
  AdditiveBlending, BufferGeometry, Color, Float32BufferAttribute, type Group, LineBasicMaterial, type LineSegments,
  MeshBasicMaterial, type Mesh, type Points, PointsMaterial, ShaderMaterial, TorusGeometry,
} from "three";
import { clamp01, colorFor, CORE_FRAGMENT, FRAGMENT, MOTION, VERTEX } from "./hologram";
import type { AvatarState } from "./machine";
import { PROFILE, type Quality } from "./quality";

const css = (n: string) => getComputedStyle(document.documentElement).getPropertyValue(n).trim() || "#38bdf8";
const TAU = Math.PI * 2;

/** A fixed pseudo-random sequence, so the particle cloud is the same every time it is drawn. */
function cloud(n: number): Float32Array {
  const out = new Float32Array(n * 3);
  let a = 0x2f6e2b1;
  const rnd = () => { a = (Math.imul(a, 1664525) + 1013904223) >>> 0; return a / 4294967296; };
  for (let i = 0; i < n; i++) {
    const r = 1.38 + rnd() * 0.34, th = rnd() * TAU, ph = Math.acos(2 * rnd() - 1);
    out[i * 3] = r * Math.sin(ph) * Math.cos(th); out[i * 3 + 1] = r * Math.cos(ph); out[i * 3 + 2] = r * Math.sin(ph) * Math.sin(th);
  }
  return out;
}

/** Short marks on a circle (72 by default): the dials around the core. */
function dial(r: number, n = 72): Float32Array {
  const out = new Float32Array(n * 6);
  for (let i = 0; i < n; i++) {
    const a = (i / n) * TAU, long = i % 6 === 0 ? 0.09 : 0.045;
    out.set([Math.cos(a) * r, Math.sin(a) * r, 0, Math.cos(a) * (r - long), Math.sin(a) * (r - long), 0], i * 6);
  }
  return out;
}

function Reactor({ state, amplitude, fps, still, detail }: { state: AvatarState; amplitude: () => number; fps: number; still: boolean; detail: number }) {
  const shell = useRef<Mesh>(null), core = useRef<Mesh>(null), swarm = useRef<Points>(null), dialRef = useRef<LineSegments>(null);
  const a = useRef<Mesh>(null), b = useRef<Mesh>(null), c = useRef<Mesh>(null), root = useRef<Group>(null);
  const burst = useRef<Mesh>(null), dial2 = useRef<LineSegments>(null);
  // A ring spreads out from the core for about a second each time the state changes.
  const burstAt = useRef(-1e9);
  useEffect(() => { burstAt.current = performance.now(); }, [state]);
  const invalidate = useThree((s) => s.invalidate);
  const accent = useMemo(() => new Color(css("--c-accent")), []);
  const parts = useMemo(() => {
    const uniforms = () => ({ uTime: { value: 0 }, uAmp: { value: 0 }, uPulse: { value: 1 }, uColor: { value: accent.clone() } });
    const shellMat = new ShaderMaterial({ vertexShader: VERTEX, fragmentShader: FRAGMENT, transparent: true, wireframe: true, blending: AdditiveBlending, depthWrite: false, uniforms: uniforms() });
    const coreMat = new ShaderMaterial({ vertexShader: VERTEX, fragmentShader: CORE_FRAGMENT, transparent: true, blending: AdditiveBlending, depthWrite: false, uniforms: uniforms() });
    const ring = () => new MeshBasicMaterial({ color: accent.clone(), transparent: true, opacity: 0.85, blending: AdditiveBlending, depthWrite: false });
    const swarmGeo = new BufferGeometry(); swarmGeo.setAttribute("position", new Float32BufferAttribute(cloud(detail >= 12 ? 220 : 90), 3));
    const dialGeo = new BufferGeometry(); dialGeo.setAttribute("position", new Float32BufferAttribute(dial(1.52), 3));
    const dial2Geo = new BufferGeometry(); dial2Geo.setAttribute("position", new Float32BufferAttribute(dial(1.17, 48), 3));
    return {
      shellMat, coreMat, ringA: ring(), ringB: ring(), ringC: ring(),
      geoA: new TorusGeometry(1.26, 0.02, 8, 160, TAU * 0.86), geoB: new TorusGeometry(1.08, 0.014, 8, 128, TAU * 0.62), geoC: new TorusGeometry(1.42, 0.01, 6, 160, TAU * 0.4),
      swarmGeo, swarmMat: new PointsMaterial({ color: accent.clone(), size: 0.026, transparent: true, opacity: 0.9, blending: AdditiveBlending, depthWrite: false, sizeAttenuation: true }),
      dialGeo, dialMat: new LineBasicMaterial({ color: accent.clone(), transparent: true, opacity: 0.55, blending: AdditiveBlending, depthWrite: false }),
      dial2Geo, dial2Mat: new LineBasicMaterial({ color: accent.clone(), transparent: true, opacity: 0.4, blending: AdditiveBlending, depthWrite: false }),
      burstGeo: new TorusGeometry(1, 0.01, 6, 128), burstMat: new MeshBasicMaterial({ color: accent.clone(), transparent: true, opacity: 0, blending: AdditiveBlending, depthWrite: false }),
    };
  }, [accent, detail]);
  useEffect(() => () => {
    parts.shellMat.dispose(); parts.coreMat.dispose(); parts.ringA.dispose(); parts.ringB.dispose(); parts.ringC.dispose();
    parts.geoA.dispose(); parts.geoB.dispose(); parts.geoC.dispose(); parts.swarmGeo.dispose(); parts.swarmMat.dispose(); parts.dialGeo.dispose(); parts.dialMat.dispose();
    parts.dial2Geo.dispose(); parts.dial2Mat.dispose(); parts.burstGeo.dispose(); parts.burstMat.dispose();
  }, [parts]);
  // The frame rate is ours to set: ask for a frame at `fps`, none at all when the picture is still.
  useEffect(() => {
    invalidate();
    if (still) return;
    const id = setInterval(invalidate, 1000 / fps);
    return () => clearInterval(id);
  }, [fps, still, invalidate, state]);
  useFrame((s) => {
    const m = MOTION[state];
    const t = still ? 0 : s.clock.elapsedTime;
    const amp = state === "speaking" ? clamp01(amplitude()) : 0;
    const color = new Color(colorFor(state, css));
    for (const mat of [parts.shellMat, parts.coreMat]) {
      const u = mat.uniforms; u.uTime.value = t; u.uPulse.value = m.pulse; u.uAmp.value = amp; (u.uColor.value as Color).copy(color);
    }
    for (const mat of [parts.ringA, parts.ringB, parts.ringC, parts.swarmMat, parts.dialMat, parts.dial2Mat, parts.burstMat]) mat.color.copy(color);
    const spin = m.spin;
    if (shell.current) { shell.current.rotation.y = still ? 0.4 : t * spin * 0.5; shell.current.rotation.x = still ? 0.2 : Math.sin(t * 0.2) * 0.15; }
    if (core.current) core.current.scale.setScalar(0.46 + (still ? 0 : 0.05 * Math.sin(t * m.pulse)) + 0.16 * amp);
    if (a.current) { a.current.rotation.set(1.2 + (still ? 0 : Math.sin(t * 0.3) * 0.2), 0.1, still ? 0.6 : t * spin * 1.4 + 0.6); }
    if (b.current) { b.current.rotation.set(0.5, still ? 0.8 : t * spin * 1.1, 0.3); }
    if (c.current) { c.current.rotation.set(still ? 1.0 : t * spin * 0.9, 0.4, still ? 1.2 : -t * spin * 1.7); }
    if (swarm.current) { swarm.current.rotation.y = still ? 0.5 : t * (0.06 + spin * 0.12); swarm.current.rotation.x = still ? 0.2 : t * 0.03; }
    if (dialRef.current) { dialRef.current.rotation.z = still ? 0 : t * (0.05 + spin * 0.1); dialRef.current.rotation.x = 1.15; }
    if (dial2.current) { dial2.current.rotation.z = still ? 0 : -t * (0.08 + spin * 0.16); dial2.current.rotation.x = 1.15; }
    if (burst.current) {
      const k = still ? 1 : (performance.now() - burstAt.current) / 1100;
      burst.current.visible = k >= 0 && k < 1;
      if (burst.current.visible) { burst.current.scale.setScalar(0.4 + k * 1.5); parts.burstMat.opacity = 0.85 * (1 - k); }
    }
    if (root.current) root.current.rotation.z = still ? 0 : Math.sin(t * 0.25) * 0.05;
  });
  return (
    <group ref={root}>
      <mesh ref={shell} material={parts.shellMat}><icosahedronGeometry args={[1, detail >= 12 ? 2 : 1]} /></mesh>
      <mesh ref={core} material={parts.coreMat}><icosahedronGeometry args={[1, 3]} /></mesh>
      <mesh ref={a} material={parts.ringA} geometry={parts.geoA} />
      <mesh ref={b} material={parts.ringB} geometry={parts.geoB} />
      <mesh ref={c} material={parts.ringC} geometry={parts.geoC} />
      <lineSegments ref={dialRef} geometry={parts.dialGeo} material={parts.dialMat} />
      <lineSegments ref={dial2} geometry={parts.dial2Geo} material={parts.dial2Mat} />
      <mesh ref={burst} geometry={parts.burstGeo} material={parts.burstMat} visible={false} />
      <points ref={swarm} geometry={parts.swarmGeo} material={parts.swarmMat} />
    </group>
  );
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
      camera={{ position: [0, 0, 3.95], fov: 45 }}
      onCreated={({ gl }) => gl.domElement.addEventListener("webglcontextlost", (e) => { e.preventDefault(); if (alive.current) props.onLost(); })}
    >
      <Reactor state={props.state} amplitude={props.amplitude} fps={p.fps} still={props.still} detail={p.detail} />
    </Canvas>
  );
}
