import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import {
  AlertCircle,
  ArrowLeft,
  CheckCircle2,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  FileArchive,
  FileText,
  KeyRound,
  Loader2,
  PlugZap,
  Search,
  Subtitles,
  X,
} from "lucide-react";
import type {
  AppServices,
  JimakuArchivePreview,
  JimakuConfigSummary,
  JimakuEntry,
  JimakuFile,
  JimakuTestResult,
  VideoSubtitleTrack,
} from "../services/types";

interface JimakuSearchModalProps {
  services: AppServices;
  unitUid: string;
  workTitle: string;
  unitLabel?: string | null;
  initialAnilistId?: number | null;
  onAttached: (track: VideoSubtitleTrack) => void;
  onClose: () => void;
}

export function extractEpisodeNumberFromLabel(label?: string | null): number | null {
  if (!label) return null;
  const trimmed = label.trim();
  if (!trimmed) return null;
  const seMatch = /S\d+\s*E(\d+)/i.exec(trimmed);
  if (seMatch) {
    const n = Number.parseInt(seMatch[1], 10);
    return Number.isFinite(n) && n > 0 ? n : null;
  }
  const epMatch = /(?:ep(?:isode)?\.?\s*|#|第)(\d+)/i.exec(trimmed);
  if (epMatch) {
    const n = Number.parseInt(epMatch[1], 10);
    return Number.isFinite(n) && n > 0 ? n : null;
  }
  const bareMatch = /^\s*0*(\d+)\s*$/.exec(trimmed);
  if (bareMatch) {
    const n = Number.parseInt(bareMatch[1], 10);
    return Number.isFinite(n) && n > 0 ? n : null;
  }
  return null;
}

function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function JimakuSearchModal({
  services,
  unitUid,
  workTitle,
  unitLabel,
  initialAnilistId,
  onAttached,
  onClose,
}: JimakuSearchModalProps) {
  const initialEp = extractEpisodeNumberFromLabel(unitLabel);

  const [config, setConfig] = useState<JimakuConfigSummary | null>(null);
  const [loadingConfig, setLoadingConfig] = useState(true);
  const [editingKey, setEditingKey] = useState(false);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [savingKey, setSavingKey] = useState(false);
  const [testingKey, setTestingKey] = useState(false);
  const [testResult, setTestResult] = useState<JimakuTestResult | null>(null);

  const [query, setQuery] = useState(workTitle.trim());
  const [includeAnime, setIncludeAnime] = useState(true);
  const [includeMovies, setIncludeMovies] = useState(false);
  const [includeTv, setIncludeTv] = useState(false);

  const [searching, setSearching] = useState(false);
  const [entries, setEntries] = useState<JimakuEntry[]>([]);
  const [hasSearched, setHasSearched] = useState(false);

  const [selectedEntry, setSelectedEntry] = useState<JimakuEntry | null>(null);
  const [episodeFilter, setEpisodeFilter] = useState<string>(
    initialEp ? String(initialEp) : "",
  );
  const [files, setFiles] = useState<JimakuFile[]>([]);
  const [loadingFiles, setLoadingFiles] = useState(false);

  const [inspectingArchiveUrl, setInspectingArchiveUrl] = useState<string | null>(
    null,
  );
  const [archivePreview, setArchivePreview] = useState<{
    file: JimakuFile;
    preview: JimakuArchivePreview;
  } | null>(null);

  const [downloadingKey, setDownloadingKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const initialSearchDoneRef = useRef(false);

  const runSearch = useCallback(
    async (opts?: {
      queryText?: string;
      anilistId?: number | null;
      anime?: boolean;
      movies?: boolean;
      tv?: boolean;
    }) => {
      const q = (opts?.queryText ?? query).trim();
      const aid = opts?.anilistId ?? null;
      if (!q && !aid) {
        setError("Enter a show title to search Jimaku.");
        return;
      }
      setSearching(true);
      setError(null);
      setSelectedEntry(null);
      setArchivePreview(null);
      try {
        const res = await services.searchJimakuEntries({
          query: q || null,
          anilistId: aid,
          anime: opts?.anime ?? includeAnime,
          movies: opts?.movies ?? includeMovies,
          tv: opts?.tv ?? includeTv,
        });
        setEntries(res);
        setHasSearched(true);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setSearching(false);
      }
    },
    [includeAnime, includeMovies, includeTv, query, services],
  );

  const runSearchRef = useRef(runSearch);
  runSearchRef.current = runSearch;

  useEffect(() => {
    let active = true;
    setLoadingConfig(true);
    setError(null);
    void services
      .getJimakuConfig()
      .then((summary) => {
        if (!active) return;
        setConfig(summary);
        if (!summary.hasApiKey) {
          setEditingKey(true);
        } else if (!initialSearchDoneRef.current && (workTitle.trim() || initialAnilistId)) {
          initialSearchDoneRef.current = true;
          void runSearchRef.current({
            queryText: workTitle.trim(),
            anilistId: initialAnilistId ?? null,
          });
        }
      })
      .catch((err) => {
        if (!active) return;
        setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoadingConfig(false);
      });
    return () => {
      active = false;
    };
  }, [initialAnilistId, services, workTitle]);

  const loadEntryFiles = useCallback(
    async (entry: JimakuEntry, epText: string) => {
      setSelectedEntry(entry);
      setArchivePreview(null);
      setLoadingFiles(true);
      setError(null);
      const parsedEp = epText.trim() ? Number.parseInt(epText.trim(), 10) : null;
      const validEp =
        parsedEp !== null && Number.isFinite(parsedEp) && parsedEp > 0
          ? parsedEp
          : null;
      try {
        const list = await services.listJimakuEntryFiles(entry.id, validEp, null);
        setFiles(list);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        setFiles([]);
      } finally {
        setLoadingFiles(false);
      }
    },
    [services],
  );

  const handleSaveApiKey = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = apiKeyInput.trim();
    if (!trimmed) {
      setError("Paste your Jimaku API key first.");
      return;
    }
    setSavingKey(true);
    setError(null);
    setTestResult(null);
    try {
      const next = await services.saveJimakuConfig({ apiKey: trimmed });
      setConfig(next);
      setApiKeyInput("");
      setShowKey(false);
      setEditingKey(false);
      if (query.trim() || initialAnilistId) {
        await runSearch({
          queryText: query.trim(),
          anilistId: initialAnilistId ?? null,
        });
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingKey(false);
    }
  };

  const handleTestApiKey = async () => {
    setTestingKey(true);
    setError(null);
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
      setTestingKey(false);
    }
  };

  const handleAttachFile = async (
    file: JimakuFile,
    archiveMember?: string | null,
  ) => {
    const busyId = `${file.url}::${archiveMember ?? ""}`;
    setDownloadingKey(busyId);
    setError(null);
    try {
      const track = await services.downloadJimakuSubtitle({
        unitUid,
        fileUrl: file.url,
        fileName: file.name,
        archiveMember: archiveMember ?? null,
      });
      onAttached(track);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setDownloadingKey(null);
    }
  };

  const handleInspectArchive = async (file: JimakuFile) => {
    setInspectingArchiveUrl(file.url);
    setError(null);
    try {
      const preview = await services.inspectJimakuArchive({
        fileUrl: file.url,
        fileName: file.name,
      });
      if (preview.entries.length === 1) {
        await handleAttachFile(file, preview.entries[0].memberPath);
        return;
      }
      setArchivePreview({ file, preview });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setInspectingArchiveUrl(null);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
      aria-label="Search Jimaku Subtitles"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="flex max-h-[85vh] w-full max-w-2xl flex-col overflow-hidden rounded-3xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] shadow-2xl">
        {/* Header */}
        <div className="flex items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-5 py-3.5">
          <div className="flex min-w-0 items-center gap-2.5">
            <Subtitles className="h-4 w-4 shrink-0 text-[var(--m3-primary)]" />
            <div className="min-w-0">
              <h2 className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                Search Jimaku Subtitles
              </h2>
              <p className="truncate text-[11px] text-[var(--m3-on-surface-variant)]">
                {workTitle}
                {unitLabel ? ` · ${unitLabel}` : ""}
              </p>
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            {config?.hasApiKey && (
              <button
                type="button"
                onClick={() => {
                  setEditingKey((v) => !v);
                  setTestResult(null);
                }}
                className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11px] font-medium transition cursor-pointer ${
                  editingKey
                    ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <KeyRound className="h-3 w-3" />
                {config.apiKeyHint ? `Key ${config.apiKeyHint}` : "API Key"}
              </button>
            )}
            <button
              type="button"
              onClick={onClose}
              aria-label="Close Jimaku search"
              className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="flex-1 space-y-4 overflow-y-auto p-5 text-xs">
          {loadingConfig ? (
            <div className="flex items-center justify-center gap-2 py-12 text-[var(--m3-on-surface-variant)]">
              <Loader2 className="h-4 w-4 animate-spin" />
              Checking Jimaku configuration…
            </div>
          ) : (
            <>
              {/* Inline API Key Form (shown automatically if unconfigured, or when user clicks API Key button) */}
              {(!config?.hasApiKey || editingKey) && (
                <form
                  onSubmit={(e) => void handleSaveApiKey(e)}
                  className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-0.5">
                      <div className="flex items-center gap-1.5 font-semibold text-[var(--m3-on-surface)]">
                        <KeyRound className="h-3.5 w-3.5 text-[var(--m3-primary)]" />
                        {config?.hasApiKey
                          ? "Update Jimaku API Key"
                          : "Connect Your Jimaku API Key"}
                      </div>
                      <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                        Jimaku requires a free personal API key from your
                        jimaku.cc account. Your key is saved locally on this
                        device only.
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
                      className="inline-flex shrink-0 items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                    >
                      <ExternalLink className="h-3 w-3" />
                      jimaku.cc/account
                    </a>
                  </div>

                  <div className="relative flex items-center">
                    <input
                      type={showKey ? "text" : "password"}
                      aria-label="Jimaku API Key"
                      value={apiKeyInput}
                      onChange={(e) => setApiKeyInput(e.target.value)}
                      autoComplete="off"
                      spellCheck={false}
                      placeholder="Paste your Jimaku API key…"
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

                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="submit"
                      disabled={savingKey || !apiKeyInput.trim()}
                      className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                    >
                      {savingKey && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                      Save & Continue
                    </button>
                    <button
                      type="button"
                      disabled={testingKey || (!apiKeyInput.trim() && !config?.hasApiKey)}
                      onClick={() => void handleTestApiKey()}
                      className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                    >
                      {testingKey ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <PlugZap className="h-3.5 w-3.5" />
                      )}
                      Test Key
                    </button>
                    {config?.hasApiKey && (
                      <button
                        type="button"
                        onClick={() => setEditingKey(false)}
                        className="rounded-full px-3 py-1.5 text-xs text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                      >
                        Cancel
                      </button>
                    )}
                  </div>

                  {testResult && (
                    <div
                      className={`flex items-start gap-1.5 rounded-xl border px-3 py-2 text-[11px] ${
                        testResult.ok
                          ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-300"
                          : "border-rose-500/35 bg-rose-500/10 text-rose-300"
                      }`}
                    >
                      {testResult.ok ? (
                        <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      ) : (
                        <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      )}
                      <span>{testResult.message}</span>
                    </div>
                  )}
                </form>
              )}

              {error && (
                <div className="flex items-start gap-2 rounded-2xl border border-rose-500/35 bg-rose-500/10 px-3.5 py-2.5 text-xs text-rose-300">
                  <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{error}</span>
                </div>
              )}

              {/* Search & Browse UI (when API key is configured) */}
              {config?.hasApiKey && (
                <>
                  {/* Search Form */}
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      void runSearch();
                    }}
                    className="space-y-2.5"
                  >
                    <div className="flex items-center gap-2">
                      <div className="relative flex flex-1 items-center">
                        <Search className="pointer-events-none absolute left-3 h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
                        <input
                          type="search"
                          aria-label="Search Jimaku title"
                          value={query}
                          onChange={(e) => setQuery(e.target.value)}
                          placeholder="Search anime, movie, or drama title (EN or JP)…"
                          className="h-9 w-full rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] pl-9 pr-3 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
                        />
                      </div>
                      <button
                        type="submit"
                        disabled={searching}
                        className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                      >
                        {searching ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Search className="h-3.5 w-3.5" />
                        )}
                        Search
                      </button>
                    </div>

                    <div className="flex flex-wrap items-center gap-3 text-[11px] text-[var(--m3-on-surface-variant)]">
                      <label className="inline-flex items-center gap-1.5 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={includeAnime}
                          onChange={(e) => setIncludeAnime(e.target.checked)}
                          className="accent-[var(--m3-primary)]"
                        />
                        Anime
                      </label>
                      <label className="inline-flex items-center gap-1.5 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={includeMovies}
                          onChange={(e) => setIncludeMovies(e.target.checked)}
                          className="accent-[var(--m3-primary)]"
                        />
                        Movies
                      </label>
                      <label className="inline-flex items-center gap-1.5 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={includeTv}
                          onChange={(e) => setIncludeTv(e.target.checked)}
                          className="accent-[var(--m3-primary)]"
                        />
                        TV / Drama
                      </label>
                    </div>
                  </form>

                  {/* View 3: Inside a ZIP subtitle pack */}
                  {archivePreview ? (
                    <div className="space-y-3">
                      <div className="flex items-center justify-between gap-2">
                        <button
                          type="button"
                          onClick={() => setArchivePreview(null)}
                          className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--m3-primary)] hover:underline cursor-pointer"
                        >
                          <ArrowLeft className="h-3.5 w-3.5" />
                          Back to files
                        </button>
                        <span className="truncate font-mono text-[11px] text-[var(--m3-on-surface-variant)]">
                          {archivePreview.preview.archiveName}
                        </span>
                      </div>

                      {archivePreview.preview.entries.length === 0 ? (
                        <p className="py-6 text-center text-[var(--m3-on-surface-variant)]">
                          No supported .srt, .ass, .ssa, or .vtt files found in this archive.
                        </p>
                      ) : (
                        <div className="space-y-1.5">
                          {archivePreview.preview.entries.map((member) => {
                            const key = `${archivePreview.file.url}::${member.memberPath}`;
                            const busy = downloadingKey === key;
                            return (
                              <div
                                key={member.memberPath}
                                className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2"
                              >
                                <div className="min-w-0 flex-1">
                                  <div className="truncate font-mono text-xs text-[var(--m3-on-surface)]">
                                    {member.displayName}
                                  </div>
                                  <div className="text-[10px] text-[var(--m3-on-surface-variant)]">
                                    {member.extension.toUpperCase()} ·{" "}
                                    {formatFileSize(member.size)}
                                  </div>
                                </div>
                                <button
                                  type="button"
                                  disabled={Boolean(downloadingKey)}
                                  onClick={() =>
                                    void handleAttachFile(
                                      archivePreview.file,
                                      member.memberPath,
                                    )
                                  }
                                  className="inline-flex shrink-0 items-center gap-1 rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                                >
                                  {busy ? (
                                    <Loader2 className="h-3 w-3 animate-spin" />
                                  ) : (
                                    <Download className="h-3 w-3" />
                                  )}
                                  Attach
                                </button>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>
                  ) : selectedEntry ? (
                    /* View 2: Files for selected entry */
                    <div className="space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3.5 py-2.5">
                        <div className="min-w-0">
                          <button
                            type="button"
                            onClick={() => {
                              setSelectedEntry(null);
                              setFiles([]);
                            }}
                            className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--m3-primary)] hover:underline cursor-pointer"
                          >
                            <ArrowLeft className="h-3.5 w-3.5" />
                            All results
                          </button>
                          <div className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                            {selectedEntry.japaneseName || selectedEntry.name}
                          </div>
                          {selectedEntry.englishName && (
                            <div className="truncate text-[11px] text-[var(--m3-on-surface-variant)]">
                              {selectedEntry.englishName}
                            </div>
                          )}
                        </div>

                        <div className="flex items-center gap-1.5">
                          <label className="flex items-center gap-1 text-[11px] text-[var(--m3-on-surface-variant)]">
                            <span>Ep</span>
                            <input
                              type="number"
                              min={1}
                              aria-label="Episode number filter"
                              value={episodeFilter}
                              onChange={(e) => setEpisodeFilter(e.target.value)}
                              placeholder="All"
                              className="h-7 w-16 rounded-lg border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2 font-mono text-xs text-[var(--m3-on-surface)]"
                            />
                          </label>
                          <button
                            type="button"
                            onClick={() =>
                              void loadEntryFiles(selectedEntry, episodeFilter)
                            }
                            className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-2.5 py-1 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                          >
                            Filter
                          </button>
                          {episodeFilter && (
                            <button
                              type="button"
                              onClick={() => {
                                setEpisodeFilter("");
                                void loadEntryFiles(selectedEntry, "");
                              }}
                              className="rounded-full px-2 py-1 text-[11px] text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              Show All
                            </button>
                          )}
                        </div>
                      </div>

                      {loadingFiles ? (
                        <div className="flex items-center justify-center gap-2 py-8 text-[var(--m3-on-surface-variant)]">
                          <Loader2 className="h-4 w-4 animate-spin" />
                          Loading subtitle files…
                        </div>
                      ) : files.length === 0 ? (
                        <div className="space-y-2 py-8 text-center text-[var(--m3-on-surface-variant)]">
                          <p>
                            No subtitle files matched
                            {episodeFilter ? ` episode ${episodeFilter}` : ""}.
                          </p>
                          {episodeFilter && (
                            <button
                              type="button"
                              onClick={() => {
                                setEpisodeFilter("");
                                void loadEntryFiles(selectedEntry, "");
                              }}
                              className="rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-1 text-[11px] font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              Show All Episodes & Packs
                            </button>
                          )}
                        </div>
                      ) : (
                        <div className="space-y-1.5">
                          {files.map((file) => {
                            const busy =
                              downloadingKey === `${file.url}::` ||
                              inspectingArchiveUrl === file.url;
                            return (
                              <div
                                key={`${file.url}-${file.name}`}
                                className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2.5"
                              >
                                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                                  {file.isArchive ? (
                                    <FileArchive className="h-4 w-4 shrink-0 text-amber-400" />
                                  ) : (
                                    <FileText className="h-4 w-4 shrink-0 text-[var(--m3-primary)]" />
                                  )}
                                  <div className="min-w-0">
                                    <div className="truncate font-mono text-xs text-[var(--m3-on-surface)]">
                                      {file.name}
                                    </div>
                                    <div className="text-[10px] text-[var(--m3-on-surface-variant)]">
                                      {file.extension.toUpperCase()} ·{" "}
                                      {formatFileSize(file.size)}
                                    </div>
                                  </div>
                                </div>

                                <button
                                  type="button"
                                  disabled={
                                    Boolean(downloadingKey) ||
                                    Boolean(inspectingArchiveUrl)
                                  }
                                  onClick={() =>
                                    file.isArchive
                                      ? void handleInspectArchive(file)
                                      : void handleAttachFile(file)
                                  }
                                  className="inline-flex shrink-0 items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
                                >
                                  {busy ? (
                                    <Loader2 className="h-3 w-3 animate-spin" />
                                  ) : file.isArchive ? (
                                    <FileArchive className="h-3 w-3" />
                                  ) : (
                                    <Download className="h-3 w-3" />
                                  )}
                                  {file.isArchive ? "Open Pack" : "Attach"}
                                </button>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>
                  ) : (
                    /* View 1: Entry search results */
                    <div className="space-y-2">
                      {searching ? (
                        <div className="flex items-center justify-center gap-2 py-8 text-[var(--m3-on-surface-variant)]">
                          <Loader2 className="h-4 w-4 animate-spin" />
                          Searching Jimaku…
                        </div>
                      ) : entries.length === 0 ? (
                        hasSearched ? (
                          <div className="py-8 text-center text-[var(--m3-on-surface-variant)]">
                            No matching shows found on Jimaku. Try the Japanese
                            or romaji title.
                          </div>
                        ) : null
                      ) : (
                        entries.map((entry) => (
                          <button
                            key={entry.id}
                            type="button"
                            onClick={() =>
                              void loadEntryFiles(entry, episodeFilter)
                            }
                            className="flex w-full items-center justify-between gap-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-4 py-3 text-left transition hover:border-[var(--m3-primary)]/50 hover:bg-[var(--m3-surface-high)] cursor-pointer"
                          >
                            <div className="min-w-0 space-y-0.5">
                              <div className="truncate text-sm font-semibold text-[var(--m3-on-surface)]">
                                {entry.japaneseName || entry.name}
                              </div>
                              <div className="truncate text-[11px] text-[var(--m3-on-surface-variant)]">
                                {[entry.name, entry.englishName]
                                  .filter(
                                    (t, idx, arr) =>
                                      Boolean(t) &&
                                      t !== entry.japaneseName &&
                                      arr.indexOf(t) === idx,
                                  )
                                  .join(" · ")}
                              </div>
                            </div>
                            <div className="flex shrink-0 items-center gap-1.5 text-[10px] font-medium text-[var(--m3-on-surface-variant)]">
                              {entry.flags.anime && <span>Anime</span>}
                              {entry.flags.movie && <span>Movie</span>}
                              {entry.anilistId && (
                                <span className="font-mono">
                                  AL#{entry.anilistId}
                                </span>
                              )}
                            </div>
                          </button>
                        ))
                      )}
                    </div>
                  )}
                </>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
