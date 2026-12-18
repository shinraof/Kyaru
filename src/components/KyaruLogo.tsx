import { useId } from "react";

export type KyaruLogoVariant = "color" | "mono";

export interface KyaruLogoProps {
  className?: string;
  variant?: KyaruLogoVariant;
  badge?: boolean;
  title?: string;
}

/**
 * Vector logo crafted from the Kyaru plushy's head & face:
 * cat ears with pink interiors & white fur tufts, wide round plushy cheeks,
 * dark slate hair with iconic curved white streak, simple emerald eyes, and smile.
 */
export function KyaruLogo({
  className = "h-11 w-11",
  variant = "color",
  badge = false,
  title = "Kyaru Logo",
}: KyaruLogoProps) {
  const uid = useId().replace(/:/g, "");
  const isMono = variant === "mono";

  const hairId = `${uid}-hair`;
  const hairBackId = `${uid}-hair-back`;
  const skinId = `${uid}-skin`;
  const streakId = `${uid}-streak`;
  const earPinkId = `${uid}-ear-pink`;
  const irisId = `${uid}-iris`;
  const furId = `${uid}-fur`;
  const badgeBgId = `${uid}-badge-bg`;

  const strokeColor = isMono ? "currentColor" : "#252C2F";

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 256 256"
      fill="none"
      role="img"
      aria-label={title}
      className={className}
    >
      <title>{title}</title>
      <defs>
        <linearGradient id={badgeBgId} x1="28" y1="20" x2="228" y2="236" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#3B4278" />
          <stop offset="55%" stopColor="#2B2F56" />
          <stop offset="100%" stopColor="#462F66" />
        </linearGradient>
        <linearGradient id={hairId} x1="128" y1="36" x2="128" y2="218" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#5B676A" />
          <stop offset="55%" stopColor="#485356" />
          <stop offset="100%" stopColor="#374043" />
        </linearGradient>
        <linearGradient id={hairBackId} x1="128" y1="146" x2="128" y2="226" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#3E474A" />
          <stop offset="100%" stopColor="#2D3538" />
        </linearGradient>
        <linearGradient id={skinId} x1="128" y1="88" x2="128" y2="218" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FDE9D7" />
          <stop offset="75%" stopColor="#FADDC4" />
          <stop offset="100%" stopColor="#F3CCA9" />
        </linearGradient>
        <linearGradient id={streakId} x1="92" y1="52" x2="54" y2="216" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#F7F9FB" />
          <stop offset="68%" stopColor="#E9EEF2" />
          <stop offset="100%" stopColor="#D5DDE3" />
        </linearGradient>
        <linearGradient id={earPinkId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#F9C1CF" />
          <stop offset="100%" stopColor="#EB96AD" />
        </linearGradient>
        <linearGradient id={irisId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#457133" />
          <stop offset="100%" stopColor="#B6E179" />
        </linearGradient>
        <linearGradient id={furId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#FFFFFF" />
          <stop offset="100%" stopColor="#DCE3E8" />
        </linearGradient>
      </defs>

      {badge && (
        <rect
          x="8"
          y="8"
          width="240"
          height="240"
          rx="58"
          fill={isMono ? "none" : `url(#${badgeBgId})`}
          stroke={isMono ? "currentColor" : "#7F6AC2"}
          strokeOpacity={isMono ? 0.35 : 0.45}
          strokeWidth={isMono ? 6 : 3}
        />
      )}

      <g transform={badge ? "translate(18 17) scale(0.86)" : undefined}>
        {/* Back hair volume framing wide lower cheeks */}
        <path
          d="M40 156 C24 170 22 198 38 216 C50 228 72 224 84 210 L172 210 C184 224 206 228 218 216 C234 198 232 170 216 156 Z"
          fill={isMono ? "currentColor" : `url(#${hairBackId})`}
          fillOpacity={isMono ? 0.22 : 1}
          stroke={strokeColor}
          strokeWidth="5"
          strokeLinejoin="round"
        />

        {/* Left Cat Ear */}
        <g>
          <path
            d="M46 86 C40 58 44 29 54 20 C65 17 88 33 105 52 L78 88 Z"
            fill={isMono ? "currentColor" : `url(#${hairId})`}
            fillOpacity={isMono ? 0.85 : 1}
            stroke={strokeColor}
            strokeWidth="5"
            strokeLinejoin="round"
          />
          <path
            d="M53 70 C49 50 51 32 56 26 C64 29 74 42 79 58 Z"
            fill={isMono ? "var(--m3-surface-low, #ffffff)" : `url(#${earPinkId})`}
            fillOpacity={isMono ? 0.65 : 1}
          />
          <path
            d="M40 60 C31 63 29 72 34 78 C30 85 36 93 45 93 C51 98 61 95 66 87 C71 78 68 67 59 63 C54 57 46 56 40 60 Z"
            fill={isMono ? "var(--m3-surface-low, #ffffff)" : `url(#${furId})`}
            stroke={strokeColor}
            strokeWidth="4.2"
            strokeLinejoin="round"
          />
        </g>

        {/* Right Cat Ear */}
        <g>
          <path
            d="M210 86 C216 58 212 29 202 20 C191 17 168 33 151 52 L178 88 Z"
            fill={isMono ? "currentColor" : `url(#${hairId})`}
            fillOpacity={isMono ? 0.85 : 1}
            stroke={strokeColor}
            strokeWidth="5"
            strokeLinejoin="round"
          />
          <path
            d="M203 70 C207 50 205 32 200 26 C192 29 182 42 177 58 Z"
            fill={isMono ? "var(--m3-surface-low, #ffffff)" : `url(#${earPinkId})`}
            fillOpacity={isMono ? 0.65 : 1}
          />
          <path
            d="M216 60 C225 63 227 72 222 78 C226 85 220 93 211 93 C205 98 195 95 190 87 C185 78 188 67 197 63 C202 57 210 56 216 60 Z"
            fill={isMono ? "var(--m3-surface-low, #ffffff)" : `url(#${furId})`}
            stroke={strokeColor}
            strokeWidth="4.2"
            strokeLinejoin="round"
          />
        </g>

        {/* Wide, Round Plushy Face */}
        <path
          d="M52 126 C44 158 50 190 76 205 C94 214 112 216 128 216 C144 216 162 214 180 205 C206 190 212 158 204 126 C196 86 168 68 128 68 C88 68 60 86 52 126 Z"
          fill={isMono ? "var(--m3-surface-low, #ffffff)" : `url(#${skinId})`}
          stroke={strokeColor}
          strokeWidth="5"
          strokeLinejoin="round"
        />

        {/* Soft Cheek Blush */}
        {!isMono && (
          <>
            <ellipse cx="68" cy="183" rx="12" ry="6.5" fill="#F29AA4" opacity="0.3" />
            <ellipse cx="188" cy="183" rx="12" ry="6.5" fill="#F29AA4" opacity="0.3" />
          </>
        )}

        {/* Eyebrows */}
        <path
          d="M71 135 Q89 130 105 137"
          stroke={isMono ? "currentColor" : "#232B33"}
          strokeWidth="3.8"
          strokeLinecap="round"
          fill="none"
        />
        <path
          d="M185 135 Q167 130 151 137"
          stroke={isMono ? "currentColor" : "#232B33"}
          strokeWidth="3.8"
          strokeLinecap="round"
          fill="none"
        />

        {/* Simplified Left Eye */}
        <g>
          <ellipse cx="89" cy="161" rx="17" ry="15" fill={isMono ? "none" : "#FBF9F6"} />
          <circle
            cx="89.5"
            cy="161.5"
            r="14.2"
            fill={isMono ? "currentColor" : `url(#${irisId})`}
            fillOpacity={isMono ? 0.85 : 1}
            stroke={isMono ? "currentColor" : "#233220"}
            strokeWidth="2.8"
          />
          {!isMono && <circle cx="89.5" cy="161.5" r="5.6" fill="#284220" />}
          <circle cx="84" cy="155.5" r="4.2" fill={isMono ? "var(--m3-surface-low, #ffffff)" : "#FFFFFF"} />
          <path
            d="M66 155 C73 142 93 140 108 151 C102 148 87 147 75 153 C71 155 68 157 66 155 Z"
            fill={isMono ? "currentColor" : "#232A2E"}
          />
        </g>

        {/* Simplified Right Eye */}
        <g>
          <ellipse cx="167" cy="161" rx="17" ry="15" fill={isMono ? "none" : "#FBF9F6"} />
          <circle
            cx="166.5"
            cy="161.5"
            r="14.2"
            fill={isMono ? "currentColor" : `url(#${irisId})`}
            fillOpacity={isMono ? 0.85 : 1}
            stroke={isMono ? "currentColor" : "#233220"}
            strokeWidth="2.8"
          />
          {!isMono && <circle cx="166.5" cy="161.5" r="5.6" fill="#284220" />}
          <circle cx="161" cy="155.5" r="4.2" fill={isMono ? "var(--m3-surface-low, #ffffff)" : "#FFFFFF"} />
          <path
            d="M190 155 C183 142 163 140 148 151 C154 148 169 147 181 153 C185 155 188 157 190 155 Z"
            fill={isMono ? "currentColor" : "#232A2E"}
          />
        </g>

        {/* Sweet Plushy Smile */}
        <path
          d="M119 192 Q128 201 137 192"
          stroke={isMono ? "currentColor" : "#342C2D"}
          strokeWidth="3.4"
          strokeLinecap="round"
          fill="none"
        />

        {/* Main Hair Crown, Bangs & Wide Side Locks */}
        <path
          d="M128 40
             C78 40 44 68 32 114
             C27 132 25 147 16 160
             C24 163 31 163 36 160
             C37 182 44 201 58 216
             C53 195 52 168 56 144
             C63 130 70 122 76 116
             L80 128
             L93 118
             L106 131
             C120 124 134 117 146 106
             C149 116 149 123 147 129
             C156 120 162 110 165 96
             C178 110 190 126 198 148
             C204 169 202 190 192 205
             C216 190 226 166 226 138
             C226 78 184 40 128 40 Z"
          fill={isMono ? "currentColor" : `url(#${hairId})`}
          fillOpacity={isMono ? 0.92 : 1}
          stroke={strokeColor}
          strokeWidth="5"
          strokeLinejoin="round"
        />

        {/* Subtle Hair Crown Depth Crease */}
        {!isMono && (
          <path d="M127 44 C135 62 150 82 165 96" stroke="#2C3538" strokeWidth="3" strokeLinecap="round" opacity="0.65" />
        )}

        {/* Iconic Curved White Hair Streak */}
        <path
          d="M102 53
             C68 74 42 116 38 162
             C37 186 45 205 58 218
             C53 196 52 172 55 148
             C60 114 78 78 102 53 Z"
          fill={isMono ? "var(--m3-surface-low, #ffffff)" : `url(#${streakId})`}
          stroke={strokeColor}
          strokeWidth="4.2"
          strokeLinejoin="round"
        />
      </g>
    </svg>
  );
}

/**
 * Generates clean, self-contained SVG markup for direct download or clipboard copy.
 */
export function buildStandaloneKyaruSvg({
  variant = "color",
  badge = false,
  monoColor = "#1F2429",
  monoSurface = "#FFFFFF",
}: {
  variant?: KyaruLogoVariant;
  badge?: boolean;
  monoColor?: string;
  monoSurface?: string;
} = {}): string {
  const isMono = variant === "mono";
  const strokeColor = isMono ? monoColor : "#252C2F";

  const badgeMarkup = badge
    ? `  <rect x="8" y="8" width="240" height="240" rx="58" fill="${
        isMono ? "none" : "url(#kyaru-badge-bg)"
      }" stroke="${isMono ? monoColor : "#7F6AC2"}" stroke-opacity="${
        isMono ? "0.35" : "0.45"
      }" stroke-width="${isMono ? "6" : "3"}"/>\n`
    : "";

  const groupOpen = badge ? `  <g transform="translate(18 17) scale(0.86)">\n` : "";
  const groupClose = badge ? `  </g>\n` : "";

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="none">
  <defs>
    <linearGradient id="kyaru-badge-bg" x1="28" y1="20" x2="228" y2="236" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#3B4278"/>
      <stop offset="55%" stop-color="#2B2F56"/>
      <stop offset="100%" stop-color="#462F66"/>
    </linearGradient>
    <linearGradient id="kyaru-hair" x1="128" y1="36" x2="128" y2="218" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#5B676A"/>
      <stop offset="55%" stop-color="#485356"/>
      <stop offset="100%" stop-color="#374043"/>
    </linearGradient>
    <linearGradient id="kyaru-hair-back" x1="128" y1="146" x2="128" y2="226" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#3E474A"/>
      <stop offset="100%" stop-color="#2D3538"/>
    </linearGradient>
    <linearGradient id="kyaru-skin" x1="128" y1="88" x2="128" y2="218" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#FDE9D7"/>
      <stop offset="75%" stop-color="#FADDC4"/>
      <stop offset="100%" stop-color="#F3CCA9"/>
    </linearGradient>
    <linearGradient id="kyaru-streak" x1="92" y1="52" x2="54" y2="216" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#F7F9FB"/>
      <stop offset="68%" stop-color="#E9EEF2"/>
      <stop offset="100%" stop-color="#D5DDE3"/>
    </linearGradient>
    <linearGradient id="kyaru-ear-pink" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#F9C1CF"/>
      <stop offset="100%" stop-color="#EB96AD"/>
    </linearGradient>
    <linearGradient id="kyaru-iris" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#457133"/>
      <stop offset="100%" stop-color="#B6E179"/>
    </linearGradient>
    <linearGradient id="kyaru-fur" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#FFFFFF"/>
      <stop offset="100%" stop-color="#DCE3E8"/>
    </linearGradient>
  </defs>
${badgeMarkup}${groupOpen}  <path d="M40 156 C24 170 22 198 38 216 C50 228 72 224 84 210 L172 210 C184 224 206 228 218 216 C234 198 232 170 216 156 Z" fill="${
    isMono ? monoColor : "url(#kyaru-hair-back)"
  }" fill-opacity="${isMono ? "0.22" : "1"}" stroke="${strokeColor}" stroke-width="5" stroke-linejoin="round"/>
  <path d="M46 86 C40 58 44 29 54 20 C65 17 88 33 105 52 L78 88 Z" fill="${
    isMono ? monoColor : "url(#kyaru-hair)"
  }" fill-opacity="${isMono ? "0.85" : "1"}" stroke="${strokeColor}" stroke-width="5" stroke-linejoin="round"/>
  <path d="M53 70 C49 50 51 32 56 26 C64 29 74 42 79 58 Z" fill="${
    isMono ? monoSurface : "url(#kyaru-ear-pink)"
  }" fill-opacity="${isMono ? "0.65" : "1"}"/>
  <path d="M40 60 C31 63 29 72 34 78 C30 85 36 93 45 93 C51 98 61 95 66 87 C71 78 68 67 59 63 C54 57 46 56 40 60 Z" fill="${
    isMono ? monoSurface : "url(#kyaru-fur)"
  }" stroke="${strokeColor}" stroke-width="4.2" stroke-linejoin="round"/>
  <path d="M210 86 C216 58 212 29 202 20 C191 17 168 33 151 52 L178 88 Z" fill="${
    isMono ? monoColor : "url(#kyaru-hair)"
  }" fill-opacity="${isMono ? "0.85" : "1"}" stroke="${strokeColor}" stroke-width="5" stroke-linejoin="round"/>
  <path d="M203 70 C207 50 205 32 200 26 C192 29 182 42 177 58 Z" fill="${
    isMono ? monoSurface : "url(#kyaru-ear-pink)"
  }" fill-opacity="${isMono ? "0.65" : "1"}"/>
  <path d="M216 60 C225 63 227 72 222 78 C226 85 220 93 211 93 C205 98 195 95 190 87 C185 78 188 67 197 63 C202 57 210 56 216 60 Z" fill="${
    isMono ? monoSurface : "url(#kyaru-fur)"
  }" stroke="${strokeColor}" stroke-width="4.2" stroke-linejoin="round"/>
  <path d="M52 126 C44 158 50 190 76 205 C94 214 112 216 128 216 C144 216 162 214 180 205 C206 190 212 158 204 126 C196 86 168 68 128 68 C88 68 60 86 52 126 Z" fill="${
    isMono ? monoSurface : "url(#kyaru-skin)"
  }" stroke="${strokeColor}" stroke-width="5" stroke-linejoin="round"/>
