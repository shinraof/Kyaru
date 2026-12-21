import { useEffect, useState, type FormEvent } from "react";
import { Loader2 } from "lucide-react";
import type { AppServices, TorrentSettings } from "../services/types";

export interface TorrentSettingsPanelProps {
  services: AppServices;
}

/** Device-local BitTorrent settings (desktop only). Seeding is always off. */
export function TorrentSettingsPanel({ services }: TorrentSettingsPanelProps) {
  const [settings, setSettings] = useState<TorrentSettings | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    let active = true;
    void services
      .getTorrentSettings()
      .then((s) => {
        if (active) setSettings(s);
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      active = false;
    };
  }, [services]);

  const update = (patch: Partial<TorrentSettings>) => {
    setSaved(false);
    setSettings((prev) => (prev ? { ...prev, ...patch } : prev));
  };

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    if (!settings) return;
    setSaving(true);
    setError(null);
    try {
      setSettings(await services.updateTorrentSettings(settings));
      setSaved(true);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  if (!settings) {
    return error ? (
      <div className="text-xs text-rose-300">{error}</div>
    ) : (
      <div className="flex items-center gap-2 text-xs text-[var(--m3-on-surface-variant)]">
        <Loader2 className="h-3.5 w-3.5 animate-spin" />
        Loading…
      </div>
    );
  }

  const inputCls =
    "w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]";

  return (
    <form onSubmit={(e) => void handleSave(e)} className="space-y-4 text-xs">
      <label className="block space-y-1">
        <span className="font-medium text-[var(--m3-on-surface-variant)]">Download folder</span>
        <input
          type="text"
          value={settings.downloadDir ?? ""}
          onChange={(e) => update({ downloadDir: e.target.value || null })}
          placeholder="Default (app data/torrents/downloads)"
          className={`${inputCls} font-mono`}
        />
      </label>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <label className="block space-y-1">
          <span className="font-medium text-[var(--m3-on-surface-variant)]">
            Download limit (KiB/s, 0 = unlimited)
          </span>
          <input
            type="number"
            min={0}
            value={settings.downloadLimitKbps}
            onChange={(e) => update({ downloadLimitKbps: Number(e.target.value) || 0 })}
            className={inputCls}
          />
        </label>
        <label className="block space-y-1">
          <span className="font-medium text-[var(--m3-on-surface-variant)]">
            Max peers (0 = default)
          </span>
          <input
            type="number"
            min={0}
            value={settings.maxPeers}
            onChange={(e) => update({ maxPeers: Math.max(0, Number(e.target.value) || 0) })}
            className={inputCls}
          />
        </label>
        <label className="block space-y-1">
          <span className="font-medium text-[var(--m3-on-surface-variant)]">
            Listen port (0 = random)
          </span>
          <input
            type="number"
            min={0}
            max={65535}
            value={settings.listenPort}
            onChange={(e) => update({ listenPort: Math.max(0, Number(e.target.value) || 0) })}
            className={inputCls}
          />
        </label>
      </div>

      <label className="flex cursor-pointer items-center gap-2">
        <input
          type="checkbox"
          checked={settings.dhtEnabled}
          onChange={(e) => update({ dhtEnabled: e.target.checked })}
          className="accent-[var(--m3-primary)]"
        />
        <span className="text-[var(--m3-on-surface)]">Enable DHT</span>
      </label>

      <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
        Seeding is off. Downloads stay on this device and are not synced.
      </p>

      {error && <div className="text-rose-300">{error}</div>}

      <div className="flex items-center justify-end gap-2">
        {saved && <span className="text-emerald-300">Saved</span>}
        <button
          type="submit"
          disabled={saving}
          className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
        >
          {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
          Save
        </button>
      </div>
    </form>
  );
}
