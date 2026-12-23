import type { SystemThemePalette } from "../services/types";

export type KyaruThemeId = "kyaru-light" | "kyaru-dark" | "noctalia";
export type ThemeMode = "dark" | "light";

export interface M3TokenMap {
  "--m3-primary": string;
  "--m3-on-primary": string;
  "--m3-primary-container": string;
  "--m3-on-primary-container": string;
  "--m3-secondary": string;
  "--m3-secondary-container": string;
  "--m3-on-secondary-container": string;
  "--m3-tertiary": string;
  "--m3-tertiary-container": string;
  "--m3-surface-dim": string;
  "--m3-surface-lowest": string;
  "--m3-surface-low": string;
  "--m3-surface": string;
  "--m3-surface-high": string;
  "--m3-surface-highest": string;
  "--m3-on-surface": string;
  "--m3-on-surface-variant": string;
  "--m3-outline-variant": string;
  "--m3-error": string;
  "--m3-success": string;
  "--m3-warning": string;
}

export interface KyaruThemeDefinition {
  id: KyaruThemeId;
  mode: ThemeMode;
  name: string;
  swatches: [string, string, string, string, string];
  seedHex: string;
  secondaryHex: string;
  tokens: M3TokenMap;
}

export const KYARU_THEMES: Record<
  Exclude<KyaruThemeId, "noctalia">,
  KyaruThemeDefinition
> = {
  "kyaru-light": {
    id: "kyaru-light",
    mode: "light",
    name: "kyaru-light",
    swatches: ["#fcf8fe", "#a332c2", "#b37424", "#5d5ac2", "#2c8a56"],
    seedHex: "#a332c2",
    secondaryHex: "#b37424",
    tokens: {
      "--m3-primary": "#a332c2",
      "--m3-on-primary": "#ffffff",
      "--m3-primary-container": "#f4d6fa",
      "--m3-on-primary-container": "#4a0e5e",
      "--m3-secondary": "#b37424",
      "--m3-secondary-container": "#fbf0d9",
      "--m3-on-secondary-container": "#523208",
      "--m3-tertiary": "#5d5ac2",
      "--m3-tertiary-container": "#e5e4fc",
      "--m3-surface-dim": "#efe4f5",
      "--m3-surface-lowest": "#ffffff",
      "--m3-surface-low": "#fcf8fe",
      "--m3-surface": "#f6eefa",
      "--m3-surface-high": "#efe2f5",
      "--m3-surface-highest": "#e5d2ee",
      "--m3-on-surface": "#261933",
      "--m3-on-surface-variant": "#5d4b70",
      "--m3-outline-variant": "#d5c0e2",
      "--m3-error": "#c4295b",
      "--m3-success": "#2c8a56",
      "--m3-warning": "#7c2d12",
    },
  },
  "kyaru-dark": {
    id: "kyaru-dark",
    mode: "dark",
    name: "kyaru-dark",
    swatches: ["#1a1e30", "#c2a6ee", "#e26e9a", "#dfc178", "#7fd670"],
    seedHex: "#c2a6ee",
    secondaryHex: "#e26e9a",
    tokens: {
      "--m3-primary": "#c2a6ee",
      "--m3-on-primary": "#1f1236",
      "--m3-primary-container": "#423166",
      "--m3-on-primary-container": "#efe3ff",
      "--m3-secondary": "#e26e9a",
      "--m3-secondary-container": "#50233d",
      "--m3-on-secondary-container": "#ffd8e8",
      "--m3-tertiary": "#dfc178",
      "--m3-tertiary-container": "#44381e",
      "--m3-surface-dim": "#0e1019",
      "--m3-surface-lowest": "#141724",
      "--m3-surface-low": "#1a1e30",
      "--m3-surface": "#22273d",
      "--m3-surface-high": "#2b314d",
      "--m3-surface-highest": "#363e5f",
      "--m3-on-surface": "#f1eef7",
      "--m3-on-surface-variant": "#b0b4cc",
      "--m3-outline-variant": "#444c6e",
      "--m3-error": "#f06a8a",
      "--m3-success": "#7fd670",
      "--m3-warning": "#e6bf6a",
    },
  },
};

export const KYARU_THEME_LIST: KyaruThemeDefinition[] = [
  KYARU_THEMES["kyaru-light"],
  KYARU_THEMES["kyaru-dark"],
];

