import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import {
  KYARU_THEMES,
  generateM3Tokens,
  getKyaruThemeTokens,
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
  activeSeedHex: string;
  activeCoverUid: string | null;
  activateWorkCover: (workUid: string, coverUrl: string | null) => void;
  clearWorkCover: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

function readInitialTheme(): KyaruThemeId {
  const saved = localStorage.getItem(THEME_STORAGE_KEY);
  if (saved === "kyaru-light" || saved === "light") {
    return "kyaru-light";
  }
  return "kyaru-dark";
}

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [themeId, setThemeState] = useState<KyaruThemeId>(readInitialTheme);
  const [activeCoverUid, setActiveCoverUid] = useState<string | null>(null);
  const [coverSeedHex, setCoverSeedHex] = useState<string | null>(null);

  const setTheme = useCallback((next: KyaruThemeId) => {
    setThemeState(next);
    localStorage.setItem(THEME_STORAGE_KEY, next);
  }, []);

  const mode: ThemeMode = KYARU_THEMES[themeId].mode;

  const setMode = useCallback(
    (nextMode: ThemeMode) => {
      setTheme(nextMode === "light" ? "kyaru-light" : "kyaru-dark");
    },
    [setTheme],
  );

  const toggleMode = useCallback(() => {
    setTheme(themeId === "kyaru-dark" ? "kyaru-light" : "kyaru-dark");
  }, [themeId, setTheme]);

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

  const activeSeedHex = coverSeedHex ?? KYARU_THEMES[themeId].seedHex;

  useEffect(() => {
    const tokens = coverSeedHex
      ? generateM3Tokens({
          seedHex: coverSeedHex,
          secondaryHex: null,
          mode,
        })
      : getKyaruThemeTokens(themeId);

    const root = document.documentElement;
    root.dataset.theme = themeId;
    for (const [key, value] of Object.entries(tokens)) {
      root.style.setProperty(key, value);
    }
  }, [coverSeedHex, mode, themeId]);

  const value = useMemo<ThemeContextValue>(
    () => ({
      themeId,
      setTheme,
      mode,
      setMode,
      toggleMode,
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
