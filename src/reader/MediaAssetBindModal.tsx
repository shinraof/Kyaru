import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  FolderOpen,
  Link2,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import type {
  AppServices,
  EpubBookManifest,
  LocalFileFilter,
  MediaAssetInfo,
  Unit,
  Work,
} from "../services/types";

export interface MediaAssetBindModalProps {
  services: AppServices;
  work: Pick<Work, "uid" | "title"> & Partial<Pick<Work, "category">>;
  unit: Pick<
    Unit,
    "uid" | "unitKind" | "numberLabel" | "title" | "mediaAssetUri" | "mediaAssetSha256"
  >;
  onClose: () => void;
  onUnitUpdated: (
    unit: Pick<Unit, "uid" | "mediaAssetUri" | "mediaAssetSha256">,
    info?: MediaAssetInfo,
  ) => void;
  onOpenReader?: (workUid: string, unitUid: string) => void;
}

type BindTab = "upload" | "stream";

function buildLocalFileFilters(
  category?: Work["category"],
): LocalFileFilter[] {
  if (category === "Reading") {
    return [
      {
        name: "Books & Manga",
        extensions: ["epub", "cbz", "cbr", "zip", "pdf", "mokuro"],
      },
      { name: "EPUB Novels", extensions: ["epub"] },
      {
        name: "Manga Archives",
        extensions: ["cbz", "cbr", "zip", "pdf", "mokuro"],
      },
    ];
  }
  if (category === "Watching") {
    return [
      {
        name: "Video Files",
        extensions: ["mkv", "mp4", "webm", "m4v", "mov", "avi", "ts", "m2ts"],
      },
    ];
  }
  if (category === "Listening") {
    return [
      {
        name: "Audio Files",
        extensions: ["mp3", "m4b", "m4a", "flac", "opus", "ogg", "wav", "aac"],
      },
    ];
  }
  return [
    {
      name: "Supported Media",
      extensions: [
        "epub",
        "cbz",
        "cbr",
        "zip",
        "pdf",
        "mokuro",
        "mkv",
        "mp4",
        "webm",
        "m4v",
        "mov",
        "avi",
        "mp3",
        "m4b",
        "m4a",
        "flac",
        "opus",
        "ogg",
        "wav",
        "aac",
      ],
    },
  ];
}

