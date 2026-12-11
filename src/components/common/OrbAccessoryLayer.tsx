import { useId } from "react";
import type { OrbAccessoryId } from "../../state/orbAppearance";

export interface OrbAccessoryLayerProps {
  accessory: OrbAccessoryId;
  layer: "back" | "front";
}

/**
 * Handcrafted 3D-shaded SVG accessories on a scale-invariant viewBox (-60..60)
 * where the LivingOrb glass sphere occupies exact radius 34 centered at (0, 0).
 * Split into `back` (z=1) and `front` (z=3) depth passes so rings, ears,
 * headphones, and the astronaut helmet wrap organically around the 3D sphere.
 */
export default function OrbAccessoryLayer({
  accessory,
  layer,
}: OrbAccessoryLayerProps) {
  const uid = useId().replace(/:/g, "");

  if (accessory === "none") return null;

  // Back-pass accessories (rendered behind the orb sphere)
  if (layer === "back") {
    if (accessory === "halo") {
      return (
        <svg
          className="orb-acc-svg orb-acc-back acc-sway-halo"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <g transform="rotate(-7 0 -41)">
            <path
              d="M -22 -41 A 22 5.6 0 0 1 22 -41"
              stroke="#F3C983"
              strokeOpacity="0.58"
              strokeWidth="3.2"
              strokeLinecap="round"
            />
          </g>
        </svg>
      );
    }

    if (accessory === "catears") {
      return (
        <svg
          className="orb-acc-svg orb-acc-back acc-twitch-ears"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`cat-out-${uid}`} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#FFB88A" />
              <stop offset="48%" stopColor="#E16A3F" />
              <stop offset="100%" stopColor="#A93A1A" />
            </linearGradient>
            <linearGradient id={`cat-in-${uid}`} x1="50%" y1="0%" x2="50%" y2="100%">
              <stop offset="0%" stopColor="#FFE9D9" />
              <stop offset="100%" stopColor="#F29E7C" />
            </linearGradient>
          </defs>
          {/* Left amber-glass cat ear */}
          <g transform="rotate(-26 -19 -28)">
            <g className="orb-acc-ear-left">
              <path
                d="M -29 -20 Q -26 -46 -17 -48 Q -9 -46 -7 -21 Z"
                fill={`url(#cat-out-${uid})`}
                stroke="rgba(255,240,224,0.52)"
                strokeWidth="1.1"
              />
              <path
                d="M -24 -23 Q -22 -40 -17.5 -41.5 Q -13 -40 -11.5 -24 Z"
                fill={`url(#cat-in-${uid})`}
                opacity="0.9"
              />
              <path
                d="M -24 -36 Q -21 -44 -17 -45"
                stroke="#FFF5EB"
                strokeOpacity="0.65"
                strokeWidth="1.2"
                strokeLinecap="round"
              />
            </g>
          </g>
          {/* Right amber-glass cat ear */}
          <g transform="rotate(26 19 -28)">
            <g className="orb-acc-ear-right">
              <path
                d="M 7 -21 Q 9 -46 17 -48 Q 26 -46 29 -20 Z"
                fill={`url(#cat-out-${uid})`}
                stroke="rgba(255,240,224,0.45)"
                strokeWidth="1.1"
              />
              <path
                d="M 11.5 -24 Q 13 -40 17.5 -41.5 Q 22 -40 24 -23 Z"
                fill={`url(#cat-in-${uid})`}
                opacity="0.9"
              />
              <path
                d="M 15 -45 Q 19 -44 22 -36"
                stroke="#FFF5EB"
                strokeOpacity="0.55"
                strokeWidth="1.2"
                strokeLinecap="round"
              />
            </g>
          </g>
        </svg>
      );
    }

    if (accessory === "astronaut") {
      return (
        <svg
          className="orb-acc-svg orb-acc-back"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <radialGradient id={`astro-back-${uid}`} cx="50%" cy="46%" r="54%">
              <stop offset="68%" stopColor="rgba(165, 205, 232, 0.05)" />
              <stop offset="92%" stopColor="rgba(186, 218, 240, 0.16)" />
              <stop offset="100%" stopColor="rgba(235, 244, 250, 0.34)" />
            </radialGradient>
          </defs>
          {/* Back interior glass hemisphere */}
          <circle cx="0" cy="-1" r="44" fill={`url(#astro-back-${uid})`} />
          {/* Back titanium neck ring */}
          <path
            d="M -29 29 Q 0 21 29 29"
            stroke="#9C9890"
            strokeWidth="4.2"
            strokeLinecap="round"
          />
        </svg>
      );
    }

    return null;
  }

  // Front-pass accessories (rendered cleanly over the orb sphere)
  switch (accessory) {
    case "crown":
      return (
        <svg
          className="orb-acc-svg orb-acc-front acc-float-crown"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`crown-g-${uid}`} x1="15%" y1="0%" x2="88%" y2="100%">
              <stop offset="0%" stopColor="#FFF0C4" />
              <stop offset="45%" stopColor="#E6B254" />
              <stop offset="100%" stopColor="#B07720" />
            </linearGradient>
          </defs>
          {/* Soft warm golden reflection cast on orb top */}
          <ellipse cx="1.5" cy="-32" rx="10" ry="2.2" fill="rgba(245,196,105,0.42)" />
          <g transform="translate(1.5, -2) rotate(7 0 -41)">
            {/* Recessed rear crown inner band for 3D depth */}
            <path
              d="M -11 -38 L -7 -45 L 0 -40 L 7 -45 L 11 -38 Z"
              fill="#966318"
              opacity="0.72"
            />
            {/* Sculpted front 3-peak matte gold crown */}
            <path
              d="M -13.5 -35.5 L -15 -47.5 L -6.5 -41.5 L 0 -51.5 L 6.5 -41.5 L 15 -47.5 L 13.5 -35.5 Q 0 -32.8 -13.5 -35.5 Z"
              fill={`url(#crown-g-${uid})`}
              stroke="#FFF4D4"
              strokeOpacity="0.65"
              strokeWidth="0.9"
              strokeLinejoin="round"
            />
            {/* Delicate pearl tips */}
            <circle cx="-15" cy="-48.2" r="1.75" fill="#FFF3CF" />
            <circle cx="0" cy="-52.3" r="2.1" fill="#FFF7DF" />
            <circle cx="15" cy="-48.2" r="1.75" fill="#F6D084" />
            {/* Tiny center terracotta jewel */}
            <circle cx="0" cy="-38.8" r="1.5" fill="#D95D39" />
          </g>
        </svg>
      );

    case "beret":
      return (
        <svg
          className="orb-acc-svg orb-acc-front acc-gentle-tilt"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <radialGradient id={`beret-g-${uid}`} cx="34%" cy="24%" r="76%">
              <stop offset="0%" stopColor="#5D554E" />
              <stop offset="52%" stopColor="#35302C" />
              <stop offset="100%" stopColor="#1D1A18" />
            </radialGradient>
            <linearGradient id={`beret-rim-${uid}`} x1="0%" y1="0%" x2="100%" y2="0%">
              <stop offset="0%" stopColor="#26221F" />
              <stop offset="50%" stopColor="#49423B" />
              <stop offset="100%" stopColor="#1D1A18" />
            </linearGradient>
          </defs>
          <g transform="rotate(13 0 -28)">
            {/* Curved contact shadow resting organically on upper orb */}
            <path
              d="M -25 -22.5 Q 0 -29.5 26 -21.5 Q 0 -17.5 -25 -22.5 Z"
              fill="rgba(24, 14, 10, 0.28)"
            />
            {/* Snug wool headband */}
            <path
              d="M -25.5 -24.5 Q 0 -32 25.5 -24.5 Q 24 -20.5 0 -24.5 Q -24 -20.5 -25.5 -24.5 Z"
              fill={`url(#beret-rim-${uid})`}
            />
            {/* Sculpted asymmetric artist beret puff */}
            <path
              d="M -26 -24.5 C -33 -36, -15 -47.5, 4 -46.5 C 24 -45.5, 36 -35.5, 25.5 -24.5 Q 0 -30.8 -26 -24.5 Z"
              fill={`url(#beret-g-${uid})`}
              stroke="rgba(255,244,230,0.16)"
              strokeWidth="0.9"
            />
            {/* Soft fabric specular fold */}
            <path
              d="M -15 -39 C -6 -44, 9 -44, 17 -39"
              stroke="rgba(255,245,235,0.22)"
              strokeWidth="2.1"
              strokeLinecap="round"
            />
            {/* Cute beret top stem nib */}
            <path
              d="M 2 -46.2 Q 4 -51.5 7.5 -52.5"
              stroke="#2C2824"
              strokeWidth="2.6"
              strokeLinecap="round"
            />
          </g>
        </svg>
      );

    case "glasses":
      return (
        <svg
          className="orb-acc-svg orb-acc-front"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`gold-rim-${uid}`} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#FFF0C8" />
              <stop offset="50%" stopColor="#DFAD52" />
              <stop offset="100%" stopColor="#A97422" />
            </linearGradient>
          </defs>
          <g className="orb-acc-glasses-track">
            {/* Delicate side temple hints curving around sphere */}
            <path
              d="M -19.2 -1 L -26.5 -2.6 M 19.2 -1 L 26.5 -2.6"
              stroke={`url(#gold-rim-${uid})`}
              strokeWidth="1.5"
              strokeLinecap="round"
              opacity="0.85"
            />
            {/* Left round wire lens */}
            <circle
              cx="-10.2"
              cy="0"
              r="8.8"
              fill="rgba(255, 250, 240, 0.13)"
              stroke={`url(#gold-rim-${uid})`}
              strokeWidth="1.85"
            />
            {/* Right round wire lens */}
            <circle
              cx="10.2"
              cy="0"
              r="8.8"
              fill="rgba(255, 250, 240, 0.13)"
              stroke={`url(#gold-rim-${uid})`}
              strokeWidth="1.85"
            />
            {/* Arched vintage nose bridge */}
            <path
              d="M -1.5 -0.8 Q 0 -3.2 1.5 -0.8"
              stroke={`url(#gold-rim-${uid})`}
              strokeWidth="1.75"
              strokeLinecap="round"
            />
            {/* Subtle diagonal glass lens glints */}
            <path
              d="M -14.2 -4.6 L -10.8 -1.2 M 6.2 -4.6 L 9.6 -1.2"
              stroke="#FFFFFF"
              strokeOpacity="0.48"
              strokeWidth="1.4"
              strokeLinecap="round"
            />
          </g>
        </svg>
      );

    case "halo":
      return (
        <svg
          className="orb-acc-svg orb-acc-front acc-sway-halo"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`halo-f-${uid}`} x1="0%" y1="0%" x2="100%" y2="0%">
              <stop offset="0%" stopColor="#F2BC6D" />
              <stop offset="50%" stopColor="#FFF7E2" />
              <stop offset="100%" stopColor="#F2BC6D" />
            </linearGradient>
          </defs>
          <g transform="rotate(-7 0 -41)">
            {/* Soft luminous aura halo */}
            <path
              d="M 22 -41 A 22 5.6 0 0 1 -22 -41"
              stroke="rgba(255, 232, 178, 0.45)"
              strokeWidth="6.2"
              strokeLinecap="round"
            />
            {/* Crisp glass-gold front ring */}
            <path
              d="M 22 -41 A 22 5.6 0 0 1 -22 -41"
              stroke={`url(#halo-f-${uid})`}
              strokeWidth="3.0"
              strokeLinecap="round"
            />
          </g>
        </svg>
      );

    case "sprout":
      return (
        <svg
          className="orb-acc-svg orb-acc-front acc-sway-sprout"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`leaf-r-${uid}`} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#A9DEB8" />
              <stop offset="55%" stopColor="#62A87D" />
              <stop offset="100%" stopColor="#3B7251" />
            </linearGradient>
            <linearGradient id={`leaf-l-${uid}`} x1="100%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#B8E6C5" />
              <stop offset="60%" stopColor="#6BB085" />
              <stop offset="100%" stopColor="#427B58" />
            </linearGradient>
          </defs>
          {/* Soft stem base dimple shadow */}
          <ellipse cx="0" cy="-33.2" rx="4.2" ry="1.4" fill="rgba(90, 35, 18, 0.24)" />
          {/* Curved celadon stem */}
          <path
            d="M 0 -33.2 Q -1.2 -41.5 0.5 -46.5"
            stroke="#569B71"
            strokeWidth="2.5"
            strokeLinecap="round"
          />
          {/* Right main celadon leaf */}
          <path
            d="M 0.5 -45.5 C 5 -53.5, 16.5 -53.5, 18 -44.5 C 12 -39.5, 4.5 -40.5, 0.5 -45.5 Z"
            fill={`url(#leaf-r-${uid})`}
            stroke="rgba(240,255,245,0.45)"
            strokeWidth="0.7"
          />
          <path
            d="M 2.5 -45.2 Q 9 -47.2 14.5 -45.2"
            stroke="rgba(235,255,242,0.55)"
            strokeWidth="0.9"
            strokeLinecap="round"
          />
          {/* Left companion celadon leaf */}
          <path
            d="M 0 -44 C -4.5 -51.5, -14 -50.5, -14.5 -43 C -9.5 -39, -3.5 -40, 0 -44 Z"
            fill={`url(#leaf-l-${uid})`}
            stroke="rgba(240,255,245,0.45)"
            strokeWidth="0.7"
          />
          <path
            d="M -2 -43.8 Q -7 -45.5 -11.5 -43.8"
            stroke="rgba(235,255,242,0.5)"
            strokeWidth="0.85"
            strokeLinecap="round"
          />
        </svg>
      );

    case "headphones":
      return (
        <svg
          className="orb-acc-svg orb-acc-front"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`hp-band-${uid}`} x1="0%" y1="0%" x2="100%" y2="0%">
              <stop offset="0%" stopColor="#9D968C" />
              <stop offset="32%" stopColor="#ECE7DE" />
              <stop offset="50%" stopColor="#FFFDF9" />
              <stop offset="72%" stopColor="#CFC8BC" />
              <stop offset="100%" stopColor="#8E877D" />
            </linearGradient>
            <linearGradient id={`hp-cup-${uid}`} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#6C5242" />
              <stop offset="55%" stopColor="#46342A" />
              <stop offset="100%" stopColor="#2A1F19" />
            </linearGradient>
          </defs>
          {/* Sleek brushed warm-silver headband arching around the upper sphere */}
          <path
            d="M -37.5 -2 C -38.5 -27.5, -22 -41.5, 0 -41.5 C 22 -41.5, 38.5 -27.5, 37.5 -2"
            stroke={`url(#hp-band-${uid})`}
            strokeWidth="3.6"
            strokeLinecap="round"
          />
          {/* Soft leather crown pad */}
          <path
            d="M -13 -39.5 Q 0 -42.8 13 -39.5"
            stroke="#46342A"
            strokeWidth="4.4"
            strokeLinecap="round"
          />
          {/* Subtle earcup contact shadows on sphere sides */}
          <ellipse cx="-32.5" cy="3" rx="3.2" ry="9.5" fill="rgba(40, 18, 10, 0.22)" />
          <ellipse cx="32.5" cy="3" rx="3.2" ry="9.5" fill="rgba(40, 18, 10, 0.22)" />
          {/* Left sculpted caramel-leather earcup */}
          <rect
            x="-41.5"
            y="-7.5"
            width="9.5"
            height="21"
            rx="4.75"
            fill={`url(#hp-cup-${uid})`}
            stroke="#E5DDD2"
            strokeOpacity="0.65"
            strokeWidth="1.2"
          />
          <rect x="-42.6" y="-2.5" width="2.4" height="11" rx="1.2" fill="#DFB26A" />
          {/* Right sculpted caramel-leather earcup */}
          <rect
            x="32"
            y="-7.5"
            width="9.5"
            height="21"
            rx="4.75"
            fill={`url(#hp-cup-${uid})`}
            stroke="#E5DDD2"
            strokeOpacity="0.55"
            strokeWidth="1.2"
          />
          <rect x="40.2" y="-2.5" width="2.4" height="11" rx="1.2" fill="#C9984D" />
        </svg>
      );

    case "nightcap":
      return (
        <svg
          className="orb-acc-svg orb-acc-front"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={`cap-g-${uid}`} x1="15%" y1="10%" x2="90%" y2="85%">
              <stop offset="0%" stopColor="#4F5E90" />
              <stop offset="52%" stopColor="#2E385C" />
              <stop offset="100%" stopColor="#1B223B" />
            </linearGradient>
            <linearGradient id={`cuff-g-${uid}`} x1="0%" y1="0%" x2="100%" y2="0%">
              <stop offset="0%" stopColor="#EAE3D6" />
              <stop offset="48%" stopColor="#FFFBF4" />
              <stop offset="100%" stopColor="#DDD5C6" />
            </linearGradient>
          </defs>
          {/* Curved brow contact shadow */}
          <path
            d="M -27 -20 Q -1 -28 24 -21 Q -1 -16 -27 -20 Z"
            fill="rgba(18, 16, 30, 0.28)"
          />
          {/* Soft drooping midnight-indigo velvet cap */}
          <path
            d="M -25 -23 C -23 -43, -4 -52, 13 -45 C 24 -40.5, 31 -32.5, 34 -24 C 28 -25.5, 22 -29, 17 -32 C 13 -28, 22 -24, 22 -23 Q 0 -30 -25 -23 Z"
            fill={`url(#cap-g-${uid})`}
            stroke="rgba(220,230,255,0.2)"
            strokeWidth="0.85"
          />
          {/* Subtle tiny embroidery crescent & sparkle on cap */}
          <circle cx="-4" cy="-38" r="1.2" fill="#F8D88A" opacity="0.85" />
          <circle cx="8" cy="-40.5" r="0.9" fill="#FFF3CF" opacity="0.7" />
          {/* Plush warm-cream fleece brim */}
          <path
            d="M -26.5 -22.5 Q -1 -31.5 23.5 -23.5"
            stroke={`url(#cuff-g-${uid})`}
            strokeWidth="6.4"
            strokeLinecap="round"
          />
          {/* Dangling golden star swinging gently from cap tip */}
          <g className="acc-swing-star">
            <line
              x1="33.5"
              y1="-24"
              x2="35.5"
              y2="-14.5"
              stroke="#E9C26D"
              strokeWidth="1.1"
              strokeLinecap="round"
            />
            <path
              d="M 35.5 -16.8 L 36.9 -13.2 L 40.5 -12.0 L 36.9 -10.8 L 35.5 -7.2 L 34.1 -10.8 L 30.5 -12.0 L 34.1 -13.2 Z"
              fill="#FCE29C"
              stroke="#D89F3C"
              strokeWidth="0.6"
            />
          </g>
        </svg>
      );

    case "catears":
      // Main amber ears sit organically in the back pass; front pass adds soft inner crown glow integration
      return (
        <svg
          className="orb-acc-svg orb-acc-front"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <path
            d="M -23 -25 Q -16 -32 -10 -31"
            stroke="rgba(255, 226, 200, 0.36)"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
          <path
            d="M 10 -31 Q 16 -32 23 -25"
            stroke="rgba(255, 226, 200, 0.28)"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </svg>
      );

    case "astronaut":
      return (
        <svg
          className="orb-acc-svg orb-acc-front acc-shimmer-helmet"
          viewBox="-60 -60 120 120"
          fill="none"
          aria-hidden="true"
        >
          <defs>
            <radialGradient id={`visor-glass-${uid}`} cx="32%" cy="24%" r="72%">
              <stop offset="0%" stopColor="rgba(255, 255, 255, 0.28)" />
              <stop offset="48%" stopColor="rgba(255, 255, 255, 0.02)" />
              <stop offset="82%" stopColor="rgba(182, 222, 245, 0.08)" />
              <stop offset="100%" stopColor="rgba(255, 248, 238, 0.44)" />
            </radialGradient>
            <linearGradient id={`collar-g-${uid}`} x1="0%" y1="0%" x2="100%" y2="0%">
              <stop offset="0%" stopColor="#CFCAC0" />
              <stop offset="35%" stopColor="#FAF7F0" />
              <stop offset="68%" stopColor="#E6E1D6" />
              <stop offset="100%" stopColor="#B8B2A6" />
            </linearGradient>
          </defs>
          {/* Crystal-clear spherical space helmet dome */}
          <circle
            cx="0"
            cy="-1"
            r="44"
            fill={`url(#visor-glass-${uid})`}
            stroke="rgba(248, 245, 238, 0.78)"
            strokeWidth="2.1"
          />
          {/* Crisp inner glass refraction ring */}
          <circle
            cx="0"
            cy="-1"
            r="41.8"
            stroke="rgba(170, 214, 240, 0.32)"
            strokeWidth="0.9"
          />
          {/* Iconic upper-left curved glass window highlight */}
          <path
            d="M -31 -21 A 37 37 0 0 1 -6 -37"
            stroke="rgba(255, 255, 255, 0.76)"
            strokeWidth="3.6"
            strokeLinecap="round"
          />
          <circle cx="-33.5" cy="-14.5" r="1.7" fill="rgba(255,255,255,0.68)" />
          {/* Side helmet hinge pods */}
          <rect
            x="-46.8"
            y="-4.5"
            width="4.5"
            height="10.5"
            rx="2.2"
            fill="#EAE5DB"
            stroke="#ACA69B"
            strokeWidth="0.9"
          />
          <rect
            x="42.3"
            y="-4.5"
            width="4.5"
            height="10.5"
            rx="2.2"
            fill="#DCD7CC"
            stroke="#9E988D"
            strokeWidth="0.9"
          />
          {/* Sculpted matte warm-ivory & titanium space suit collar */}
          <path
            d="M -31 28.5 Q 0 38.5 31 28.5 L 28.5 35.5 Q 0 45 -28.5 35.5 Z"
            fill={`url(#collar-g-${uid})`}
            stroke="#9C968B"
            strokeOpacity="0.65"
            strokeWidth="1.0"
            strokeLinejoin="round"
          />
          {/* Tiny mission status LEDs on the collar */}
          <circle cx="-7.5" cy="36.2" r="1.45" fill="#D95D39" />
          <circle cx="0" cy="37.4" r="1.45" fill="#5CA87E" />
          <rect x="6" y="35.1" width="5.5" height="2.1" rx="1" fill="#8C867C" />
        </svg>
      );
  }
}
