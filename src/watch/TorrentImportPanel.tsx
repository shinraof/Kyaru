import { useMemo, useState, type FormEvent } from "react";
import {
  Download,
  FileUp,
  Link2,
  Loader2,
  Radio,
  Search,
  ShieldCheck,
  Subtitles,
} from "lucide-react";
import type {
  AppServices,
  ImportTorrentResult,
  NyaaCategory,
  NyaaFilter,
  NyaaSearchResult,
  TorrentInspectResult,
  TorrentMode,
  WatchShelfWork,
} from "../services/types";

export interface TorrentImportPanelProps {
  services: AppServices;
  existingShows: WatchShelfWork[];
  defaultWorkUid?: string | null;
  onCancel: () => void;
  onImported: (result: ImportTorrentResult) => void;
}

type SourceTab = "search" | "magnet";

const NYAA_CATEGORIES: Array<{ value: NyaaCategory; label: string }> = [
  { value: "anime_raw", label: "Anime · Raw" },
  { value: "anime_all", label: "Anime · All" },
  { value: "anime_non_english", label: "Anime · Non-English" },
  { value: "anime_english", label: "Anime · English" },
  { value: "live_action_raw", label: "Live Action · Raw" },
  { value: "all", label: "All" },
];

const NYAA_FILTERS: Array<{ value: NyaaFilter; label: string }> = [
  { value: "none", label: "No filter" },
  { value: "no_remakes", label: "No remakes" },
  { value: "trusted_only", label: "Trusted only" },
];

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 || i === 0 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

function fileBaseName(path: string): string {
  return path.split(/[/\\]/).pop() ?? path;
}