function formatByteSize(bytes: number | null | undefined): string {
  if (bytes == null || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
}

function sourceBadgeLabel(sourceKind: MediaAssetInfo["sourceKind"]): string {
  switch (sourceKind) {
    case "managed":
      return "Managed Vault";
    case "local_path":
      return "Local In-Place";
    case "remote_stream":
      return "Remote Stream";
    default:
      return "Unbound";
  }
}

export function MediaAssetBindModal({
  services,
  work,
  unit,
  onClose,
  onUnitUpdated,
  onOpenReader,
}: MediaAssetBindModalProps) {
  const [tab, setTab] = useState<BindTab>("upload");
  const [info, setInfo] = useState<MediaAssetInfo | null>(null);
  const [epubManifest, setEpubManifest] = useState<EpubBookManifest | null>(null);
  const [streamUrl, setStreamUrl] = useState(
    unit.mediaAssetUri && /^https?:\/\//i.test(unit.mediaAssetUri)
      ? unit.mediaAssetUri
      : "",
  );
  const [dragActive, setDragActive] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    let active = true;
    services
      .inspectUnitMediaAsset(unit.uid)
      .then((res) => {
        if (active) setInfo(res);
      })
      .catch(() => {
        // Non-fatal on offline inspect
      });
    return () => {
      active = false;
    };
  }, [services, unit.uid]);

  useEffect(() => {
    if (
      !info?.exists ||
      info.assetKind !== "epub" ||
      info.sourceKind === "remote_stream"
    ) {
      setEpubManifest(null);
      return;
    }
    let active = true;
    services
      .openUnitEpub(unit.uid)
      .then((manifest) => {
        if (active) setEpubManifest(manifest);
      })
      .catch(() => {
        if (active) setEpubManifest(null);
      });
    return () => {
      active = false;
    };
  }, [
    info?.exists,
    info?.assetKind,
    info?.sourceKind,
    info?.mediaAssetUri,
    services,
    unit.uid,
  ]);

  const applyUpdatedInfo = useCallback(
    (nextInfo: MediaAssetInfo) => {
      setInfo(nextInfo);
      onUnitUpdated(
        {
          uid: unit.uid,
          mediaAssetUri: nextInfo.mediaAssetUri,
          mediaAssetSha256: nextInfo.mediaAssetSha256,
        },
        nextInfo,
      );
    },
    [onUnitUpdated, unit.uid],
  );

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    services
      .subscribeFileDrop((paths) => {
        const first = paths[0];
        if (!first) return;
        setBusy(true);
        setError(null);
        services
          .bindUnitLocalMedia(unit.uid, first)
          .then((next) => {
            applyUpdatedInfo(next);
          })
          .catch((err) => {
            setError(err instanceof Error ? err.message : String(err));
          })
          .finally(() => {
            setBusy(false);
          });
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, [applyUpdatedInfo, services, unit.uid]);

  const handleUploadFile = async (file: File) => {
    setBusy(true);
    setError(null);
    try {
      const buffer = await file.arrayBuffer();
      const next = await services.uploadUnitMediaFile(
        unit.uid,
        file.name,
        new Uint8Array(buffer),
      );
      applyUpdatedInfo(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePickLocalFile = async () => {
    setBusy(true);
    setError(null);
    try {
      const picked = await services.pickLocalFile({
        title: "Select Local Media File to Link In-Place",
        filters: buildLocalFileFilters(work.category),
      });
      if (!picked?.trim()) return;
      const next = await services.bindUnitLocalMedia(unit.uid, picked.trim());
      applyUpdatedInfo(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleBindStream = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = streamUrl.trim();
    if (!trimmed) {
      setError("Enter a valid http:// or https:// media URL.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const next = await services.bindUnitStreamMedia(unit.uid, trimmed);
      applyUpdatedInfo(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUnbind = async () => {
    setBusy(true);
    setError(null);
    try {
      const updated = await services.unbindUnitMedia(unit.uid);
      const clearedInfo: MediaAssetInfo = {
        unitUid: unit.uid,
        workUid: work.uid,
        sourceKind: "none",
        mediaAssetUri: null,
        mediaAssetSha256: null,
        assetKind: null,
        mimeType: null,
        fileName: null,
        sizeBytes: null,
        exists: false,
      };
      setInfo(clearedInfo);
      onUnitUpdated(updated, clearedInfo);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const currentSource = info?.sourceKind ?? (unit.mediaAssetUri ? "local_path" : "none");
  const isBound = currentSource !== "none" && Boolean(info?.mediaAssetUri ?? unit.mediaAssetUri);

  return (
    <div
      role="region"
      aria-modal="true"
      aria-label="Bind unit media asset"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
    >
      <div className="m3-card-24 w-full max-w-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] p-6 shadow-2xl">
        <div className="flex items-start justify-between gap-4">
          <div>
            <p className="text-[11px] font-semibold uppercase tracking-wider text-[var(--m3-primary)]">
              Media Asset Binding
            </p>
            <h2 className="mt-0.5 text-lg font-bold text-[var(--m3-on-surface)]">
              {work.title} · {unit.numberLabel ? `#${unit.numberLabel}` : unit.title || unit.unitKind}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close media asset binding"
            className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        {/* Current Binding Summary */}
        <div className="mt-4 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-lowest)] p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs">
              <span className="rounded-full bg-[var(--m3-primary-container)] px-2.5 py-0.5 font-semibold text-[var(--m3-on-primary-container)]">
                {sourceBadgeLabel(currentSource)}
              </span>
              {info?.assetKind && (
                <span className="rounded-full bg-[var(--m3-surface-high)] px-2 py-0.5 uppercase font-medium text-[var(--m3-on-surface-variant)]">
                  {info.assetKind}
                </span>
              )}
              {isBound && info && !info.exists && (
                <span className="inline-flex items-center gap-1 rounded-full bg-amber-500/15 px-2 py-0.5 font-medium text-amber-300">
                  <AlertTriangle className="h-3 w-3" />
                  Missing on disk
                </span>
              )}
              {isBound && info?.exists && (
                <span className="inline-flex items-center gap-1 text-emerald-400">
                  <CheckCircle2 className="h-3.5 w-3.5" />
                  Ready
                </span>
              )}
            </div>
            <div className="flex items-center gap-2">
              {isBound && onOpenReader && (
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onOpenReader(work.uid, unit.uid);
                  }}
                  className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary)] px-3 py-1 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
                >
                  <BookOpen className="h-3.5 w-3.5" />
                  Open Reader
                </button>
              )}
              {isBound && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={handleUnbind}
                  className="inline-flex items-center gap-1 rounded-full border border-[var(--m3-outline-variant)] px-2.5 py-1 text-xs text-[var(--m3-error)] hover:bg-[var(--m3-error)]/10 cursor-pointer disabled:opacity-50"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  Unbind
                </button>
              )}
            </div>
          </div>

          {isBound ? (
            <div className="mt-2.5 space-y-1 text-xs text-[var(--m3-on-surface-variant)]">
              <div className="truncate font-mono text-[11px] text-[var(--m3-on-surface)]">
                {info?.mediaAssetUri ?? unit.mediaAssetUri}
              </div>
              <div className="flex flex-wrap items-center gap-4 text-[11px]">
                <span>Size: {formatByteSize(info?.sizeBytes)}</span>
                <span>
                  SHA-256:{" "}
                  {info?.mediaAssetSha256 ?? unit.mediaAssetSha256
                    ? `${(info?.mediaAssetSha256 ?? unit.mediaAssetSha256)!.slice(0, 14)}…`
                    : "Pending / Stream"}
                </span>
              </div>
              {epubManifest && (
                <div className="mt-2 space-y-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-3 py-2">
                  <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
                    <span className="font-semibold text-[var(--m3-on-surface)]">
                      {epubManifest.title}
                    </span>
                    <span>{epubManifest.spine.length} chapters</span>
                  </div>
                </div>
              )}
            </div>
          ) : (
            <p className="mt-2 text-xs text-[var(--m3-on-surface-variant)]">
              No media file bound yet. Saved Hoshi bookmarks, highlights, and page progress stay safe when rebinding or unbinding files.
            </p>
          )}
        </div>

        {/* Mode Switcher */}
        <div className="mt-4 flex gap-1.5 rounded-full bg-[var(--m3-surface-high)] p-1 text-xs">
          {(
            [
              ["upload", "Upload / Drop File", Upload],
              ["stream", "Stream URL", Link2],
            ] as const
          ).map(([id, label, Icon]) => (
            <button
              key={id}
              type="button"
              onClick={() => {
                setTab(id);
                setError(null);
              }}
              className={`flex flex-1 items-center justify-center gap-1.5 rounded-full px-3 py-1.5 font-medium transition cursor-pointer ${
                tab === id
                  ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                  : "text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5" />
              {label}
            </button>
          ))}
        </div>

        {error && (
          <div className="mt-3 rounded-xl bg-[var(--m3-error)]/15 px-3 py-2 text-xs text-[var(--m3-error)]">
            {error}
          </div>
        )}

        {/* Tab Body */}
        {tab === "upload" && (
          <div className="mt-4">
            <div
              onDragOver={(e) => {
                e.preventDefault();
                setDragActive(true);
              }}
              onDragLeave={() => setDragActive(false)}
              onDrop={(e) => {
                e.preventDefault();
                setDragActive(false);
                const dropped = e.dataTransfer.files?.[0];
                if (dropped) {
                  void handleUploadFile(dropped);
                }
              }}
              className={`flex flex-col items-center justify-center rounded-2xl border-2 border-dashed px-4 py-8 text-center transition ${
                dragActive
                  ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/20"
                  : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)]/40 hover:border-[var(--m3-primary)]/60"
              }`}
            >
              <Upload className="h-7 w-7 text-[var(--m3-primary)]" />
              <p className="mt-2 text-sm font-semibold text-[var(--m3-on-surface)]">
                {busy
                  ? "Hashing & storing into content-addressed vault..."
                  : "Drop an EPUB, Manga CBZ/PDF, Video, or Audio file here"}
              </p>
              <p className="mt-1 text-xs text-[var(--m3-on-surface-variant)]">
                {services.kind !== "web"
                  ? "Copy into managed vault (media/<sha256>.<ext>) or link a local file in-place."
                  : "Stored under media/<sha256>.<ext>."}
              </p>
              <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => fileInputRef.current?.click()}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                >
                  <Upload className="h-3.5 w-3.5" />
                  Choose File
                </button>
                {services.kind !== "web" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handlePickLocalFile()}
                    className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] disabled:opacity-50 cursor-pointer"
                  >
                    <FolderOpen className="h-3.5 w-3.5" />
                    Link Local File In-Place…
                  </button>
                )}
              </div>
              <input
                ref={fileInputRef}
                type="file"
                accept=".epub,.cbz,.cbr,.zip,.pdf,.mokuro,.mp4,.m4v,.mkv,.webm,.avi,.mov,.mp3,.m4a,.m4b,.flac,.ogg,.opus,.wav,.aac"
                className="hidden"
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) {
                    void handleUploadFile(file);
                  }
                  e.target.value = "";
                }}
              />
            </div>
          </div>
        )}

        {tab === "stream" && (
          <form onSubmit={handleBindStream} className="mt-4 space-y-3">
            <div>
              <label className="block text-xs font-medium text-[var(--m3-on-surface-variant)]">
                HTTP / HTTPS Stream URL
              </label>
              <input
                type="url"
                value={streamUrl}
                onChange={(e) => setStreamUrl(e.target.value)}
                placeholder="https://nas.local/media/episode_01.mp4"
                className="mt-1.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] px-3 py-2 font-mono text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
              />
              <p className="mt-1.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                Remote stream URLs sync directly across all your devices via Milestone 5 sync snapshots.
              </p>
            </div>
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={onClose}
                className="rounded-full border border-[var(--m3-outline-variant)] px-4 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
              >
                Close
              </button>
              <button
                type="submit"
                disabled={busy}
                className="rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer disabled:opacity-50"
              >
                {busy ? "Saving..." : "Bind Stream URL"}
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}
