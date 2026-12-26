import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertCircle,
  ArrowLeft,
  Check,
  Film,
  Loader2,
  Search,
  Server,
  Settings,
  Subtitles,
} from "lucide-react";
import { formatTimestampSeconds } from "../reader/progress";
import type {
  AppServices,
  ImportMediaServerSeriesResult,
  MediaServerLibrary,
  MediaServerSeries,
  MediaServerSeriesDetail,
  MediaServerSummary,
  WatchShelfWork,
} from "../services/types";

export interface MediaServerImportPanelProps {
  services: AppServices;
  existingShows: WatchShelfWork[];
  defaultWorkUid?: string | null;
  onCancel: () => void;
  onImported: (result: ImportMediaServerSeriesResult) => void;
  onOpenSettings?: () => void;
}

function MediaServerPoster({
  services,
  serverUid,
  itemId,
  hasPoster,
  title,
}: {
  services: AppServices;
  serverUid: string;
  itemId: string;
  hasPoster: boolean;
  title: string;
}) {
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (!hasPoster) {
      setUrl(null);
      return;
    }
    let active = true;
    setFailed(false);
    void services
      .getMediaServerPosterUrl(serverUid, itemId)
      .then((resolved) => {
        if (active) setUrl(resolved);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
    };
  }, [services, serverUid, itemId, hasPoster]);

  if (!hasPoster || !url || failed) {
    return (
      <div className="flex h-full w-full items-center justify-center bg-[var(--m3-surface-high)] text-[var(--m3-on-surface-variant)]/45">
        <Film className="h-8 w-8" />
      </div>
    );
  }

  return (
    <img
      src={url}
      alt={title}
      loading="lazy"
      onError={() => setFailed(true)}
      className="h-full w-full object-cover transition duration-300 group-hover:scale-105"
    />
  );
}