${
  isMono
    ? ""
    : `  <ellipse cx="68" cy="183" rx="12" ry="6.5" fill="#F29AA4" opacity="0.3"/>
  <ellipse cx="188" cy="183" rx="12" ry="6.5" fill="#F29AA4" opacity="0.3"/>\n`
}  <path d="M71 135 Q89 130 105 137" stroke="${isMono ? monoColor : "#232B33"}" stroke-width="3.8" stroke-linecap="round" fill="none"/>
  <path d="M185 135 Q167 130 151 137" stroke="${isMono ? monoColor : "#232B33"}" stroke-width="3.8" stroke-linecap="round" fill="none"/>
  <ellipse cx="89" cy="161" rx="17" ry="15" fill="${isMono ? "none" : "#FBF9F6"}"/>
  <circle cx="89.5" cy="161.5" r="14.2" fill="${
    isMono ? monoColor : "url(#kyaru-iris)"
  }" fill-opacity="${isMono ? "0.85" : "1"}" stroke="${isMono ? monoColor : "#233220"}" stroke-width="2.8"/>
${isMono ? "" : `  <circle cx="89.5" cy="161.5" r="5.6" fill="#284220"/>\n`}  <circle cx="84" cy="155.5" r="4.2" fill="${
    isMono ? monoSurface : "#FFFFFF"
  }"/>
  <path d="M66 155 C73 142 93 140 108 151 C102 148 87 147 75 153 C71 155 68 157 66 155 Z" fill="${
    isMono ? monoColor : "#232A2E"
  }"/>
  <ellipse cx="167" cy="161" rx="17" ry="15" fill="${isMono ? "none" : "#FBF9F6"}"/>
  <circle cx="166.5" cy="161.5" r="14.2" fill="${
    isMono ? monoColor : "url(#kyaru-iris)"
  }" fill-opacity="${isMono ? "0.85" : "1"}" stroke="${isMono ? monoColor : "#233220"}" stroke-width="2.8"/>
