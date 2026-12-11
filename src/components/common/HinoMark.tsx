import { useEffect, useMemo, useRef } from "react";

export interface HinoMarkProps {
  size?: number;
  className?: string;
  /** Enables serene 3D globe-like rotation of the plump Möbius tube */
  animated?: boolean;
}

interface Vec3 {
  x: number;
  y: number;
  z: number;
}

interface TubeSeg {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  z: number;
  width: number;
  depth: number;
}

const SEGMENTS = 56;
// Plump 1.4:1 spherical 3D figure-8 Möbius loop (stays full from every angle)
const AMP_X = 9.8;
const AMP_Y = 7.0;
const AMP_Z = 5.2;
const BASE_STROKE = 2.9;
const FOCAL = 56;
const CENTER = 16;

// Iconic -18° poised tilt (matches the beloved static silhouette)
const HERO_RX = 0.08;
const HERO_RY = 0.0;
const HERO_RZ = -0.31; // ~ -18deg

function loopPoint(u: number): Vec3 {
  return {
    x: AMP_X * Math.sin(u),
    y: AMP_Y * Math.sin(2 * u),
    z: AMP_Z * Math.cos(u),
  };
}

function rotate3D(p: Vec3, rx: number, ry: number, rz: number): Vec3 {
  // 1. Rotate around Y (globe-like spin around vertical axis)
  const cy = Math.cos(ry);
  const sy = Math.sin(ry);
  const x1 = p.x * cy + p.z * sy;
  const z1 = -p.x * sy + p.z * cy;
  const y1 = p.y;

  // 2. Rotate around X (gentle spherical pitch)
  const cx = Math.cos(rx);
  const sx = Math.sin(rx);
  const y2 = y1 * cx - z1 * sx;
  const z2 = y1 * sx + z1 * cx;
  const x2 = x1;

  // 3. Apply poised Z tilt (-18°)
  const cz = Math.cos(rz);
  const sz = Math.sin(rz);
  return {
    x: x2 * cz - y2 * sz,
    y: x2 * sz + y2 * cz,
    z: z2,
  };
}

function lerpCh(a: number, b: number, t: number): number {
  return Math.round(a + (b - a) * t);
}

function shadeDepth(depth: number, dark: boolean): string {
  const t = Math.max(0, Math.min(1, depth));
  // Harmonized warm terracotta-amber ramp: deeper kiln clay in back, warm amber-gold in front
  const lo = dark ? [168, 58, 32] : [162, 54, 28];
  const mid = dark ? [228, 114, 78] : [217, 93, 57];
  const hi = dark ? [252, 224, 180] : [245, 186, 124];

  let r: number;
  let g: number;
  let b: number;
  if (t < 0.5) {
    const k = t * 2;
    r = lerpCh(lo[0], mid[0], k);
    g = lerpCh(lo[1], mid[1], k);
    b = lerpCh(lo[2], mid[2], k);
  } else {
    const k = (t - 0.5) * 2;
    r = lerpCh(mid[0], hi[0], k);
    g = lerpCh(mid[1], hi[1], k);
    b = lerpCh(mid[2], hi[2], k);
  }
  return `rgb(${r},${g},${b})`;
}

function computeTubeSegments(rx: number, ry: number, rz: number): TubeSeg[] {
  const pts: Vec3[] = new Array(SEGMENTS + 1);
  for (let i = 0; i <= SEGMENTS; i++) {
    const u = (i / SEGMENTS) * Math.PI * 2;
    pts[i] = rotate3D(loopPoint(u), rx, ry, rz);
  }

  const segs: TubeSeg[] = new Array(SEGMENTS);
  for (let i = 0; i < SEGMENTS; i++) {
    const a = pts[i];
    const b = pts[i + 1];
    const sa = FOCAL / (FOCAL - a.z);
    const sb = FOCAL / (FOCAL - b.z);
    const avgZ = (a.z + b.z) * 0.5;
    const avgScale = (sa + sb) * 0.5;

    // Emphasize front-vs-back contrast cleanly across z in [-10, +10]
    const depth = Math.max(0, Math.min(1, (avgZ + 7.5) / 15));

    segs[i] = {
      x1: CENTER + a.x * sa,
      y1: CENTER + a.y * sa,
      x2: CENTER + b.x * sb,
      y2: CENTER + b.y * sb,
      z: avgZ,
      width: BASE_STROKE * (0.86 + 0.28 * avgScale),
      depth,
    };
  }

  // Painter's algorithm: farthest segments first so foreground strand crosses cleanly over background
  segs.sort((s1, s2) => s1.z - s2.z);
  return segs;
}

