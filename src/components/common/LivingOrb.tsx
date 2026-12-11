import { useEffect, useRef, useState } from "react";
import { getOrbAccessoryCopy, t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import {
  resolveOrbAccessory,
  useOrbAppearance,
  type OrbAccessoryId,
} from "../../state/orbAppearance";
import OrbAccessoryLayer from "./OrbAccessoryLayer";

export interface LivingOrbProps {
  size?: "xs" | "mini" | "preview" | "dock" | "welcome";
  active?: boolean;
  followCursor?: boolean;
  /** Optional explicit accessory (used by Settings wardrobe thumbnails) */
  accessoryOverride?: OrbAccessoryId;
  className?: string;
}

interface SatellitePose {
  x: number;
  y: number;
  scale: number;
  opacity: number;
  inFront: boolean;
}

const INITIAL_SATS: [SatellitePose, SatellitePose] = [
  { x: 42, y: -16, scale: 1.12, opacity: 0.96, inFront: true },
  { x: -38, y: 20, scale: 0.78, opacity: 0.62, inFront: false },
];

/**
 * Projects a point on a slowly precessing 3D sphere around the orb center
 * so satellites genuinely wrap in front of and behind the entire 3D ball.
 */
function projectSphericalPoint(
  t: number,
  radius: number,
  orbitSpeed: number,
  precessSpeed: number,
  baseTilt: number,
  phase: number,
): SatellitePose {
  const theta = t * orbitSpeed + phase;
  const x0 = Math.cos(theta) * radius;
  const z0 = Math.sin(theta) * radius;

  const tiltX = baseTilt + Math.sin(t * precessSpeed * 0.7 + phase) * 0.42;
  const y1 = -z0 * Math.sin(tiltX);
  const z1 = z0 * Math.cos(tiltX);

  const roll = t * precessSpeed + phase * 0.5;
  const x2 = x0 * Math.cos(roll) - y1 * Math.sin(roll);
  const y2 = x0 * Math.sin(roll) + y1 * Math.cos(roll);

  const depth = z1 / radius;
  const perspective = 1 + depth * 0.34;
  return {
    x: x2,
    y: y2,
    scale: perspective,
    opacity: Math.max(0.32, Math.min(1, 0.72 + depth * 0.32)),
    inFront: z1 >= 0,
  };
}

export default function LivingOrb({
  size = "dock",
  active = false,
  followCursor = true,
  accessoryOverride,
  className = "",
}: LivingOrbProps) {
  const stageRef = useRef<HTMLDivElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const eyesRef = useRef<HTMLDivElement>(null);
  const backAccRef = useRef<HTMLDivElement>(null);
  const frontAccRef = useRef<HTMLDivElement>(null);
  const satARef = useRef<HTMLSpanElement>(null);
  const satBRef = useRef<HTMLSpanElement>(null);

  const activeRef = useRef(active);
  activeRef.current = active;

  const locale = useLocale((s) => s.locale);
  const mode = useOrbAppearance((s) => s.mode);
  const doubleClickCycle = useOrbAppearance((s) => s.doubleClickCycle);
  const cycleNext = useOrbAppearance((s) => s.cycleNext);

  const [hour, setHour] = useState(() => new Date().getHours());
  const [swapToast, setSwapToast] = useState<string | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  const isMini = size === "xs" || size === "mini";
  const isPreview = size === "preview";
  const interactive = !isMini && !isPreview && !accessoryOverride;

  const resolvedAccessory: OrbAccessoryId =
    accessoryOverride ?? resolveOrbAccessory(mode, active, hour);
  const accessoryRef = useRef<OrbAccessoryId>(resolvedAccessory);
  accessoryRef.current = resolvedAccessory;

  // Mutable 60fps spring-physics state (drives DOM refs directly with zero React re-renders)
  const physRef = useRef({
    targetX: 0,
    targetY: 0,
    lastMouseTs: 0,
    hovered: false,
    // Primary head look spring (-1..1)
    lookX: 0,
    lookY: 0,
    velX: 0,
    velY: 0,
    // Secondary accessory lag spring (creates organic inertia/follow-through!)
    lagX: 0,
    lagY: 0,
    lagVelX: 0,
    lagVelY: 0,
    // Jelly squash-and-stretch impulse (triggered on hover, poke click, or outfit swap)
    bounce: 0,
    bounceVel: 0,
    hoverLift: 0,
    // Spontaneous idle curiosity glance target
    idleLookX: 0,
    idleLookY: 0,
    nextGlanceAt: 2.2,
  });

  // Keep contextual "auto" mode synced when the hour rolls over
  useEffect(() => {
    if (!interactive || mode !== "auto" || typeof window === "undefined") return;
    const id = window.setInterval(() => {
      setHour(new Date().getHours());
    }, 60_000);
    return () => window.clearInterval(id);
  }, [interactive, mode]);

  useEffect(() => {
    return () => {
      if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    };
  }, []);

  // Track pointer position into normalized (-1..1) attraction target
  useEffect(() => {
    if (isMini || isPreview || !followCursor || typeof window === "undefined") {
      return;
    }
    const handleMove = (event: MouseEvent) => {
      const el = stageRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      const cx = rect.left + rect.width / 2;
      const cy = rect.top + rect.height / 2;
      const dx = event.clientX - cx;
      const dy = event.clientY - cy;
      const dist = Math.hypot(dx, dy) || 1;
      const reach = size === "welcome" ? 280 : 220;
      const strength = Math.min(1, dist / reach);
      physRef.current.targetX = (dx / dist) * strength;
      physRef.current.targetY = (dy / dist) * strength;
      physRef.current.lastMouseTs = performance.now();
    };
    window.addEventListener("mousemove", handleMove, { passive: true });
    return () => window.removeEventListener("mousemove", handleMove);
  }, [followCursor, isMini, isPreview, size]);

  // Unified 60fps living creature physics loop:
  // 3D head turn + magnetic lean + breathing + jelly poke + multi-layer accessory parallax + 3D satellites
  useEffect(() => {
    if (isMini || isPreview || typeof window === "undefined") return;
    if (
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      return;
    }

    const isWelcome = size === "welcome";
    const satRadius = isWelcome ? 54 : 30;
    const leanPx = isWelcome ? 2.6 : 1.5;
    const eyeShiftX = isWelcome ? 5.2 : 3.0;
    const eyeShiftY = isWelcome ? 4.0 : 2.3;
    const accParallax = isWelcome ? 2.1 : 1.25;

    let rafId = 0;
    let simTime = 0;
    let lastTs = performance.now();

    const tick = (now: number) => {
      const dt = Math.min(0.05, Math.max(0.001, (now - lastTs) / 1000));
      lastTs = now;

      if (!document.hidden) {
        const isActive = activeRef.current;
        // User-locked serene round-orb motion constants (200% amplitude / 220% speed / 135% accessory sway)
        const amp = 2.0;
        const spd = 2.2;
        const accMul = 1.35;

        simTime += dt * (isActive ? 1.55 : 1) * spd;
        const p = physRef.current;

        // Calm, unhurried idle glances when mouse rests (> 3.2s)
        const mouseIdleSec = (now - p.lastMouseTs) / 1000;
        if (mouseIdleSec > 3.2 || !followCursor) {
          if (simTime >= p.nextGlanceAt) {
            const phase = Math.sin(simTime * 1.13) * Math.cos(simTime * 0.67);
            const vertical = Math.sin(simTime * 0.89) * 0.3;
            p.idleLookX = Math.abs(phase) < 0.25 ? 0 : phase * 0.42;
            p.idleLookY = vertical * 0.35;
            p.nextGlanceAt = simTime + 4.8 + ((Math.sin(simTime * 2.1) + 1) * 1.8);
          }
        }

        const useIdle = mouseIdleSec > 3.6 || !followCursor;
        const desiredX = useIdle
          ? p.idleLookX + Math.sin(simTime * 0.48) * 0.08
          : p.targetX;
        const desiredY = useIdle
          ? p.idleLookY + Math.cos(simTime * 0.42) * 0.06
          : p.targetY;

        // Velvety slow spring (floating in warm water, never jittery or hyperactive)
        const stiffness = (isActive ? 20 : 12) * spd;
        const damping = (isActive ? 7.8 : 6.4) * Math.sqrt(Math.max(0.2, spd));
        p.velX += ((desiredX - p.lookX) * stiffness - p.velX * damping) * dt;
        p.velY += ((desiredY - p.lookY) * stiffness - p.velY * damping) * dt;
        p.lookX += p.velX * dt;
        p.lookY += p.velY * dt;

        // Gentle delayed follow-through spring for accessories
        const lagStiff = 10 * spd;
        const lagDamp = 5.6 * Math.sqrt(Math.max(0.2, spd));
        p.lagVelX += ((p.lookX - p.lagX) * lagStiff - p.lagVelX * lagDamp) * dt;
        p.lagVelY += ((p.lookY - p.lagY) * lagStiff - p.lagVelY * lagDamp) * dt;
        p.lagX += p.lagVelX * dt;
        p.lagY += p.lagVelY * dt;

        // Soft buoyant hop spring (uniform round marble bounce, zero jellybean squish)
        p.bounceVel += (-p.bounce * 82 - p.bounceVel * 11) * dt;
        p.bounce += p.bounceVel * dt;

        // Smooth hover lift
        const hoverTarget = p.hovered ? 1 : 0;
        p.hoverLift += (hoverTarget - p.hoverLift) * Math.min(1, dt * 6.5);

        // Slow, peaceful buoyant float — sphere ALWAYS stays a pristine 1:1 round orb
        const bobY =
          Math.sin(simTime * 0.95) * (isWelcome ? 2.4 : 1.4) * amp -
          p.hoverLift * (isWelcome ? 2.0 : 1.2) * Math.max(0.35, amp) -
          Math.max(0, p.bounce) * (isWelcome ? 3.8 : 2.2);
        const swayX = Math.sin(simTime * 0.52) * (isWelcome ? 1.0 : 0.6) * amp;

        // Pure uniform circular scale (no rotateX/rotateY oval flattening, no squash squish)
        const breath =
          1 +
          Math.sin(simTime * (isActive ? 2.8 : 0.95) + 0.5) *
            (isActive ? 0.026 : 0.012);
        const uniformScale = breath * (1 + p.hoverLift * 0.025 + Math.max(0, p.bounce) * 0.035);
        const gentleRoll = (p.lookX * 3.2 + Math.sin(simTime * 0.58) * 1.6) * amp;

        const bodyX = swayX + p.lookX * leanPx * amp;
        const bodyY = bobY + p.lookY * (leanPx * 0.65) * amp;

        if (bodyRef.current) {
          bodyRef.current.style.transform = `translate3d(${bodyX.toFixed(2)}px, ${bodyY.toFixed(2)}px, 0) rotate(${gentleRoll.toFixed(2)}deg) scale(${uniformScale.toFixed(3)})`;
        }

        // Eyes glide smoothly across the round sphere's curved surface
        const ex = p.lookX * eyeShiftX * Math.max(0.25, Math.min(1.5, amp));
        const ey = p.lookY * eyeShiftY * Math.max(0.25, Math.min(1.5, amp)) - p.hoverLift * 0.45;
        if (eyesRef.current) {
          eyesRef.current.style.transform = `translate3d(${ex.toFixed(2)}px, ${ey.toFixed(2)}px, 0)`;
        }

        // Subtle, calm 3D spherical parallax for accessories (moves smoothly with the round orb)
        const acc = accessoryRef.current;
        const inertiaLagX = p.lookX - p.lagX;

        if (backAccRef.current) {
          const bx = -p.lagX * accParallax * 0.65 * accMul;
          const by = -p.lagY * accParallax * 0.48 * accMul - Math.max(0, p.bounce) * (isWelcome ? 1.0 : 0.6);
          const bRot = -inertiaLagX * 6.5 * accMul;
          backAccRef.current.style.transform = `translate3d(${bx.toFixed(2)}px, ${by.toFixed(2)}px, 0) rotate(${bRot.toFixed(2)}deg)`;
        }

        if (frontAccRef.current) {
          if (acc === "glasses") {
            const gx = ex * 1.03;
            const gy = ey * 1.03;
            const gRot = inertiaLagX * 3.5 * accMul;
            frontAccRef.current.style.transform = `translate3d(${gx.toFixed(2)}px, ${gy.toFixed(2)}px, 0) rotate(${gRot.toFixed(2)}deg)`;
          } else {
            const fx = p.lagX * accParallax * 0.85 * accMul;
            const fy = p.lagY * accParallax * 0.6 * accMul - Math.max(0, p.bounce) * (isWelcome ? 1.8 : 1.0);
            const fRot = (-inertiaLagX * 8.5 - p.lagVelX * 1.2) * accMul;
            frontAccRef.current.style.transform = `translate3d(${fx.toFixed(2)}px, ${fy.toFixed(2)}px, 0) rotate(${fRot.toFixed(2)}deg)`;
          }
        }

        // 3D spherical orbiting satellites
        const satA = projectSphericalPoint(simTime, satRadius, 0.92, 0.24, 0.68, 0.4);
        const satB = projectSphericalPoint(
          simTime,
          satRadius * 0.92,
          -0.68,
          0.19,
          1.12,
          2.9,
        );
        if (satARef.current) {
          satARef.current.style.zIndex = satA.inFront ? "4" : "1";
          satARef.current.style.opacity = satA.opacity.toFixed(3);
          satARef.current.style.transform = `translate3d(${satA.x.toFixed(2)}px, ${satA.y.toFixed(2)}px, 0) scale(${satA.scale.toFixed(3)})`;
        }
        if (satBRef.current) {
          satBRef.current.style.zIndex = satB.inFront ? "4" : "1";
          satBRef.current.style.opacity = satB.opacity.toFixed(3);
          satBRef.current.style.transform = `translate3d(${satB.x.toFixed(2)}px, ${satB.y.toFixed(2)}px, 0) scale(${satB.scale.toFixed(3)})`;
        }
      }

      rafId = window.requestAnimationFrame(tick);
    };

    rafId = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(rafId);
  }, [followCursor, isMini, isPreview, size]);

  if (isMini) {
    return (
      <span
        className={`mini-orb ${size === "xs" ? "orb-xs" : ""} ${className}`.trim()}
        aria-hidden="true"
      >
        <span className="mini-orb-eye" />
        <span className="mini-orb-eye" />
      </span>
    );
  }

  const triggerPoke = (strength = 3.2) => {
    const p = physRef.current;
    p.bounceVel += strength;
    p.lagVelX += (Math.random() > 0.5 ? 1 : -1) * (strength * 0.22);
  };

  const handleMouseEnter = () => {
    if (!interactive) return;
    physRef.current.hovered = true;
    physRef.current.bounceVel += 1.4;
  };

  const handleMouseLeave = () => {
    if (!interactive) return;
    physRef.current.hovered = false;
  };

  const handleClick = () => {
    if (!interactive) return;
    triggerPoke(3.2);
  };

  const handleDoubleClick = () => {
    if (!interactive || !doubleClickCycle) return;
    const next = cycleNext(active);
    const meta = getOrbAccessoryCopy(locale, next);
    triggerPoke(5.0);

    setSwapToast(
      next === "none"
        ? t(locale, "orb.toastNone")
        : t(locale, "orb.toastWear", { label: meta.label }),
    );
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setSwapToast(null), 1550);
  };

  const orbSizeClass =
    size === "welcome"
      ? "orb-welcome"
      : size === "preview"
        ? "orb-preview"
        : "";

  return (
    <div
      ref={stageRef}
      className={`orb-sculpture size-${size} ${active ? "is-active" : ""} ${interactive ? "is-interactive" : ""} ${className}`.trim()}
      onMouseEnter={handleMouseEnter}
      onMouseLeave={handleMouseLeave}
      onClick={handleClick}
      onDoubleClick={handleDoubleClick}
      aria-hidden={!interactive || undefined}
    >
      {!isPreview && <div className="orb-aura" />}

      {/* 3D Spherical Orbiting Light Moons (pass seamlessly behind z=1 and in front z=4) */}
      {!isPreview && (
        <>
          <span
            ref={satARef}
            className="orb-satellite sat-amber"
            style={{
              zIndex: INITIAL_SATS[0].inFront ? 4 : 1,
              opacity: INITIAL_SATS[0].opacity,
              transform: `translate3d(${INITIAL_SATS[0].x}px, ${INITIAL_SATS[0].y}px, 0) scale(${INITIAL_SATS[0].scale})`,
            }}
          />
          <span
            ref={satBRef}
            className="orb-satellite sat-gold"
            style={{
              zIndex: INITIAL_SATS[1].inFront ? 4 : 1,
              opacity: INITIAL_SATS[1].opacity,
              transform: `translate3d(${INITIAL_SATS[1].x}px, ${INITIAL_SATS[1].y}px, 0) scale(${INITIAL_SATS[1].scale})`,
            }}
          />
        </>
      )}

      {/* Unified 3D spring-physics body: rear parallax accessories -> glass sphere -> front parallax accessories */}
      <div
        ref={bodyRef}
        className={`orb-body-float ${orbSizeClass} ${active ? "is-active" : ""}`.trim()}
      >
        <div ref={backAccRef} className="orb-acc-depth orb-acc-depth-back">
          <OrbAccessoryLayer accessory={resolvedAccessory} layer="back" />
        </div>

        <div
          className={`living-orb ${orbSizeClass} ${active ? "is-active" : ""}`.trim()}
        >
          <div ref={eyesRef} className="orb-eyes">
            <div className="orb-eye" />
            <div className="orb-eye" />
          </div>
        </div>

        <div ref={frontAccRef} className="orb-acc-depth orb-acc-depth-front">
          <OrbAccessoryLayer accessory={resolvedAccessory} layer="front" />
        </div>
      </div>

      {/* Whisper-subtle transient Easter egg toast when double-clicking to swap */}
      {swapToast && (
        <span className="orb-swap-toast" role="status" aria-live="polite">
          {swapToast}
        </span>
      )}
    </div>
  );
}