${isMono ? "" : `  <circle cx="166.5" cy="161.5" r="5.6" fill="#284220"/>\n`}  <circle cx="161" cy="155.5" r="4.2" fill="${
    isMono ? monoSurface : "#FFFFFF"
  }"/>
  <path d="M190 155 C183 142 163 140 148 151 C154 148 169 147 181 153 C185 155 188 157 190 155 Z" fill="${
    isMono ? monoColor : "#232A2E"
  }"/>
  <path d="M119 192 Q128 201 137 192" stroke="${isMono ? monoColor : "#342C2D"}" stroke-width="3.4" stroke-linecap="round" fill="none"/>
  <path d="M128 40 C78 40 44 68 32 114 C27 132 25 147 16 160 C24 163 31 163 36 160 C37 182 44 201 58 216 C53 195 52 168 56 144 C63 130 70 122 76 116 L80 128 L93 118 L106 131 C120 124 134 117 146 106 C149 116 149 123 147 129 C156 120 162 110 165 96 C178 110 190 126 198 148 C204 169 202 190 192 205 C216 190 226 166 226 138 C226 78 184 40 128 40 Z" fill="${
    isMono ? monoColor : "url(#kyaru-hair)"
  }" fill-opacity="${isMono ? "0.92" : "1"}" stroke="${strokeColor}" stroke-width="5" stroke-linejoin="round"/>
${isMono ? "" : `  <path d="M127 44 C135 62 150 82 165 96" stroke="#2C3538" stroke-width="3" stroke-linecap="round" opacity="0.65"/>\n`}  <path d="M102 53 C68 74 42 116 38 162 C37 186 45 205 58 218 C53 196 52 172 55 148 C60 114 78 78 102 53 Z" fill="${
    isMono ? monoSurface : "url(#kyaru-streak)"
  }" stroke="${strokeColor}" stroke-width="4.2" stroke-linejoin="round"/>
${groupClose}</svg>`;
}