/**
 * Hino Brand Emblem — Plump 3D Tubular Möbius Ring (饱满 3D 莫比乌斯环)
 * Keeps the iconic plump ∞ silhouette at every angle; when `animated` is true
 * (Sidebar Master Anchor), rotates smoothly in 3D space like a floating globe.
 */
export default function HinoMark({
  size = 20,
  className = "",
  animated = false,
}: HinoMarkProps) {
  const lineRefs = useRef<(SVGLineElement | null)[]>([]);

  const initialSegs = useMemo(
    () => computeTubeSegments(HERO_RX, HERO_RY, HERO_RZ),
    [],
  );

  useEffect(() => {
    const isDark = () =>
      typeof document !== "undefined" &&
      document.documentElement.getAttribute("data-theme") === "dark";

    const applySegs = (segs: TubeSeg[], dark: boolean) => {
      for (let i = 0; i < segs.length; i++) {
        const el = lineRefs.current[i];
        if (!el) continue;
        const s = segs[i];
        el.setAttribute("x1", s.x1.toFixed(2));
        el.setAttribute("y1", s.y1.toFixed(2));
        el.setAttribute("x2", s.x2.toFixed(2));
        el.setAttribute("y2", s.y2.toFixed(2));
        el.setAttribute("stroke", shadeDepth(s.depth, dark));
        el.setAttribute("stroke-width", s.width.toFixed(2));
      }
    };

    const reducedMotion =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

    if (!animated || reducedMotion) {
      applySegs(initialSegs, isDark());
      if (typeof MutationObserver === "undefined") return;
      const obs = new MutationObserver(() => {
        applySegs(initialSegs, isDark());
      });
      obs.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ["data-theme"],
      });
      return () => obs.disconnect();
    }

    let rafId = 0;
    let elapsed = 0;
    let lastTime = performance.now();

    const tick = (now: number) => {
      const dt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
      lastTime = now;
      if (!document.hidden) {
        elapsed += dt;
        // Serene globe-like 3D rotation around its tilted axis + subtle spherical pitch nod
        const ry = HERO_RY + elapsed * 0.52;
        const rx = HERO_RX + Math.sin(elapsed * 0.31) * 0.32;
        const rz = HERO_RZ + Math.sin(elapsed * 0.19) * 0.12;
        const segs = computeTubeSegments(rx, ry, rz);
        applySegs(segs, isDark());
      }
      rafId = window.requestAnimationFrame(tick);
    };

    rafId = window.requestAnimationFrame(tick);
    return () => {
      window.cancelAnimationFrame(rafId);
    };
  }, [animated, initialSegs]);

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="none"
      className={`hino-mark ${animated ? "is-animated" : ""} ${className}`.trim()}
      aria-hidden="true"
    >
      {initialSegs.map((s, idx) => (
        <line
          key={idx}
          ref={(el) => {
            lineRefs.current[idx] = el;
          }}
          x1={s.x1.toFixed(2)}
          y1={s.y1.toFixed(2)}
          x2={s.x2.toFixed(2)}
          y2={s.y2.toFixed(2)}
          stroke={shadeDepth(s.depth, false)}
          strokeWidth={s.width.toFixed(2)}
          strokeLinecap="round"
        />
      ))}
    </svg>
  );
}