export function MediaServerImportPanel({
  services,
  existingShows,
  defaultWorkUid = null,
  onCancel,
  onImported,
  onOpenSettings,
}: MediaServerImportPanelProps) {
  const [servers, setServers] = useState<MediaServerSummary[]>([]);
  const [loadingServers, setLoadingServers] = useState(true);
  const [selectedServerUid, setSelectedServerUid] = useState<string>("");

  const [libraries, setLibraries] = useState<MediaServerLibrary[]>([]);
  const [loadingLibraries, setLoadingLibraries] = useState(false);
  const [selectedLibraryId, setSelectedLibraryId] = useState<string>("");

  const [searchInput, setSearchInput] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [seriesList, setSeriesList] = useState<MediaServerSeries[]>([]);
  const [loadingSeries, setLoadingSeries] = useState(false);

  // Series detail state
  const [selectedSeriesId, setSelectedSeriesId] = useState<string | null>(null);
  const [detail, setDetail] = useState<MediaServerSeriesDetail | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [activeSeason, setActiveSeason] = useState<number | "all">("all");
  const [selectedEpisodeIds, setSelectedEpisodeIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [targetWorkUid, setTargetWorkUid] = useState<string>(
    defaultWorkUid ?? "",
  );
  const [subcategory, setSubcategory] = useState("Anime");

  const [importing, setImporting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedQuery(searchInput.trim());
    }, 260);
    return () => window.clearTimeout(timer);
  }, [searchInput]);

  useEffect(() => {
    let active = true;
    setLoadingServers(true);
    setError(null);
    void services
      .listMediaServers()
      .then((list) => {
        if (!active) return;
        setServers(list);
        if (list.length > 0) {
          setSelectedServerUid((prev) =>
            list.some((s) => s.uid === prev) ? prev : list[0].uid,
          );
        }
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoadingServers(false);
      });
    return () => {
      active = false;
    };
  }, [services]);

  useEffect(() => {
    if (!selectedServerUid) {
      setLibraries([]);
      setSelectedLibraryId("");
      return;
    }
    let active = true;
    setLoadingLibraries(true);
    setError(null);
    setSelectedSeriesId(null);
    setDetail(null);
    void services
      .listMediaServerLibraries(selectedServerUid)
      .then((libs) => {
        if (!active) return;
        setLibraries(libs);
        const preferred =
          libs.find((l) => /anime/i.test(l.name)) ?? libs[0] ?? null;
        setSelectedLibraryId(preferred?.id ?? "");
      })
      .catch((err: unknown) => {
        if (active) {
          setLibraries([]);
          setSelectedLibraryId("");
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (active) setLoadingLibraries(false);
      });
    return () => {
      active = false;
    };
  }, [services, selectedServerUid]);

  useEffect(() => {
    if (!selectedServerUid || !selectedLibraryId) {
      setSeriesList([]);
      return;
    }
    let active = true;
    setLoadingSeries(true);
    setError(null);
    void services
      .listMediaServerSeries(
        selectedServerUid,
        selectedLibraryId,
        debouncedQuery || null,
      )
      .then((items) => {
        if (active) setSeriesList(items);
      })
      .catch((err: unknown) => {
        if (active) {
          setSeriesList([]);
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (active) setLoadingSeries(false);
      });
    return () => {
      active = false;
    };
  }, [services, selectedServerUid, selectedLibraryId, debouncedQuery]);

  const openSeriesDetail = useCallback(
    async (seriesId: string) => {
      if (!selectedServerUid) return;
      setSelectedSeriesId(seriesId);
      setLoadingDetail(true);
      setError(null);
      setActiveSeason("all");
      try {
        const res = await services.getMediaServerSeriesDetail(
          selectedServerUid,
          seriesId,
        );
        setDetail(res);
        setTargetWorkUid(
          res.series.alreadyImportedWorkUid ?? defaultWorkUid ?? "",
        );
        const unimported = res.episodes
          .filter((ep) => !ep.alreadyImportedUnitUid)
          .map((ep) => ep.id);
        setSelectedEpisodeIds(
          new Set(
            unimported.length > 0
              ? unimported
              : res.episodes.map((ep) => ep.id),
          ),
        );
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        setSelectedSeriesId(null);
      } finally {
        setLoadingDetail(false);
      }
    },
    [services, selectedServerUid, defaultWorkUid],
  );

  const visibleEpisodes = useMemo(() => {
    if (!detail) return [];
    if (activeSeason === "all") return detail.episodes;
    return detail.episodes.filter((ep) => ep.seasonNumber === activeSeason);
  }, [detail, activeSeason]);

  const toggleEpisode = (episodeId: string) => {
    setSelectedEpisodeIds((prev) => {
      const next = new Set(prev);
      if (next.has(episodeId)) next.delete(episodeId);
      else next.add(episodeId);
      return next;
    });
  };

  const handleImport = async () => {
    if (!detail || !selectedServerUid || selectedEpisodeIds.size === 0) return;
    setImporting(true);
    setError(null);
    try {
      const result = await services.importMediaServerSeries({
        serverUid: selectedServerUid,
        seriesId: detail.series.id,
        episodeIds: [...selectedEpisodeIds],
        targetWorkUid: targetWorkUid || null,
        subcategory: subcategory.trim() || "Anime",
      });
      onImported(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setImporting(false);
    }
  };

  if (loadingServers) {
    return (
      <div className="flex items-center justify-center gap-2 py-12 text-xs text-[var(--m3-on-surface-variant)]">
        <Loader2 className="h-4 w-4 animate-spin" />
        Loading connected media servers…
      </div>
    );
  }

  if (servers.length === 0) {
    return (
      <div className="space-y-4 py-6 text-center">
        <Server className="mx-auto h-8 w-8 text-[var(--m3-on-surface-variant)]" />
        <div className="space-y-1">
          <p className="text-sm font-semibold text-[var(--m3-on-surface)]">
            No Jellyfin or Plex server connected
          </p>
          <p className="mx-auto max-w-md text-xs text-[var(--m3-on-surface-variant)]">
            Add your Jellyfin or Plex server in Settings → Media Servers to browse shows and import episodes into Kyaru.
          </p>
        </div>
        <div className="flex items-center justify-center gap-2">
          {onOpenSettings && (
            <button
              type="button"
              onClick={onOpenSettings}
              className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] cursor-pointer"
            >
              <Settings className="h-3.5 w-3.5" />
              Open Media Server Settings
            </button>
          )}
          <button
            type="button"
            onClick={onCancel}
            className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            Close
          </button>
        </div>
      </div>
    );
  }

  if (selectedSeriesId) {
    return (
      <div className="space-y-4">
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => {
              setSelectedSeriesId(null);
              setDetail(null);
              setError(null);
            }}
            className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            Back to Series
          </button>
          {detail && (
            <span className="text-[11px] text-[var(--m3-on-surface-variant)] tabular-nums">
              {selectedEpisodeIds.size} of {detail.episodes.length} selected
            </span>
          )}
        </div>

        {error && (
          <div className="flex items-start gap-2 rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
            <span>{error}</span>
          </div>
        )}

        {loadingDetail || !detail ? (
          <div className="flex items-center justify-center gap-2 py-12 text-xs text-[var(--m3-on-surface-variant)]">
            <Loader2 className="h-4 w-4 animate-spin" />
            Loading seasons &amp; episodes…
          </div>
        ) : (
          <>
            <div className="space-y-1 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-4">
              <div className="text-sm font-bold text-[var(--m3-on-surface)]">
                {detail.series.title}
              </div>
              <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
                {[
                  detail.series.year ? String(detail.series.year) : null,
                  `${detail.episodes.length} episode${detail.episodes.length === 1 ? "" : "s"}`,
                  detail.series.alreadyImportedWorkUid ? "Linked in Watch" : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </div>
              {detail.series.overview && (
                <p className="line-clamp-2 pt-1 text-[11px] text-[var(--m3-on-surface-variant)]">
                  {detail.series.overview}
                </p>
              )}
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="block space-y-1">
                <span className="font-medium text-[var(--m3-on-surface-variant)]">
                  Import into Show
                </span>
                <select
                  value={targetWorkUid}
                  onChange={(e) => setTargetWorkUid(e.target.value)}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                >
                  <option value="">Create New Show</option>
                  {existingShows.map((show) => (
                    <option key={show.uid} value={show.uid}>
                      {show.title}
                    </option>
                  ))}
                </select>
              </label>

              <label className="block space-y-1">
                <span className="font-medium text-[var(--m3-on-surface-variant)]">
                  Subcategory
                </span>
                <input
                  type="text"
                  value={subcategory}
                  onChange={(e) => setSubcategory(e.target.value)}
                  placeholder="Anime"
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
                />
              </label>
            </div>

            {/* Season tabs & bulk selection */}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1">
                <button
                  type="button"
                  onClick={() => setActiveSeason("all")}
                  className={`rounded-full px-3 py-1 text-[11px] font-medium cursor-pointer ${
                    activeSeason === "all"
                      ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                      : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                  }`}
                >
                  All
                </button>
                {detail.seasons.map((season) => (
                  <button
                    key={season.id}
                    type="button"
                    onClick={() => setActiveSeason(season.seasonNumber)}
                    className={`rounded-full px-3 py-1 text-[11px] font-medium cursor-pointer ${
                      activeSeason === season.seasonNumber
                        ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                        : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                    }`}
                  >
                    {season.title}
                  </button>
                ))}
              </div>

              <div className="flex items-center gap-2 text-[11px]">
                <button
                  type="button"
                  onClick={() =>
                    setSelectedEpisodeIds(
                      new Set(visibleEpisodes.map((ep) => ep.id)),
                    )
                  }
                  className="text-[var(--m3-primary)] hover:underline cursor-pointer"
                >
                  Select all
                </button>
                <span className="text-[var(--m3-on-surface-variant)]">·</span>
                <button
                  type="button"
                  onClick={() => setSelectedEpisodeIds(new Set())}
                  className="text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)] cursor-pointer"
                >
                  Clear
                </button>
              </div>
            </div>

            {/* Episode checklist */}
            <div className="max-h-64 space-y-1.5 overflow-y-auto pr-1">
              {visibleEpisodes.map((ep) => {
                const checked = selectedEpisodeIds.has(ep.id);
                return (
                  <label
                    key={ep.id}
                    className={`flex cursor-pointer items-center justify-between gap-3 rounded-xl border px-3 py-2 transition ${
                      checked
                        ? "border-[var(--m3-primary)]/60 bg-[var(--m3-primary-container)]/20"
                        : "border-[var(--border-subtle)] bg-[var(--m3-surface-low)] hover:bg-[var(--m3-surface-high)]/60"
                    }`}
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={() => toggleEpisode(ep.id)}
                        className="accent-[var(--m3-primary)]"
                      />
                      <span className="shrink-0 font-mono text-[11px] font-semibold text-[var(--m3-on-surface-variant)] tabular-nums">
                        {ep.numberLabel}
                      </span>
                      <span className="truncate text-xs font-medium text-[var(--m3-on-surface)]">
                        {ep.title}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-2 text-[11px] text-[var(--m3-on-surface-variant)] tabular-nums">
                      {ep.hasJapaneseTextSubs && (
                        <span
                          title="Japanese text subtitles available"
                          className="inline-flex items-center gap-1 text-emerald-300"
                        >
                          <Subtitles className="h-3 w-3" />
                          JA
                        </span>
                      )}
                      {ep.watched ? (
                        <span className="inline-flex items-center gap-0.5 text-[var(--m3-primary)]">
                          <Check className="h-3 w-3" />
                          Watched
                        </span>
                      ) : ep.resumePositionSeconds > 1 ? (
                        <span>
                          {formatTimestampSeconds(ep.resumePositionSeconds)}
                        </span>
                      ) : null}
                      {ep.durationSeconds > 0 && (
                        <span className="font-mono">
                          {formatTimestampSeconds(ep.durationSeconds)}
                        </span>
                      )}
                      {ep.alreadyImportedUnitUid && (
                        <span className="text-[10px] text-[var(--m3-on-surface-variant)]">
                          Imported
                        </span>
                      )}
                    </div>
                  </label>
                );
              })}
            </div>

            <div className="flex items-center justify-end gap-2 pt-2">
              <button
                type="button"
                onClick={onCancel}
                className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={importing || selectedEpisodeIds.size === 0}
                onClick={() => void handleImport()}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
              >
                {importing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Import {selectedEpisodeIds.size} Episode
                {selectedEpisodeIds.size === 1 ? "" : "s"}
              </button>
            </div>
          </>
        )}
      </div>
    );
  }

  return (
    <div className="space-y-4">
      {error && (
        <div className="flex items-start gap-2 rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300">
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
          <span>{error}</span>
        </div>
      )}

      {/* Server & library controls */}
      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <label className="block space-y-1">
          <span className="font-medium text-[var(--m3-on-surface-variant)]">
            Server
          </span>
          <select
            value={selectedServerUid}
            onChange={(e) => setSelectedServerUid(e.target.value)}
            className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]"
          >
            {servers.map((srv) => (
              <option key={srv.uid} value={srv.uid}>
                {srv.name} ({srv.kind === "jellyfin" ? "Jellyfin" : "Plex"})
              </option>
            ))}
          </select>
        </label>

        <label className="block space-y-1">
          <span className="font-medium text-[var(--m3-on-surface-variant)]">
            Library
          </span>
          <select
            value={selectedLibraryId}
            disabled={loadingLibraries || libraries.length === 0}
            onChange={(e) => setSelectedLibraryId(e.target.value)}
            className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)] disabled:opacity-50"
          >
            {libraries.length === 0 ? (
              <option value="">
                {loadingLibraries ? "Loading libraries…" : "No TV libraries found"}
              </option>
            ) : (
              libraries.map((lib) => (
                <option key={lib.id} value={lib.id}>
                  {lib.name}
                  {lib.itemCount != null ? ` (${lib.itemCount})` : ""}
                </option>
              ))
            )}
          </select>
        </label>
      </div>

      {/* Search bar */}
      <div className="relative flex items-center">
        <Search className="pointer-events-none absolute left-3.5 h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
        <input
          type="search"
          value={searchInput}
          onChange={(e) => setSearchInput(e.target.value)}
          placeholder="Search series in library…"
          className="w-full rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] py-2 pl-9 pr-4 text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
        />
      </div>

      {/* Series grid */}
      {loadingSeries || loadingLibraries ? (
        <div className="flex items-center justify-center gap-2 py-12 text-xs text-[var(--m3-on-surface-variant)]">
          <Loader2 className="h-4 w-4 animate-spin" />
          Loading series…
        </div>
      ) : seriesList.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-[var(--border-subtle)] bg-[var(--m3-surface-low)]/50 py-10 text-center text-xs text-[var(--m3-on-surface-variant)]">
          No matching series found in this library.
        </div>
      ) : (
        <div className="grid max-h-[380px] grid-cols-2 gap-3 overflow-y-auto pr-1 sm:grid-cols-3">
          {seriesList.map((series) => (
            <button
              key={series.id}
              type="button"
              onClick={() => void openSeriesDetail(series.id)}
              className="group flex flex-col overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] text-left transition hover:border-[var(--m3-primary)] cursor-pointer"
            >
              <div className="aspect-[2/3] w-full overflow-hidden bg-[var(--m3-surface-high)]">
                <MediaServerPoster
                  services={services}
                  serverUid={series.serverUid}
                  itemId={series.id}
                  hasPoster={series.hasPoster}
                  title={series.title}
                />
              </div>
              <div className="space-y-0.5 p-2.5">
                <div className="line-clamp-2 text-xs font-semibold text-[var(--m3-on-surface)]">
                  {series.title}
                </div>
                <div className="truncate text-[10px] text-[var(--m3-on-surface-variant)] tabular-nums">
                  {[
                    series.year ? String(series.year) : null,
                    series.episodeCount != null
                      ? `${series.episodeCount} eps`
                      : null,
                    series.alreadyImportedWorkUid ? "Imported" : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </div>
              </div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
