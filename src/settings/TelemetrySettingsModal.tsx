import { useEffect, useState, type FormEvent } from "react";
import { Loader2, Moon, Palette, Server, Sun, X } from "lucide-react";
import type {
  AppServices,
  HttpServerStatus,
  TelemetryConfig,
} from "../services/types";
import type { SeedPreset } from "../theme/colorEngine";
import { useTheme } from "../theme/ThemeContext";

interface TelemetrySettingsModalProps {
  services: AppServices;
  onClose: () => void;
  onSaved?: () => void;
}

export function TelemetrySettingsModal({
  services,
  onClose,
  onSaved,
}: TelemetrySettingsModalProps) {
  const { mode, setMode, preset, setPreset, systemPalette } = useTheme();
  const [cfg, setCfg] = useState<TelemetryConfig | null>(null);
  const [rolloverInput, setRolloverInput] = useState("4");
  const [gapInput, setGapInput] = useState("1800");
  const [toleranceInput, setToleranceInput] = useState("2.5");
  const [maxLookupInput, setMaxLookupInput] = useState("60");
  const [portInput, setPortInput] = useState("3031");
  const [status, setStatus] = useState<HttpServerStatus | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedNotice, setSavedNotice] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const syncDraftsFromConfig = (c: TelemetryConfig) => {
    setRolloverInput(String(c.dayRolloverHour));
    setGapInput(String(c.sessionGapSeconds));
    setToleranceInput(String(c.adaptiveTolerance));
    setMaxLookupInput(String(c.maxLookupCreditSeconds));
    setPortInput(String(c.httpApiPort));
  };

  useEffect(() => {
    let cancelled = false;
    void services
      .getTelemetryConfig()
      .then((res) => {
        if (!cancelled) {
          setCfg(res.config);
          syncDraftsFromConfig(res.config);
          setStatus(res.httpServerStatus);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [services]);

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    if (!cfg) return;
    const parsedRollover = Number.parseInt(rolloverInput, 10);
    const parsedGap = Number.parseFloat(gapInput);
    const parsedTolerance = Number.parseFloat(toleranceInput);
    const parsedMaxLookup = Number.parseFloat(maxLookupInput);
    const parsedPort = Number.parseInt(portInput, 10);
    const nextCfg: TelemetryConfig = {
      ...cfg,
      dayRolloverHour: Number.isFinite(parsedRollover) ? Math.min(23, Math.max(0, parsedRollover)) : cfg.dayRolloverHour,
      sessionGapSeconds: Number.isFinite(parsedGap) ? Math.max(30, parsedGap) : cfg.sessionGapSeconds,
      adaptiveTolerance: Number.isFinite(parsedTolerance) ? Math.max(1, parsedTolerance) : cfg.adaptiveTolerance,
      maxLookupCreditSeconds: Number.isFinite(parsedMaxLookup) ? Math.max(0, parsedMaxLookup) : cfg.maxLookupCreditSeconds,
      httpApiPort: Number.isFinite(parsedPort) ? Math.min(65535, Math.max(1024, parsedPort)) : cfg.httpApiPort,
    };
    setSaving(true);
    setSavedNotice(false);
    setError(null);
    try {
      const res = await services.updateTelemetryConfig(nextCfg);
      setCfg(res.config);
      syncDraftsFromConfig(res.config);
      setStatus(res.httpServerStatus);
      setSavedNotice(true);
      onSaved?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-sm">
      <div className="animate-pop-spring m3-card-28 flex max-h-[90vh] w-full max-w-xl flex-col overflow-hidden bg-[var(--m3-surface-low)] shadow-2xl">
        <div className="flex items-center justify-between px-6 pt-5 pb-3">
          <div>
            <h2 className="text-lg font-semibold text-[var(--m3-on-surface)]">
              Settings &amp; Material 3 Palette
            </h2>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              Configure Noctalia tonal sync, logical day rollover, adaptive speed math, and HTTP listener.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {!cfg ? (
          <div className="flex items-center justify-center gap-2 p-8 text-xs text-[var(--text-secondary)]">
            <Loader2 className="h-4 w-4 animate-spin" />
            Loading settings...
          </div>
        ) : (
          <form onSubmit={(e) => void handleSave(e)} className="flex-1 space-y-4 overflow-y-auto p-6 text-xs">
            {error && (
              <div className="rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-3 py-2 text-[var(--danger)]">
                {error}
              </div>
            )}
            {savedNotice && (
              <div className="rounded-xl border border-[var(--success)]/40 bg-[var(--success)]/10 px-3 py-2 text-[var(--success)]">
                Settings saved. Stale historical rollups are rebuilding in the background.
              </div>
            )}

            <div className="grid grid-cols-2 gap-3">
              <label className="block">
                <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                  Day Rollover Hour (0–23)
                </span>
                <input
                  type="number"
                  min={0}
                  max={23}
                  value={rolloverInput}
                  onChange={(e) => setRolloverInput(e.target.value)}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                />
              </label>

              <label className="block">
                <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                  IANA Timezone
                </span>
                <input
                  type="text"
                  value={cfg.timezoneId}
                  onChange={(e) => setCfg({ ...cfg, timezoneId: e.target.value })}
                  placeholder="America/Chicago or Asia/Tokyo"
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                />
              </label>
            </div>

            <div className="grid grid-cols-3 gap-3">
              <label className="block">
                <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                  Session Gap (sec)
                </span>
                <input
                  type="number"
                  min={30}
                  value={gapInput}
                  onChange={(e) => setGapInput(e.target.value)}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                />
              </label>

              <label className="block">
                <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                  Adaptive Tolerance
                </span>
                <input
                  type="number"
                  min={1}
                  step="0.1"
                  value={toleranceInput}
                  onChange={(e) => setToleranceInput(e.target.value)}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                />
              </label>

              <label className="block">
                <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                  Max Lookup (sec)
                </span>
                <input
                  type="number"
                  min={0}
                  value={maxLookupInput}
                  onChange={(e) => setMaxLookupInput(e.target.value)}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
                />
              </label>
            </div>

            <label className="flex cursor-pointer items-center gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2.5">
              <input
                type="checkbox"
                checked={cfg.clampRepetitions}
                onChange={(e) =>
                  setCfg({ ...cfg, clampRepetitions: e.target.checked })
                }
                className="accent-[var(--accent)]"
              />
              <span className="text-[var(--text-primary)]">
                Clamp 3+ consecutive OCR/hook repetition stutters
              </span>
            </label>

            <label className="block">
              <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                Extra Punctuation Regex (Optional)
              </span>
              <input
                type="text"
                value={cfg.extraPunctuationRegex}
                onChange={(e) =>
                  setCfg({ ...cfg, extraPunctuationRegex: e.target.value })
                }
                placeholder="e.g. \[[^\]]+\]"
                className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-2 text-sm text-[var(--text-primary)]"
              />
            </label>

            <div className="space-y-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2 font-semibold text-[var(--text-primary)]">
                  <Server className="h-4 w-4 text-[var(--accent)]" />
                  Desktop Local HTTP API (/api/v1/* &amp; Kechimochi /api/*)
                </div>
                {status && (
                  <span
                    className={`rounded-full px-2 py-0.5 text-[10px] font-medium ${
                      status.running
                        ? "bg-[var(--success)]/15 text-[var(--success)]"
                        : "bg-[var(--surface-2)] text-[var(--text-muted)]"
                    }`}
                  >
                    {status.running
                      ? status.bindAddr
                        ? `Listening ${status.bindAddr}`
                        : "Web Server Active"
                      : "Stopped"}
                  </span>
                )}
              </div>

              {status?.lastError && (
                <div className="text-[var(--danger)]">{status.lastError}</div>
              )}

              <label className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={cfg.httpApiEnabled}
                  onChange={(e) =>
                    setCfg({ ...cfg, httpApiEnabled: e.target.checked })
                  }
                  className="accent-[var(--accent)]"
                />
                <span className="text-[var(--text-primary)]">
                  Enable Desktop HTTP API listener (for GSM, mpv scripts, Hachidori)
                </span>
              </label>

              <div className="grid grid-cols-3 gap-3">
                <label className="block">
                  <span className="mb-1 block text-[var(--text-muted)]">Port</span>
                  <input
                    type="number"
                    min={1024}
                    max={65535}
                    value={portInput}
                    onChange={(e) => setPortInput(e.target.value)}
                    className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-sm text-[var(--text-primary)]"
                  />
                </label>

                <label className="block">
                  <span className="mb-1 block text-[var(--text-muted)]">Scope</span>
                  <select
                    value={cfg.httpApiScope}
                    onChange={(e) =>
                      setCfg({ ...cfg, httpApiScope: e.target.value })
                    }
                    className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1.5 text-sm text-[var(--text-primary)]"
                  >
                    <option value="automation">Automation (Safe)</option>
                    <option value="full">Full (Includes Proxy)</option>
                  </select>
                </label>

                <label className="flex cursor-pointer items-center gap-2 self-end pb-2">
                  <input
                    type="checkbox"
                    checked={cfg.httpApiAllowLan}
                    onChange={(e) =>
                      setCfg({ ...cfg, httpApiAllowLan: e.target.checked })
                    }
                    className="accent-[var(--accent)]"
                  />
                  <span className="text-[var(--text-secondary)]">Allow LAN</span>
                </label>
              </div>
            </div>

            {/* Appearance & Material 3 Palette */}
            <div className="m3-card-20 space-y-3 p-4">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2 font-semibold text-[var(--m3-on-surface)]">
                  <Palette className="h-4 w-4 text-[var(--m3-primary)]" />
                  Appearance &amp; Material 3 Palette
                </div>
                {systemPalette?.source === "noctalia" && (
                  <span className="rounded-full bg-[var(--m3-primary-container)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--m3-on-primary-container)]">
                    Noctalia Detected ({systemPalette.primary})
                  </span>
                )}
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="m3-connected-group">
                  {(
                    [
                      ["noctalia", "Noctalia Live"],
                      ["indigo", "Indigo"],
                      ["sakura", "Sakura"],
                      ["matcha", "Matcha"],
                    ] as Array<[SeedPreset, string]>
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      type="button"
                      data-active={preset === id}
                      onClick={() => setPreset(id)}
                      className="m3-connected-btn px-3 py-1.5 font-medium cursor-pointer"
                    >
                      {label}
                    </button>
                  ))}
                </div>

                <div className="m3-connected-group">
                  <button
                    type="button"
                    data-active={mode === "dark"}
                    onClick={() => setMode("dark")}
                    className="m3-connected-btn inline-flex items-center gap-1 px-2.5 py-1.5 font-medium cursor-pointer"
                  >
                    <Moon className="h-3.5 w-3.5" />
                    Dark
                  </button>
                  <button
                    type="button"
                    data-active={mode === "light"}
                    onClick={() => setMode("light")}
                    className="m3-connected-btn inline-flex items-center gap-1 px-2.5 py-1.5 font-medium cursor-pointer"
                  >
                    <Sun className="h-3.5 w-3.5" />
                    Light
                  </button>
                </div>
              </div>
            </div>

            <div className="flex items-center justify-end gap-2 pt-3">
              <button
                type="button"
                onClick={onClose}
                className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Close
              </button>
              <button
                type="submit"
                disabled={saving}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
              >
                {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Save Settings
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}
