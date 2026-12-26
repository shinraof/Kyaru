import { useCallback, useEffect, useState, type FormEvent } from "react";
import {
  CheckCircle2,
  ExternalLink,
  Eye,
  EyeOff,
  KeyRound,
  Loader2,
  PlugZap,
  Subtitles,
  Trash2,
  XCircle,
} from "lucide-react";
import type {
  AppServices,
  JimakuConfigSummary,
  JimakuTestResult,
} from "../services/types";

interface JimakuSettingsPanelProps {
  services: AppServices;
  onChanged?: () => void;
}

export function JimakuSettingsPanel({
  services,
  onChanged,
}: JimakuSettingsPanelProps) {
  const [config, setConfig] = useState<JimakuConfigSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<JimakuTestResult | null>(null);

  const loadConfig = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const summary = await services.getJimakuConfig();
      setConfig(summary);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void loadConfig();
  }, [loadConfig]);

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = apiKeyInput.trim();
    if (!trimmed) {
      setError("Paste your Jimaku API key before saving.");
      return;
    }
    setSaving(true);
    setError(null);
    setNotice(null);
    setTestResult(null);
    try {
      const next = await services.saveJimakuConfig({ apiKey: trimmed });
      setConfig(next);
      setApiKeyInput("");
      setShowKey(false);
      setConfirmClear(false);
      setNotice("Jimaku API key saved locally.");
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleTest = async () => {
    setTesting(true);
    setError(null);
    setNotice(null);
    setTestResult(null);
    try {
      const candidate = apiKeyInput.trim();
      const res = await services.testJimakuConnection(
        candidate ? { apiKey: candidate } : undefined,
      );
      setTestResult(res);
    } catch (err) {
      setTestResult({
        ok: false,
        message: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setTesting(false);
    }
  };

  const handleClear = async () => {
    setClearing(true);
    setError(null);
    setNotice(null);
    setTestResult(null);
    try {
      const next = await services.saveJimakuConfig({ clearApiKey: true });
      setConfig(next);
      setApiKeyInput("");
      setConfirmClear(false);
      setNotice("Jimaku API key removed.");
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setClearing(false);
    }
  };

  if (loading) {
    return (
      <div className="flex items-center gap-2 py-8 text-xs text-[var(--m3-on-surface-variant)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        Loading Jimaku settings…
      </div>
    );
  }

  return (
    <div className="space-y-4 text-xs">
      <div className="m3-card-20 space-y-3 p-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="space-y-1">
            <div className="flex items-center gap-2 font-semibold text-[var(--m3-on-surface)]">
              <Subtitles className="h-4 w-4 text-[var(--m3-primary)]" />
              Jimaku Japanese Subtitles
            </div>
            <p className="max-w-xl text-[11px] leading-relaxed text-[var(--m3-on-surface-variant)]">
              Search and attach Japanese anime, movie, and drama subtitles from{" "}
              <span className="font-medium text-[var(--m3-on-surface)]">
                jimaku.cc
              </span>{" "}
              directly from the Watch shelf or video player. Provide your own
              personal Jimaku API key below.
            </p>
          </div>
          <a
            href="https://jimaku.cc/account"
            target="_blank"
            rel="noopener noreferrer"
            onClick={(e) => {
              e.preventDefault();
              void services.openExternalUrl("https://jimaku.cc/account").catch((err) => {
                setError(err instanceof Error ? err.message : String(err));
              });
            }}
            className="inline-flex shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-[11px] font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            Get API Key
          </a>
        </div>

        {/* Saved Key Status */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <KeyRound
              className={`h-3.5 w-3.5 ${
                config?.hasApiKey
                  ? "text-emerald-400"
                  : "text-[var(--m3-on-surface-variant)]"
              }`}
            />
            {config?.hasApiKey ? (
              <span className="text-[11px] text-[var(--m3-on-surface)]">
                API key saved{" "}
                {config.apiKeyHint && (
                  <span className="ml-1 rounded bg-[var(--m3-surface-high)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                    {config.apiKeyHint}
                  </span>
                )}
              </span>
            ) : (
              <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
                No Jimaku API key saved yet
              </span>
            )}
          </div>

          {config?.hasApiKey &&
            (confirmClear ? (
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={clearing}
                  onClick={() => void handleClear()}
                  className="inline-flex items-center gap-1 rounded-full bg-rose-500/20 px-2.5 py-1 text-[11px] font-semibold text-rose-300 hover:bg-rose-500/30 disabled:opacity-50 cursor-pointer"
                >
                  {clearing && <Loader2 className="h-3 w-3 animate-spin" />}
                  Confirm Remove
                </button>
                <button
                  type="button"
                  disabled={clearing}
                  onClick={() => setConfirmClear(false)}
                  className="rounded-full px-2.5 py-1 text-[11px] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                >
                  Cancel
                </button>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => setConfirmClear(true)}
                className="inline-flex items-center gap-1 rounded-full px-2.5 py-1 text-[11px] text-rose-300 hover:bg-rose-500/15 cursor-pointer"
              >
                <Trash2 className="h-3 w-3" />
                Remove Key
              </button>
            ))}
        </div>

        {/* Input Form */}
        <form onSubmit={(e) => void handleSave(e)} className="space-y-3">
          <div className="space-y-1.5">
            <label
              htmlFor="jimaku-api-key-input"
              className="block text-[11px] font-medium text-[var(--m3-on-surface)]"
            >
              {config?.hasApiKey ? "Replace Jimaku API Key" : "Jimaku API Key"}
            </label>
            <div className="relative flex items-center">
              <input
                id="jimaku-api-key-input"
                type={showKey ? "text" : "password"}
                value={apiKeyInput}
                onChange={(e) => setApiKeyInput(e.target.value)}
                autoComplete="off"
                spellCheck={false}
                placeholder={
                  config?.hasApiKey
                    ? "Enter a new key to replace the saved key…"
                    : "Paste your Jimaku API key from jimaku.cc/account…"
                }
                className="h-9 w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] pl-3 pr-9 font-mono text-xs text-[var(--m3-on-surface)] placeholder:font-sans placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
              />
              <button
                type="button"
                aria-label={showKey ? "Hide API key" : "Show API key"}
                onClick={() => setShowKey((s) => !s)}
                className="absolute right-2 rounded-lg p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                {showKey ? (
                  <EyeOff className="h-3.5 w-3.5" />
                ) : (
                  <Eye className="h-3.5 w-3.5" />
                )}
              </button>
            </div>
            <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Stored locally on this device only and never included in
              multi-device sync snapshots.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="submit"
              disabled={saving || !apiKeyInput.trim()}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              Save API Key
            </button>

            <button
              type="button"
              disabled={testing || (!config?.hasApiKey && !apiKeyInput.trim())}
              onClick={() => void handleTest()}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3.5 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
            >
              {testing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <PlugZap className="h-3.5 w-3.5" />
              )}
              Test Connection
            </button>
          </div>
        </form>

        {error && (
          <div className="flex items-start gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-300">
            <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{error}</span>
          </div>
        )}

        {notice && (
          <div className="flex items-start gap-2 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-3 py-2 text-[11px] text-emerald-300">
            <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{notice}</span>
          </div>
        )}

        {testResult && (
          <div
            className={`flex items-start gap-2 rounded-xl border px-3 py-2 text-[11px] ${
              testResult.ok
                ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-300"
                : "border-rose-500/35 bg-rose-500/10 text-rose-300"
            }`}
          >
            {testResult.ok ? (
              <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            ) : (
              <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            )}
            <span>{testResult.message}</span>
          </div>
        )}
      </div>
    </div>
  );
}
