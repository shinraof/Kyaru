import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import type { AppServices, SystemThemePalette } from "../services/types";
import {
  SEED_PRESETS,
  generateM3Tokens,
  type SeedPreset,
  type ThemeMode,
} from "./colorEngine";
import { extractSeedFromCoverUrl } from "./coverSeed";

const MODE_STORAGE_KEY = "kyaru-theme";
const PRESET_STORAGE_KEY = "kyaru-seed-preset";

interface ThemeContextValue {
  mode: ThemeMode;
  setMode: (mode: ThemeMode) => void;
  toggleMode: () => void;
  preset: SeedPreset;
  setPreset: (preset: SeedPreset) => void;
  systemPalette: SystemThemePalette | null;
  activeSeedHex: string;
  activeCoverUid: string | null;
  activateWorkCover: (workUid: string, coverUrl: string | null) => void;
  clearWorkCover: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({
  services,
  children,
}: {
  services: AppServices;
  children: ReactNode;
}) {
  const [mode, setModeState] = useState<ThemeMode>(() => {
    const saved = localStorage.getItem(MODE_STORAGE_KEY);
    return saved === "light" ? "light" : "dark";
  });

  const [preset, setPresetState] = useState<SeedPreset>(() => {
    const saved = localStorage.getItem(PRESET_STORAGE_KEY);
    if (saved === "noctalia" || saved === "indigo" || saved === "sakura" || saved === "matcha") {
      return saved;
    }
    return "noctalia";
  });

  const [systemPalette, setSystemPalette] = useState<SystemThemePalette | null>(null);
  const [activeCoverUid, setActiveCoverUid] = useState<string | null>(null);
  const [coverSeedHex, setCoverSeedHex] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    services
      .getSystemThemePalette()
      .then((palette) => {
        if (!active) return;
        setSystemPalette(palette);
      })
      .catch(() => {
        // Non-fatal fallback to built-in seed presets.
      });
    return () => {
      active = false;
    };
  }, [services]);

  const setMode = useCallback((next: ThemeMode) => {
    setModeState(next);
    localStorage.setItem(MODE_STORAGE_KEY, next);
  }, []);

  const toggleMode = useCallback(() => {
    setMode(mode === "dark" ? "light" : "dark");
  }, [mode, setMode]);

  const setPreset = useCallback((next: SeedPreset) => {
    setPresetState(next);
    localStorage.setItem(PRESET_STORAGE_KEY, next);
  }, []);

  const activateWorkCover = useCallback((workUid: string, coverUrl: string | null) => {
    setActiveCoverUid(workUid);
    if (!coverUrl) {
      setCoverSeedHex(null);
      return;
    }
    let cancelled = false;
    extractSeedFromCoverUrl(coverUrl).then((hex) => {
      if (!cancelled) {
        setCoverSeedHex(hex);
      }
    });
    return () => {
      cancelled = true;
    };
  }, []);

  const clearWorkCover = useCallback(() => {
    setActiveCoverUid(null);
    setCoverSeedHex(null);
  }, []);

  const baseSeed = useMemo(() => {
    if (preset === "noctalia") {
      return {
        hex: systemPalette?.primary ?? SEED_PRESETS.indigo.hex,
        secondaryHex: systemPalette?.secondary ?? SEED_PRESETS.indigo.secondaryHex,
        useSystemSurface: systemPalette?.source === "noctalia",
      };
    }
    const chosen = SEED_PRESETS[preset];
    return {
      hex: chosen.hex,
      secondaryHex: chosen.secondaryHex,
      useSystemSurface: false,
    };
  }, [preset, systemPalette]);

  const activeSeedHex = coverSeedHex ?? baseSeed.hex;

  useEffect(() => {
    const tokens = generateM3Tokens({
      seedHex: activeSeedHex,
      secondaryHex: coverSeedHex ? null : baseSeed.secondaryHex,
      mode,
      systemPalette,
      useSystemSurface: !coverSeedHex && baseSeed.useSystemSurface,
    });

    const root = document.documentElement;
    root.dataset.theme = mode;
    for (const [key, value] of Object.entries(tokens)) {
      root.style.setProperty(key, value);
    }
  }, [activeSeedHex, baseSeed, coverSeedHex, mode, systemPalette]);

  const value = useMemo<ThemeContextValue>(
    () => ({
      mode,
      setMode,
      toggleMode,
      preset,
      setPreset,
      systemPalette,
      activeSeedHex,
      activeCoverUid,
      activateWorkCover,
      clearWorkCover,
    }),
    [
      mode,
      setMode,
      toggleMode,
      preset,
      setPreset,
      systemPalette,
      activeSeedHex,
      activeCoverUid,
      activateWorkCover,
      clearWorkCover,
    ],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme() {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error("useTheme must be used within a ThemeProvider");
  }
  return ctx;
}