export function getKyaruThemeTokens(
  themeId: Exclude<KyaruThemeId, "noctalia">,
): M3TokenMap {
  return { ...KYARU_THEMES[themeId].tokens };
}

export function resolveThemeTokens(
  themeId: KyaruThemeId,
  systemPalette?: SystemThemePalette | null,
): M3TokenMap {
  if (themeId === "noctalia") {
    const mode: ThemeMode = systemPalette?.mode === "light" ? "light" : "dark";
    const fallback = KYARU_THEMES[mode === "light" ? "kyaru-light" : "kyaru-dark"];
    return generateM3Tokens({
      seedHex: systemPalette?.primary ?? fallback.seedHex,
      secondaryHex: systemPalette?.secondary ?? fallback.secondaryHex,
      mode,
      systemPalette,
      useSystemSurface: systemPalette?.source === "noctalia",
    });
  }
  return getKyaruThemeTokens(themeId);
}

interface Hsl {
  h: number;
  s: number;
  l: number;
}

export function parseHex(hex: string): [number, number, number] {
  const clean = hex.trim().replace(/^#/, "");
  if (clean.length !== 6) {
    return [194, 166, 238];
  }
  const r = Number.parseInt(clean.slice(0, 2), 16);
  const g = Number.parseInt(clean.slice(2, 4), 16);
  const b = Number.parseInt(clean.slice(4, 6), 16);
  if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) {
    return [194, 166, 238];
  }
  return [r, g, b];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  return `#${[clamp(r), clamp(g), clamp(b)]
    .map((v) => v.toString(16).padStart(2, "0"))
    .join("")}`;
}

export function rgbToHsl(r: number, g: number, b: number): Hsl {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) {
    return { h: 0, s: 0, l };
  }
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) {
    h = (gn - bn) / d + (gn < bn ? 6 : 0);
  } else if (max === gn) {
    h = (bn - rn) / d + 2;
  } else {
    h = (rn - gn) / d + 4;
  }
  return { h: (h / 6) * 360, s, l };
}

export function hslToHex(h: number, s: number, l: number): string {
  const hue = ((h % 360) + 360) % 360;
  const sat = Math.max(0, Math.min(1, s));
  const lig = Math.max(0, Math.min(1, l));
  const c = (1 - Math.abs(2 * lig - 1)) * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = lig - c / 2;
  let rp = 0;
  let gp = 0;
  let bp = 0;
  if (hue < 60) {
    rp = c;
    gp = x;
  } else if (hue < 120) {
    rp = x;
    gp = c;
  } else if (hue < 180) {
    gp = c;
    bp = x;
  } else if (hue < 240) {
    gp = x;
    bp = c;
  } else if (hue < 300) {
    rp = x;
    bp = c;
  } else {
    rp = c;
    bp = x;
  }
  return rgbToHex((rp + m) * 255, (gp + m) * 255, (bp + m) * 255);
}

function mixHex(hexA: string, hexB: string, weightB: number): string {
  const [r1, g1, b1] = parseHex(hexA);
  const [r2, g2, b2] = parseHex(hexB);
  const w = Math.max(0, Math.min(1, weightB));
  return rgbToHex(r1 * (1 - w) + r2 * w, g1 * (1 - w) + g2 * w, b1 * (1 - w) + b2 * w);
}

