import {
  useCallback,
  useEffect,
  useState,
  type FocusEvent,
  type MouseEvent,
} from "react";
import {
  Check,
  Download,
  ExternalLink,
  FileCode2,
  FolderOpen,
  Keyboard,
  Loader2,
  Puzzle,
  RefreshCw,
  Save,
  Trash2,
  X,
} from "lucide-react";
import type {
  AppServices,
  MpvPluginInfo,
  MpvPluginsOverview,
  MpvScriptOptFile,
} from "../services/types";

interface TipHandlersResult {
  onMouseEnter?: (e: MouseEvent<HTMLElement>) => void;
  onMouseLeave?: () => void;
  onFocus?: (e: FocusEvent<HTMLElement>) => void;
  onBlur?: () => void;
}

interface MpvPluginsSettingsPanelProps {
  services: AppServices;
  onChanged?: () => void;
  tipHandlers?: (text: string) => TipHandlersResult;
}

export function MpvPluginsSettingsPanel({
  services,
  onChanged,
  tipHandlers,
}: MpvPluginsSettingsPanelProps) {
  const tip = (text: string): TipHandlersResult =>
    tipHandlers ? tipHandlers(text) : {};

  const [overview, setOverview] = useState<MpvPluginsOverview | null>(null);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [savingConfig, setSavingConfig] = useState(false);
  const [confirmUninstallId, setConfirmUninstallId] = useState<string | null>(
    null,
  );
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Inline script-opts editor state
  const [editingOpt, setEditingOpt] = useState<MpvScriptOptFile | null>(null);
  const [optDraft, setOptDraft] = useState("");
  const [loadingOpt, setLoadingOpt] = useState(false);
  const [savingOpt, setSavingOpt] = useState(false);

  const loadOverview = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const data = await services.getMpvPluginsOverview();
      setOverview(data);
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "Failed to load plugins.",
      );
    } finally {
      setLoading(false);
    }
  }, [services]);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  const handleToggleConfig = async (
    patch: Partial<{
      enabled: boolean;
      allowMpvOsd: boolean;
      forwardUnboundKeys: boolean;
    }>,
  ) => {
    setSavingConfig(true);
    setError(null);
    setNotice(null);
    try {
      const updated = await services.updateMpvPluginsConfig(patch);
      setOverview(updated);
      onChanged?.();
      setNotice("Saved. Reopen the player to apply.");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save settings.");
    } finally {
      setSavingConfig(false);
    }
  };

  const handleInstall = async (plugin: MpvPluginInfo) => {
    setBusyId(plugin.id);
    setError(null);
    setNotice(null);
    try {
      const updated = await services.installMpvPlugin(plugin.id);
      setOverview(updated);
      onChanged?.();
      setNotice(`Installed ${plugin.name}.`);
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : `Failed to install ${plugin.name}.`,
      );
    } finally {
      setBusyId(null);
    }
  };

  const handleTogglePlugin = async (plugin: MpvPluginInfo) => {
    setBusyId(plugin.id);
    setError(null);
    setNotice(null);
    try {
      const updated = await services.setMpvPluginEnabled(
        plugin.id,
        !plugin.enabled,
      );
      setOverview(updated);
      onChanged?.();
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : `Failed to update ${plugin.name}.`,
      );
    } finally {
      setBusyId(null);
    }
  };

  const handleUninstall = async (plugin: MpvPluginInfo) => {
    setBusyId(plugin.id);
    setError(null);
    setNotice(null);
    try {
      const updated = await services.uninstallMpvPlugin(plugin.id);
      setOverview(updated);
      setConfirmUninstallId(null);
      onChanged?.();
      setNotice(`Removed ${plugin.name}.`);
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : `Failed to remove ${plugin.name}.`,
      );
    } finally {
      setBusyId(null);
    }
  };

  const handleOpenOptEditor = async (scriptOptName: string) => {
    setLoadingOpt(true);
    setError(null);
    try {
      const file = await services.getMpvScriptOpt(scriptOptName);
      setEditingOpt(file);
      setOptDraft(file.content);
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : `Failed to load ${scriptOptName}.conf.`,
      );
    } finally {
      setLoadingOpt(false);
    }
  };

  const handleSaveOpt = async () => {
    if (!editingOpt) return;
    setSavingOpt(true);
    setError(null);
    setNotice(null);
    try {
      const saved = await services.saveMpvScriptOpt({
        name: editingOpt.name,
        content: optDraft,
      });
      setEditingOpt(saved);
      setOptDraft(saved.content);
      const updated = await services.getMpvPluginsOverview();
      setOverview(updated);
      onChanged?.();
      setNotice(`Saved ${saved.name}.conf. Reopen the player to apply.`);
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "Failed to save config.",
      );
    } finally {
      setSavingOpt(false);
    }
  };

  if (loading && !overview) {
    return (
      <div className="flex items-center gap-2 py-8 text-xs text-[var(--m3-on-surface-variant)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        Loading…
      </div>
    );
  }

  if (!overview) {
    return (
      <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4 text-xs text-rose-300">
        {error ?? "Could not load plugins."}
      </div>
    );
  }

  const curatedPlugins = overview.plugins.filter((p) => p.curated);
  const customPlugins = overview.plugins.filter((p) => !p.curated);

  return (
    <div className="space-y-5">
      {/* Header & Runtime Controls */}
      <div className="rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h3 className="flex items-center gap-2 text-sm font-semibold text-[var(--m3-on-surface)]">
            <Puzzle className="h-4 w-4 text-[var(--m3-primary)]" />
            MPV plugins
          </h3>
          <button
            type="button"
            onClick={() => void loadOverview()}
            disabled={loading}
            className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer disabled:opacity-50"
          >
            <RefreshCw
              className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`}
            />
            Refresh
          </button>
        </div>

        {/* Master toggles */}
        <div className="grid gap-2.5 sm:grid-cols-3">
          <label
            className="flex cursor-pointer items-center gap-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2.5 text-xs"
            {...tip("Load enabled mpv scripts in the desktop player.")}
          >
            <input
              type="checkbox"
              checked={overview.config.enabled}
              disabled={savingConfig}
              onChange={(e) =>
                void handleToggleConfig({ enabled: e.target.checked })
              }
              className="accent-[var(--m3-primary)]"
            />
            <span className="font-medium text-[var(--m3-on-surface)]">
              Enable plugins
            </span>
          </label>

          <label
            className="flex cursor-pointer items-center gap-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2.5 text-xs"
            {...tip("Show on-screen menus and notices from plugins.")}
          >
            <input
              type="checkbox"
              checked={overview.config.allowMpvOsd}
              disabled={savingConfig || !overview.config.enabled}
              onChange={(e) =>
                void handleToggleConfig({ allowMpvOsd: e.target.checked })
              }
              className="accent-[var(--m3-primary)]"
            />
            <span className="font-medium text-[var(--m3-on-surface)]">
              OSD menus
            </span>
          </label>

          <label
            className="flex cursor-pointer items-center gap-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2.5 text-xs"
            {...tip("Forward unbound keys (c, g, G, h, H) to active plugins.")}
          >
            <input
              type="checkbox"
              checked={overview.config.forwardUnboundKeys}
              disabled={savingConfig || !overview.config.enabled}
              onChange={(e) =>
                void handleToggleConfig({
                  forwardUnboundKeys: e.target.checked,
                })
              }
              className="accent-[var(--m3-primary)]"
            />
            <span className="font-medium text-[var(--m3-on-surface)]">
              Script hotkeys
            </span>
          </label>
        </div>

        {/* Tools & scripts folder */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-2 text-[11px]">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-medium text-[var(--m3-on-surface-variant)]">
              Tools
            </span>
            {overview.hostTools.map((tool) => (
              <span
                key={tool.name}
                title={tool.version ?? `${tool.name} not found`}
                className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-[11px] ${
                  tool.available
                    ? "bg-emerald-500/15 text-emerald-300"
                    : "bg-amber-500/15 text-amber-300"
                }`}
              >
                {tool.available ? (
                  <Check className="h-3 w-3" />
                ) : (
                  <X className="h-3 w-3" />
                )}
                {tool.name}
              </span>
            ))}
          </div>
          <div
            className="flex items-center gap-1.5 text-[var(--m3-on-surface-variant)]"
            title="Scripts folder"
          >
            <FolderOpen className="h-3.5 w-3.5 shrink-0" />
            <span className="font-mono text-[10px] break-all">
              {overview.scriptsDir}
            </span>
          </div>
        </div>

        <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
          Desktop player only. Local only.
        </p>
      </div>

      {error && (
        <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
          {error}
        </div>
      )}
      {notice && (
        <div className="rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-300">
          {notice}
        </div>
      )}

      {/* Curated Plugins */}
      <div className="space-y-3">
        <h4 className="text-xs font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
          Plugins
        </h4>

        <div className="grid gap-3 md:grid-cols-2">
          {curatedPlugins.map((plugin) => {
            const isBusy = busyId === plugin.id;
            const confirmingRemove = confirmUninstallId === plugin.id;
            return (
              <div
                key={plugin.id}
                data-testid={`mpv-plugin-card-${plugin.id}`}
                className="flex flex-col justify-between gap-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4"
              >
                <div className="space-y-2">
                  <div className="flex items-start justify-between gap-2">
                    <div>
                      <div className="flex items-center gap-2">
                        <span className="text-sm font-semibold text-[var(--m3-on-surface)]">
                          {plugin.name}
                        </span>
                        {plugin.installed ? (
                          <span
                            className={`rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                              plugin.enabled && overview.config.enabled
                                ? "bg-emerald-500/15 text-emerald-300"
                                : "bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]"
                            }`}
                          >
                            {plugin.enabled && overview.config.enabled
                              ? "Active"
                              : "Paused"}
                          </span>
                        ) : (
                          <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 text-[10px] text-[var(--m3-on-surface-variant)]">
                            Not installed
                          </span>
                        )}
                      </div>
                      {plugin.homepageUrl && plugin.repo && (
                        <a
                          href={plugin.homepageUrl}
                          target="_blank"
                          rel="noopener noreferrer"
                          onClick={(e) => {
                            e.preventDefault();
                            if (!plugin.homepageUrl) return;
                            void services.openExternalUrl(plugin.homepageUrl).catch((err) => {
                              setError(err instanceof Error ? err.message : String(err));
                            });
                          }}
                          className="mt-0.5 inline-flex items-center gap-1 text-[11px] text-[var(--m3-primary)] hover:underline cursor-pointer"
                        >
                          {plugin.repo}
                          <ExternalLink className="h-3 w-3" />
                        </a>
                      )}
                    </div>

                    {plugin.installed && (
                      <label className="inline-flex cursor-pointer items-center gap-1.5 text-xs text-[var(--m3-on-surface)]">
                        <input
                          type="checkbox"
                          aria-label={`Enable ${plugin.name}`}
                          checked={plugin.enabled}
                          disabled={isBusy}
                          onChange={() => void handleTogglePlugin(plugin)}
                          className="accent-[var(--m3-primary)]"
                        />
                        Enabled
                      </label>
                    )}
                  </div>

                  <p className="text-xs text-[var(--m3-on-surface-variant)] leading-relaxed">
                    {plugin.description}
                  </p>

                  <div className="flex flex-wrap items-center gap-2 pt-0.5 text-[11px]">
                    {plugin.defaultKeybinding && (
                      <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 py-0.5 font-mono text-[var(--m3-on-surface)]">
                        <Keyboard className="h-3 w-3 text-[var(--m3-on-surface-variant)]" />
                        {plugin.defaultKeybinding}
                      </span>
                    )}
                    {plugin.requiredTool && (
                      <span
                        className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono ${
                          plugin.requiredToolAvailable
                            ? "bg-emerald-500/10 text-emerald-300"
                            : "bg-amber-500/15 text-amber-300"
                        }`}
                      >
                        {plugin.requiredTool}
                        {plugin.requiredToolAvailable ? "" : " missing"}
                      </span>
                    )}
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border-subtle)] pt-3">
                  <button
                    type="button"
                    onClick={() => void handleInstall(plugin)}
                    disabled={isBusy}
                    className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer disabled:opacity-50"
                  >
                    {isBusy ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Download className="h-3.5 w-3.5" />
                    )}
                    {plugin.installed ? "Update" : "Install"}
                  </button>

                  <button
                    type="button"
                    onClick={() =>
                      void handleOpenOptEditor(plugin.scriptOptName)
                    }
                    disabled={loadingOpt}
                    className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    <FileCode2 className="h-3.5 w-3.5" />
                    {plugin.scriptOptName}.conf
                  </button>

                  {plugin.installed &&
                    (confirmingRemove ? (
                      <div className="ml-auto inline-flex items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() => void handleUninstall(plugin)}
                          disabled={isBusy}
                          className="rounded-full bg-rose-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-rose-500 cursor-pointer"
                        >
                          Confirm Remove
                        </button>
                        <button
                          type="button"
                          onClick={() => setConfirmUninstallId(null)}
                          className="rounded-full border border-[var(--border-subtle)] px-2.5 py-1 text-[11px] text-[var(--m3-on-surface-variant)] cursor-pointer"
                        >
                          Cancel
                        </button>
                      </div>
                    ) : (
                      <button
                        type="button"
                        onClick={() => setConfirmUninstallId(plugin.id)}
                        className="ml-auto inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] px-2.5 py-1.5 text-xs text-rose-300 hover:bg-rose-500/10 cursor-pointer"
                        title={`Remove ${plugin.name}`}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        Remove
                      </button>
                    ))}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* Custom Scripts */}
      <div className="space-y-2.5">
        <h4 className="text-xs font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
          Custom scripts
        </h4>

        {customPlugins.length === 0 ? (
          <div className="rounded-2xl border border-dashed border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4 text-xs text-[var(--m3-on-surface-variant)]">
            No custom scripts. Add <span className="font-mono">.lua</span>,{" "}
            <span className="font-mono">.js</span>, or script folders to{" "}
            <span className="font-mono text-[var(--m3-on-surface)]">
              {overview.scriptsDir}
            </span>{" "}
            and refresh.
          </div>
        ) : (
          <div className="space-y-2">
            {customPlugins.map((plugin) => (
              <div
                key={plugin.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 py-2.5"
              >
                <div className="min-w-0">
                  <div className="text-xs font-semibold text-[var(--m3-on-surface)]">
                    {plugin.name}
                  </div>
                  {plugin.entryPath && (
                    <div className="truncate font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                      {plugin.entryPath}
                    </div>
                  )}
                </div>
                <div className="flex items-center gap-2">
                  <label className="inline-flex cursor-pointer items-center gap-1.5 text-xs">
                    <input
                      type="checkbox"
                      checked={plugin.enabled}
                      disabled={busyId === plugin.id}
                      onChange={() => void handleTogglePlugin(plugin)}
                      className="accent-[var(--m3-primary)]"
                    />
                    Enabled
                  </label>
                  <button
                    type="button"
                    onClick={() =>
                      void handleOpenOptEditor(plugin.scriptOptName)
                    }
                    className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                  >
                    {plugin.scriptOptName}.conf
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleUninstall(plugin)}
                    disabled={busyId === plugin.id}
                    className="rounded-full border border-[var(--border-subtle)] p-1.5 text-rose-300 hover:bg-rose-500/10 cursor-pointer"
                    title={`Remove ${plugin.name}`}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Inline script-opts/*.conf Editor */}
      {editingOpt && (
        <div
          data-testid="mpv-script-opt-editor"
          className="rounded-2xl border border-[var(--m3-primary)]/40 bg-[var(--m3-surface-low)] p-4 space-y-3"
        >
          <div className="flex items-center justify-between gap-2">
            <div>
              <h4 className="font-mono text-xs font-semibold text-[var(--m3-on-surface)]">
                {editingOpt.name}.conf
              </h4>
              <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                One <span className="font-mono">key=value</span> per line, no
                spaces around <span className="font-mono">=</span>.
              </p>
            </div>
            <button
              type="button"
              onClick={() => setEditingOpt(null)}
              aria-label="Close config editor"
              className="rounded-full p-1 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
          <textarea
            aria-label={`${editingOpt.name}.conf`}
            value={optDraft}
            onChange={(e) => setOptDraft(e.target.value)}
            rows={10}
            spellCheck={false}
            className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] p-3 font-mono text-xs text-[var(--m3-on-surface)] outline-none focus:border-[var(--m3-primary)]"
          />
          <div className="flex items-center justify-end gap-2">
            <button
              type="button"
              onClick={() => setEditingOpt(null)}
              className="rounded-full border border-[var(--border-subtle)] px-3 py-1.5 text-xs text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={() => void handleSaveOpt()}
              disabled={savingOpt}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3.5 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer disabled:opacity-50"
            >
              {savingOpt ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Save className="h-3.5 w-3.5" />
              )}
              Save
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