function errMsg(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function TorrentImportPanel({
  services,
  existingShows,
  defaultWorkUid = null,
  onCancel,
  onImported,
}: TorrentImportPanelProps) {
  const [source, setSource] = useState<SourceTab>("search");
  const [error, setError] = useState<string | null>(null);

  // Nyaa search
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<NyaaCategory>("anime_raw");
  const [filter, setFilter] = useState<NyaaFilter>("none");
  const [searching, setSearching] = useState(false);
  const [results, setResults] = useState<NyaaSearchResult[] | null>(null);

  // Magnet / file
  const [magnet, setMagnet] = useState("");
  const [torrentFile, setTorrentFile] = useState<{ name: string; base64: string } | null>(
    null,
  );

  // Inspect + import
  const [inspecting, setInspecting] = useState<string | null>(null);
  const [inspected, setInspected] = useState<TorrentInspectResult | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [workUid, setWorkUid] = useState<string>(defaultWorkUid ?? "");
  const [workTitle, setWorkTitle] = useState("");
  const [importing, setImporting] = useState<TorrentMode | null>(null);

  const videoFiles = useMemo(
    () => inspected?.files.filter((f) => f.kind === "video") ?? [],
    [inspected],
  );
  const selectedBytes = useMemo(() => {
    if (!inspected) return 0;
    let total = 0;
    for (const f of inspected.files) {
      if (!selected.has(f.index)) continue;
      total += f.size;
      if (f.pairedSubtitleIndex != null) {
        total += inspected.files[f.pairedSubtitleIndex]?.size ?? 0;
      }
    }
    return total;
  }, [inspected, selected]);

  const runInspect = async (
    key: string,
    input: { magnet?: string; torrentUrl?: string; torrentBase64?: string },
  ) => {
    setInspecting(key);
    setError(null);
    setInspected(null);
    try {
      const info = await services.inspectTorrent(input);
      setInspected(info);
      setSelected(
        new Set(info.files.filter((f) => f.kind === "video").map((f) => f.index)),
      );
      if (!workUid) setWorkTitle(info.suggestedTitle);
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setInspecting(null);
    }
  };

  const handleSearch = async (e: FormEvent) => {
    e.preventDefault();
    if (!query.trim()) return;
    setSearching(true);
    setError(null);
    setInspected(null);
    try {
      setResults(await services.searchNyaa({ query: query.trim(), category, filter }));
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setSearching(false);
    }
  };

  const handlePickTorrentFile = async (file: File | null) => {
    if (!file) return;
    const bytes = new Uint8Array(await file.arrayBuffer());
    let binary = "";
    for (let i = 0; i < bytes.length; i += 0x8000) {
      binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    }
    setTorrentFile({ name: file.name, base64: btoa(binary) });
    setMagnet("");
  };

  const handleImport = async (mode: TorrentMode) => {
    if (!inspected) return;
    const indices = [...selected];
    if (indices.length === 0) {
      setError("Select at least one episode.");
      return;
    }
    setImporting(mode);
    setError(null);
    try {
      const res = await services.importTorrent({
        infoHash: inspected.infoHash,
        mode,
        workUid: workUid || null,
        workTitle: workUid ? null : workTitle.trim() || inspected.suggestedTitle,
        selectedFileIndices: indices,
      });
      onImported(res);
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setImporting(null);
    }
  };

  const toggle = (index: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  };

  const pill = (active: boolean) =>
    `inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-[11px] font-semibold transition cursor-pointer ${
      active
        ? "bg-[var(--m3-secondary-container,var(--m3-primary-container))] text-[var(--m3-on-primary-container)]"
        : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
    }`;
  const inputCls =
    "w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2 text-xs text-[var(--m3-on-surface)]";

  return (
    <div className="space-y-4">
      {error && (
        <div
          role="alert"
          className="rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-rose-300"
        >
          {error}
        </div>
      )}

      <div className="flex gap-1.5">
        <button
          type="button"
          className={pill(source === "search")}
          onClick={() => setSource("search")}
        >
          <Search className="h-3 w-3" />
          Search Nyaa
        </button>
        <button
          type="button"
          className={pill(source === "magnet")}
          onClick={() => setSource("magnet")}
        >
          <Link2 className="h-3 w-3" />
          Magnet / .torrent
        </button>
      </div>

      {source === "search" ? (
        <div className="space-y-3">
          <form onSubmit={(e) => void handleSearch(e)} className="space-y-2">
            <div className="flex gap-2">
              <input
                type="search"
                aria-label="Nyaa search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Search Nyaa…"
                className={`${inputCls} flex-1`}
              />
              <button
                type="submit"
                disabled={searching || !query.trim()}
                className="inline-flex items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-semibold text-[var(--m3-on-surface)] disabled:opacity-50 cursor-pointer"
              >
                {searching ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Search className="h-3.5 w-3.5" />
                )}
                Search
              </button>
            </div>
            <div className="grid grid-cols-2 gap-2">
              <select
                aria-label="Nyaa category"
                value={category}
                onChange={(e) => setCategory(e.target.value as NyaaCategory)}
                className={inputCls}
              >
                {NYAA_CATEGORIES.map((c) => (
                  <option key={c.value} value={c.value}>
                    {c.label}
                  </option>
                ))}
              </select>
              <select
                aria-label="Nyaa filter"
                value={filter}
                onChange={(e) => setFilter(e.target.value as NyaaFilter)}
                className={inputCls}
              >
                {NYAA_FILTERS.map((f) => (
                  <option key={f.value} value={f.value}>
                    {f.label}
                  </option>
                ))}
              </select>
            </div>
          </form>

          {results && !inspected && (
            <ul className="max-h-64 space-y-1.5 overflow-y-auto">
              {results.length === 0 && (
                <li className="py-4 text-center text-[var(--m3-on-surface-variant)]">
                  No results
                </li>
              )}
              {results.map((r) => (
                <li
                  key={r.infoHash}
                  className="flex items-center gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] px-3 py-2"
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate font-medium text-[var(--m3-on-surface)]" title={r.title}>
                      {r.title}
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-[10px] text-[var(--m3-on-surface-variant)]">
                      <span>{r.size}</span>
                      <span className="text-emerald-400">▲ {r.seeders}</span>
                      <span>▼ {r.leechers}</span>
                      {r.trusted && (
                        <span className="inline-flex items-center gap-0.5 text-emerald-300">
                          <ShieldCheck className="h-3 w-3" />
                          Trusted
                        </span>
                      )}
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={inspecting !== null}
                    onClick={() =>
                      void runInspect(
                        r.infoHash,
                        r.torrentUrl ? { torrentUrl: r.torrentUrl } : { magnet: r.magnet },
                      )
                    }
                    className="inline-flex shrink-0 items-center gap-1 rounded-full border border-[var(--border-subtle)] px-3 py-1 text-[11px] font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                  >
                    {inspecting === r.infoHash && <Loader2 className="h-3 w-3 animate-spin" />}
                    Select
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : (
        <div className="space-y-2">
          <div className="flex gap-2">
            <input
              type="text"
              aria-label="Magnet link"
              value={magnet}
              onChange={(e) => {
                setMagnet(e.target.value);
                if (e.target.value) setTorrentFile(null);
              }}
              placeholder="magnet:?xt=urn:btih:…"
              className={`${inputCls} flex-1 font-mono`}
            />
            <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-3 py-2 text-xs font-semibold text-[var(--m3-on-surface)]">
              <FileUp className="h-3.5 w-3.5" />
              .torrent
              <input
                type="file"
                accept=".torrent,application/x-bittorrent"
                className="hidden"
                onChange={(e) => {
                  const f = e.target.files?.[0] ?? null;
                  e.target.value = "";
                  void handlePickTorrentFile(f);
                }}
              />
            </label>
          </div>
          {torrentFile && (
            <div className="truncate text-[11px] text-[var(--m3-on-surface-variant)]">
              {torrentFile.name}
            </div>
          )}
          <button
            type="button"
            disabled={inspecting !== null || (!magnet.trim() && !torrentFile)}
            onClick={() =>
              void runInspect(
                "manual",
                torrentFile ? { torrentBase64: torrentFile.base64 } : { magnet: magnet.trim() },
              )
            }
            className="inline-flex items-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface-high)] px-3.5 py-2 text-xs font-semibold text-[var(--m3-on-surface)] disabled:opacity-50 cursor-pointer"
          >
            {inspecting === "manual" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Search className="h-3.5 w-3.5" />
            )}
            Inspect
          </button>
        </div>
      )}

      {inspecting && (
        <div className="flex items-center gap-2 text-[11px] text-[var(--m3-on-surface-variant)]">
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
          Fetching torrent metadata…
        </div>
      )}

      {inspected && (
        <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] p-3.5">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <div className="truncate text-sm font-semibold text-[var(--m3-on-surface)]" title={inspected.name}>
                {inspected.name}
              </div>
              <div className="text-[11px] text-[var(--m3-on-surface-variant)]">
                {videoFiles.length} episode{videoFiles.length === 1 ? "" : "s"} ·{" "}
                {formatBytes(inspected.totalBytes)}
              </div>
            </div>
            <button
              type="button"
              onClick={() => setInspected(null)}
              className="shrink-0 text-[11px] text-[var(--m3-on-surface-variant)] underline cursor-pointer"
            >
              Back
            </button>
          </div>

          <ul className="max-h-56 space-y-1 overflow-y-auto">
            {videoFiles.map((f) => (
              <li key={f.index}>
                <label className="flex cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 hover:bg-[var(--m3-surface-high)]">
                  <input
                    type="checkbox"
                    checked={selected.has(f.index)}
                    onChange={() => toggle(f.index)}
                    className="accent-[var(--m3-primary)]"
                  />
                  <span className="w-12 shrink-0 font-mono text-[11px] text-[var(--m3-on-surface-variant)]">
                    {f.episode != null ? `Ep. ${f.episode}` : "—"}
                  </span>
                  <span className="min-w-0 flex-1 truncate text-[var(--m3-on-surface)]" title={f.path}>
                    {fileBaseName(f.path)}
                  </span>
                  {f.pairedSubtitleIndex != null && (
                    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-semibold text-emerald-300">
                      <Subtitles className="h-3 w-3" />
                      Subtitles paired
                    </span>
                  )}
                  <span className="shrink-0 font-mono text-[10px] text-[var(--m3-on-surface-variant)]">
                    {formatBytes(f.size)}
                  </span>
                </label>
              </li>
            ))}
          </ul>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="block space-y-1">
              <span className="font-medium text-[var(--m3-on-surface-variant)]">Add to Show</span>
              <select
                value={workUid}
                onChange={(e) => setWorkUid(e.target.value)}
                className={inputCls}
              >
                <option value="">New show</option>
                {existingShows.map((s) => (
                  <option key={s.uid} value={s.uid}>
                    {s.title}
                  </option>
                ))}
              </select>
            </label>
            {!workUid && (
              <label className="block space-y-1">
                <span className="font-medium text-[var(--m3-on-surface-variant)]">Show Title</span>
                <input
                  type="text"
                  value={workTitle}
                  onChange={(e) => setWorkTitle(e.target.value)}
                  className={inputCls}
                />
              </label>
            )}
          </div>

          <div className="flex items-center justify-between gap-2 pt-1">
            <span className="text-[11px] text-[var(--m3-on-surface-variant)]">
              {selected.size} selected · {formatBytes(selectedBytes)}
            </span>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={onCancel}
                className="rounded-full px-4 py-2 text-xs font-medium text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={importing !== null || selected.size === 0}
                onClick={() => void handleImport("download")}
                className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
              >
                {importing === "download" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                Download
              </button>
              <button
                type="button"
                disabled={importing !== null || selected.size === 0}
                onClick={() => void handleImport("stream")}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-primary)] disabled:opacity-50 cursor-pointer"
              >
                {importing === "stream" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Radio className="h-3.5 w-3.5" />
                )}
                Stream
              </button>
            </div>
          </div>
        </div>
      )}

    </div>
  );
}