export function generateM3Tokens(opts: {
  seedHex: string;
  secondaryHex?: string | null;
  mode: ThemeMode;
  systemPalette?: SystemThemePalette | null;
  useSystemSurface?: boolean;
}): M3TokenMap {
  const [r, g, b] = parseHex(opts.seedHex);
  const hsl = rgbToHsl(r, g, b);
  const secHsl = opts.secondaryHex
    ? rgbToHsl(...parseHex(opts.secondaryHex))
    : { h: (hsl.h + 38) % 360, s: Math.min(0.75, Math.max(0.35, hsl.s)), l: 0.72 };
  const tertHue = (hsl.h + 115) % 360;

  if (opts.mode === "dark") {
    const neutralSat = Math.min(0.24, Math.max(0.08, hsl.s * 0.25));
    const baseDark =
      opts.useSystemSurface && opts.systemPalette?.surface
        ? mixHex(opts.systemPalette.surface, hslToHex(hsl.h, neutralSat, 0.06), 0.35)
        : hslToHex(hsl.h, neutralSat, 0.06);
    const primary = hslToHex(hsl.h, Math.max(0.68, Math.min(0.95, hsl.s)), 0.76);
    const secondary = hslToHex(secHsl.h, Math.max(0.45, Math.min(0.85, secHsl.s)), 0.76);
    const tertiary = hslToHex(tertHue, 0.62, 0.74);

    return {
      "--m3-primary": primary,
      "--m3-on-primary": hslToHex(hsl.h, 0.65, 0.14),
      "--m3-primary-container": hslToHex(hsl.h, Math.max(0.4, hsl.s * 0.7), 0.24),
      "--m3-on-primary-container": hslToHex(hsl.h, 0.85, 0.9),
      "--m3-secondary": secondary,
      "--m3-secondary-container": hslToHex(secHsl.h, 0.38, 0.22),
      "--m3-on-secondary-container": hslToHex(secHsl.h, 0.75, 0.89),
      "--m3-tertiary": tertiary,
      "--m3-tertiary-container": hslToHex(tertHue, 0.38, 0.22),
      "--m3-surface-dim": mixHex(baseDark, "#000000", 0.35),
      "--m3-surface-lowest": mixHex(baseDark, "#000000", 0.15),
      "--m3-surface-low": mixHex(baseDark, hslToHex(hsl.h, neutralSat, 0.13), 0.55),
      "--m3-surface": mixHex(baseDark, hslToHex(hsl.h, neutralSat, 0.16), 0.62),
      "--m3-surface-high": mixHex(baseDark, hslToHex(hsl.h, neutralSat, 0.2), 0.72),
      "--m3-surface-highest": mixHex(baseDark, hslToHex(hsl.h, neutralSat, 0.26), 0.78),
      "--m3-on-surface":
        opts.useSystemSurface && opts.systemPalette?.onSurface
          ? opts.systemPalette.onSurface
          : hslToHex(hsl.h, 0.18, 0.92),
      "--m3-on-surface-variant": hslToHex(hsl.h, 0.14, 0.72),
      "--m3-outline-variant": hslToHex(hsl.h, 0.16, 0.3),
      "--m3-error": opts.systemPalette?.error ?? "#f06a8a",
      "--m3-success": "#7fd670",
      "--m3-warning": "#e6bf6a",
    };
  }

  const neutralSat = Math.min(0.22, Math.max(0.06, hsl.s * 0.22));
  const primary = hslToHex(hsl.h, Math.max(0.58, Math.min(0.9, hsl.s)), 0.44);
  const secondary = hslToHex(secHsl.h, Math.max(0.45, Math.min(0.8, secHsl.s)), 0.44);
  const tertiary = hslToHex(tertHue, 0.58, 0.42);

  return {
    "--m3-primary": primary,
    "--m3-on-primary": "#ffffff",
    "--m3-primary-container": hslToHex(hsl.h, 0.85, 0.9),
    "--m3-on-primary-container": hslToHex(hsl.h, 0.75, 0.16),
    "--m3-secondary": secondary,
    "--m3-secondary-container": hslToHex(secHsl.h, 0.72, 0.9),
    "--m3-on-secondary-container": hslToHex(secHsl.h, 0.72, 0.18),
    "--m3-tertiary": tertiary,
    "--m3-tertiary-container": hslToHex(tertHue, 0.7, 0.9),
    "--m3-surface-dim": hslToHex(hsl.h, neutralSat, 0.89),
    "--m3-surface-lowest": "#ffffff",
    "--m3-surface-low": hslToHex(hsl.h, neutralSat, 0.97),
    "--m3-surface": hslToHex(hsl.h, neutralSat, 0.95),
    "--m3-surface-high": hslToHex(hsl.h, neutralSat, 0.92),
    "--m3-surface-highest": hslToHex(hsl.h, neutralSat, 0.88),
    "--m3-on-surface": hslToHex(hsl.h, 0.2, 0.13),
    "--m3-on-surface-variant": hslToHex(hsl.h, 0.16, 0.36),
    "--m3-outline-variant": hslToHex(hsl.h, 0.14, 0.78),
    "--m3-error": "#c4295b",
    "--m3-success": "#2c8a56",
    "--m3-warning": "#7c2d12",
  };
}
