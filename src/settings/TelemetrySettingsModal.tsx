import { useEffect, useState, type FormEvent } from "react";
import { Archive, BookOpen, Cloud, Loader2, Moon, Palette, Server, SlidersHorizontal, Sparkles, Sun, Tag, X } from "lucide-react";
import {
  cleanEpubTitle,
  SAMPLE_TAGGED_EPUB_TITLE,
} from "../reader/epub/publisherTagStripper";
import type {
  AppServices,
  HttpServerStatus,
  SyncStatus,
  TelemetryConfig,
} from "../services/types";
import { KYARU_THEME_LIST } from "../theme/colorEngine";
import { useTheme } from "../theme/ThemeContext";
import { BackupCsvPanel } from "./BackupCsvPanel";
import { SyncSettingsPanel } from "./SyncSettingsPanel";

interface TelemetrySettingsModalProps {
  services: AppServices;
  onClose: () => void;
  onSaved?: () => void;
}

type SettingsTab = "general" | "sync" | "backup";

export function TelemetrySettingsModal({
  services,
  onClose,
  onSaved,
}: TelemetrySettingsModalProps) {
  const { themeId, setTheme, systemPalette } = useTheme();
  const [activeTab, setActiveTab] = useState<SettingsTab>("general");
  const [syncStatus, setSyncStatus] = useState<SyncStatus | null>(null);
  const [cfg, setCfg] = useState<TelemetryConfig | null>(null);
  const [rolloverInput, setRolloverInput] = useState("4");
  const [gapInput, setGapInput] = useState("1800");
  const [toleranceInput, setToleranceInput] = useState("2.5");
  const [maxLookupInput, setMaxLookupInput] = useState("60");
  const [portInput, setPortInput] = useState("3031");
  const [epubPatternsDraft, setEpubPatternsDraft] = useState("");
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
    setEpubPatternsDraft((c.epubCustomStripPatterns ?? []).join("\n"));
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
    void services
      .getSyncStatus()
      .then((s) => {
        if (!cancelled) setSyncStatus(s);
      })
      .catch(() => {
        // Non-fatal on General tab if automation scope disables sync endpoints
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
    const parsedCustomPatterns = Array.from(
      new Set(
        epubPatternsDraft
          .split(/\r?\n/)
          .map((s) => s.trim())
          .filter(Boolean),
      ),
    ).slice(0, 64);
    const nextCfg: TelemetryConfig = {
      ...cfg,
      dayRolloverHour: Number.isFinite(parsedRollover) ? Math.min(23, Math.max(0, parsedRollover)) : cfg.dayRolloverHour,
      sessionGapSeconds: Number.isFinite(parsedGap) ? Math.max(30, parsedGap) : cfg.sessionGapSeconds,
      adaptiveTolerance: Number.isFinite(parsedTolerance) ? Math.max(1, parsedTolerance) : cfg.adaptiveTolerance,
      maxLookupCreditSeconds: Number.isFinite(parsedMaxLookup) ? Math.max(0, parsedMaxLookup) : cfg.maxLookupCreditSeconds,
      httpApiPort: Number.isFinite(parsedPort) ? Math.min(65535, Math.max(1024, parsedPort)) : cfg.httpApiPort,
      epubStripPublisherTags: cfg.epubStripPublisherTags ?? true,
      epubCustomStripPatterns: parsedCustomPatterns,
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
      <div className="animate-pop-spring m3-card-28 flex max-h-[90vh] w-full max-w-3xl flex-col overflow-hidden bg-[var(--m3-surface-low)] shadow-2xl">
        <div className="flex items-center justify-between px-6 pt-5 pb-3">
          <div>
            <h2 className="text-lg font-semibold text-[var(--m3-on-surface)]">
              Settings, Sync &amp; Backups
            </h2>
            <p className="text-xs text-[var(--m3-on-surface-variant)]">
              Configure app theme, telemetry rules, multi-device 3-way sync, ZIP backups, and OCC CSV import/export.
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

        {/* Material 3 Segmented Navigation Tabs */}
        <div className="flex gap-1.5 border-b border-[var(--border-subtle)] px-6 pb-3">
          <button
            type="button"
            onClick={() => setActiveTab("general")}
            className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition cursor-pointer ${
              activeTab === "general"
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            General &amp; Theme
          </button>

          <button
            type="button"
            onClick={() => setActiveTab("sync")}
            className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition cursor-pointer ${
              activeTab === "sync"
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <Cloud className="h-3.5 w-3.5" />
            Multi-Device Sync
            {syncStatus && syncStatus.pendingConflictsCount > 0 && (
              <span className="rounded-full bg-amber-500 px-1.5 py-0.5 text-[10px] font-bold leading-none text-black">
                {syncStatus.pendingConflictsCount}
              </span>
            )}
            {syncStatus && syncStatus.pendingConflictsCount === 0 && syncStatus.dirty && (
              <span
                className="h-2 w-2 rounded-full bg-[var(--accent)]"
                aria-label="Unsynced local changes"
              />
            )}
          </button>

          <button
            type="button"
            onClick={() => setActiveTab("backup")}
            className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition cursor-pointer ${
              activeTab === "backup"
                ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
            }`}
          >
            <Archive className="h-3.5 w-3.5" />
            Backups &amp; CSV
          </button>
        </div>

        {activeTab === "sync" ? (
          <div className="flex flex-1 flex-col overflow-hidden">
            <div className="flex-1 overflow-y-auto p-6">
              <SyncSettingsPanel
                services={services}
                onStatusChange={setSyncStatus}
                onDataChanged={() => onSaved?.()}
              />
            </div>
            <div className="flex items-center justify-end border-t border-[var(--border-subtle)] px-6 py-3">
              <button
                type="button"
                onClick={onClose}
                className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Close
              </button>
            </div>
          </div>
        ) : activeTab === "backup" ? (
          <div className="flex flex-1 flex-col overflow-hidden">
            <div className="flex-1 overflow-y-auto p-6">
              <BackupCsvPanel
                services={services}
                onDataChanged={() => onSaved?.()}
              />
            </div>
            <div className="flex items-center justify-end border-t border-[var(--border-subtle)] px-6 py-3">
              <button
                type="button"
                onClick={onClose}
                className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Close
              </button>
            </div>
          </div>
        ) : !cfg ? (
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

            {/* EPUB Import & Tag Stripping */}
            {(() => {
              const draftList = epubPatternsDraft
                .split(/\r?\n/)
                .map((s) => s.trim())
                .filter(Boolean);
              const preview = cleanEpubTitle(SAMPLE_TAGGED_EPUB_TITLE, null, {
                enabled: cfg.epubStripPublisherTags ?? true,
                customPatterns: draftList,
              });
              return (
                <div className="space-y-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
                  <div className="flex items-center gap-2 font-semibold text-[var(--text-primary)]">
                    <BookOpen className="h-4 w-4 text-[var(--accent)]" />
                    EPUB Import &amp; Reader Title Cleanup
                  </div>

                  <label className="flex cursor-pointer items-start gap-2.5">
                    <input
                      type="checkbox"
                      checked={cfg.epubStripPublisherTags ?? true}
                      onChange={(e) =>
                        setCfg({
                          ...cfg,
                          epubStripPublisherTags: e.target.checked,
                        })
                      }
                      className="mt-0.5 rounded border-[var(--border-subtle)]"
                    />
                    <span>
                      <span className="block font-medium text-[var(--text-primary)]">
                        Strip publisher, imprint &amp; store bonus tags on EPUB import/open
                      </span>
                      <span className="text-[11px] text-[var(--text-muted)]">
                        Non-destructive: original EPUB bytes &amp; SHA-256 hashes stay untouched for relinking.
                      </span>
                    </span>
                  </label>

                  <label className="block">
                    <span className="mb-1 block font-medium text-[var(--text-secondary)]">
                      Custom EPUB Strip Patterns (one per line: exact tag or /regex/)
                    </span>
                    <textarea
                      value={epubPatternsDraft}
                      onChange={(e) => setEpubPatternsDraft(e.target.value)}
                      rows={3}
                      placeholder={"【電子限定】\n/\\[MyStore-\\d+\\]/"}
                      className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
                    />
                  </label>

                  <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2">
                    <div className="flex items-center gap-1.5 text-[10px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
                      <Sparkles className="h-3 w-3 text-amber-400" />
                      Live Preview
                    </div>
                    <div className="mt-1 text-[11px] text-[var(--text-muted)] line-through">
                      {SAMPLE_TAGGED_EPUB_TITLE}
                    </div>
                    <div className="mt-0.5 font-semibold text-[var(--text-primary)]">
                      {preview.cleaned}
                    </div>
                    {preview.strippedTags.length > 0 && (
                      <div className="mt-1.5 flex flex-wrap gap-1">
                        {preview.strippedTags.map((tag, idx) => (
                          <span
                            key={`${tag}-${idx}`}
                            className="inline-flex items-center gap-1 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300"
                          >
                            <Tag className="h-2.5 w-2.5" />
                            {tag}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              );
            })()}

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

            {/* Appearance & Theme */}
            <div className="m3-card-20 space-y-3 p-4">
              <div className="flex items-center gap-2 font-semibold text-[var(--m3-on-surface)]">
                <Palette className="h-4 w-4 text-[var(--m3-primary)]" />
                Theme
              </div>

              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                {KYARU_THEME_LIST.map((theme) => {
                  const isSelected = themeId === theme.id;
                  return (
                    <button
                      key={theme.id}
                      type="button"
                      onClick={() => setTheme(theme.id)}
                      className={`flex flex-col gap-2 rounded-2xl border p-3.5 text-left transition cursor-pointer ${
                        isSelected
                          ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/55 shadow-sm"
                          : "border-[var(--border-subtle)] bg-[var(--m3-surface-low)] hover:bg-[var(--m3-surface-high)]"
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-1.5">
                          {theme.mode === "light" ? (
                            <Sun className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                          ) : (
                            <Moon className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                          )}
                          <span className="font-mono text-xs font-semibold text-[var(--m3-on-surface)]">
                            {theme.name}
                          </span>
                        </div>
                        <svg
                          viewBox="0 0 110 16"
                          className="h-3.5 w-[92px] shrink-0"
                          aria-label={`${theme.name} color swatches`}
                        >
                          {theme.swatches.map((hex, idx) => (
                            <circle
                              key={hex}
                              cx={8 + idx * 22}
                              cy={8}
                              r={6.5}
                              fill={hex}
                              stroke="#000000"
                              strokeOpacity="0.2"
                              strokeWidth="1"
                            />
                          ))}
                        </svg>
                      </div>
                    </button>
                  );
                })}
                <button
                  type="button"
                  onClick={() => setTheme("noctalia")}
                  className={`flex flex-col gap-2 rounded-2xl border p-3.5 text-left transition cursor-pointer ${
                    themeId === "noctalia"
                      ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/55 shadow-sm"
                      : "border-[var(--border-subtle)] bg-[var(--m3-surface-low)] hover:bg-[var(--m3-surface-high)]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5">
                      <Palette className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                      <span className="font-mono text-xs font-semibold text-[var(--m3-on-surface)]">
                        {systemPalette?.source === "noctalia" ? "noctalia-live" : "system-sync"}
                      </span>
                    </div>
                    <svg
                      viewBox="0 0 66 16"
                      className="h-3.5 w-[56px] shrink-0"
                      aria-label="System palette swatches"
                    >
                      {[
                        systemPalette?.surface ?? "#1a1e30",
                        systemPalette?.primary ?? "#c2a6ee",
                        systemPalette?.secondary ?? "#e26e9a",
                      ].map((hex, idx) => (
                        <circle
                          key={`${hex}-${idx}`}
                          cx={8 + idx * 22}
                          cy={8}
                          r={6.5}
                          fill={hex}
                          stroke="#000000"
                          strokeOpacity="0.2"
                          strokeWidth="1"
                        />
                      ))}
                    </svg>
                  </div>
                </button>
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
