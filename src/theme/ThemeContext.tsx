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
  KYARU_THEMES,
  generateM3Tokens,
  resolveThemeTokens,
  type KyaruThemeId,
  type ThemeMode,
} from "./colorEngine";
import { extractSeedFromCoverUrl } from "./coverSeed";

const THEME_STORAGE_KEY = "kyaru-theme";

interface ThemeContextValue {
  themeId: KyaruThemeId;
  setTheme: (themeId: KyaruThemeId) => void;
  mode: ThemeMode;
  setMode: (mode: ThemeMode) => void;
  toggleMode: () => void;
  systemPalette: SystemThemePalette | null;
  activeSeedHex: string;
  activeCoverUid: string | null;
  activateWorkCover: (workUid: string, coverUrl: string | null) => void;
  clearWorkCover: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

function readInitialTheme(): KyaruThemeId {
  const saved = localStorage.getItem(THEME_STORAGE_KEY);
  if (saved === "noctalia") {
    return "noctalia";
  }
  if (saved === "kyaru-light" || saved === "light") {
    return "kyaru-light";
  }
  return "kyaru-dark";
}

export function ThemeProvider({
  services,
  children,
}: {
  services?: AppServices;
  children: ReactNode;
}) {
  const [themeId, setThemeState] = useState<KyaruThemeId>(readInitialTheme);
  const [systemPalette, setSystemPalette] = useState<SystemThemePalette | null>(null);
  const [activeCoverUid, setActiveCoverUid] = useState<string | null>(null);
  const [coverSeedHex, setCoverSeedHex] = useState<string | null>(null);

  useEffect(() => {
    if (!services) return;
    let active = true;
    services
      .getSystemThemePalette()
      .then((palette) => {
        if (active) setSystemPalette(palette);
      })
      .catch(() => {
        // Non-fatal fallback to built-in Kyaru themes.
      });
    return () => {
      active = false;
    };
  }, [services]);

  const setTheme = useCallback((next: KyaruThemeId) => {
    setThemeState(next);
    localStorage.setItem(THEME_STORAGE_KEY, next);
  }, []);

  const mode: ThemeMode =
    themeId === "noctalia"
      ? systemPalette?.mode === "light"
        ? "light"
        : "dark"
      : KYARU_THEMES[themeId].mode;

  const setMode = useCallback(
    (nextMode: ThemeMode) => {
      setTheme(nextMode === "light" ? "kyaru-light" : "kyaru-dark");
    },
    [setTheme],
  );

  const toggleMode = useCallback(() => {
    setTheme(mode === "dark" ? "kyaru-light" : "kyaru-dark");
  }, [mode, setTheme]);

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

  const activeSeedHex =
    coverSeedHex ??
    (themeId === "noctalia"
      ? (systemPalette?.primary ?? KYARU_THEMES["kyaru-dark"].seedHex)
      : KYARU_THEMES[themeId].seedHex);

  useEffect(() => {
    const tokens = coverSeedHex
      ? generateM3Tokens({
          seedHex: coverSeedHex,
          secondaryHex: null,
          mode,
        })
      : resolveThemeTokens(themeId, systemPalette);

    const root = document.documentElement;
    root.dataset.theme = themeId === "noctalia" ? (mode === "light" ? "kyaru-light" : "kyaru-dark") : themeId;
    for (const [key, value] of Object.entries(tokens)) {
      root.style.setProperty(key, value);
    }
  }, [coverSeedHex, mode, systemPalette, themeId]);

  const value = useMemo<ThemeContextValue>(
    () => ({
      themeId,
      setTheme,
      mode,
      setMode,
      toggleMode,
      systemPalette,
      activeSeedHex,
      activeCoverUid,
      activateWorkCover,
      clearWorkCover,
    }),
    [
      themeId,
      setTheme,
      mode,
      setMode,
      toggleMode,
      systemPalette,
      activeSeedHex,
      activeCoverUid,
      activateWorkCover,
      clearWorkCover,
    ],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error("useTheme must be used inside ThemeProvider");
  }
  return ctx;
}
