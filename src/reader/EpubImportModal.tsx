import { useCallback, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  BookOpen,
  CheckCircle2,
  FolderOpen,
  Loader2,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { isTauriRuntime } from "../services";
import type {
  AppServices,
  EpubImportPreview,
  ImportedEpubResult,
  ImportEpubTargetInput,
  UnitKind,
  WorkSummary,
} from "../services/types";

export interface EpubImportModalProps {
  services: AppServices;
  existingWorks: WorkSummary[];
  onImported: (results: ImportedEpubResult[]) => void;
  onOpenReader?: (workUid: string, unitUid: string) => void;
  onClose: () => void;
}

interface QueuedEpubItem {
  id: string;
  sourceKind: "file" | "local";
  file?: File;
  localPath?: string;
  preview: EpubImportPreview;
  workUid: string;
  workTitle: string;
  subcategory: string;
  unitKind: UnitKind;
  numberLabel: string;
  unitTitle: string;
  status: "ready" | "importing" | "done" | "error";
  error?: string | null;
  result?: ImportedEpubResult | null;
}

const READING_SUBCATEGORIES = [
  "Light Novel",
  "Novel",
  "Web Novel",
  "Manga",
  "Visual Novel",
  "Non-Fiction",
];

function formatBytesShort(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function EpubImportModal({
  services,
  existingWorks,
  onImported,
  onOpenReader,
  onClose,
}: EpubImportModalProps) {
  const [items, setItems] = useState<QueuedEpubItem[]>([]);
  const [inspecting, setInspecting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [localPathInput, setLocalPathInput] = useState("");
  const [isDragging, setIsDragging] = useState(false);
  const [globalError, setGlobalError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const desktopRuntime = useMemo(() => isTauriRuntime(), []);

  const readingWorks = useMemo(
    () =>
      existingWorks
        .filter((w) => w.category === "Reading")
        .sort((a, b) => a.title.localeCompare(b.title)),
    [existingWorks],
  );

  const enqueuePreview = useCallback(
    (
      sourceKind: "file" | "local",
      preview: EpubImportPreview,
      file?: File,
      localPath?: string,
    ) => {
      const id = `${sourceKind}:${preview.sha256}:${file?.name ?? localPath ?? preview.fileName}`;
      const matched =
        (preview.matchedWorkUid
          ? readingWorks.find((w) => w.uid === preview.matchedWorkUid)
          : undefined) ??
        readingWorks.find(
          (w) =>
            w.title.trim().toLowerCase() ===
            preview.suggestedWorkTitle.trim().toLowerCase(),
        );
      setItems((prev) => {
        if (prev.some((p) => p.id === id)) {
          return prev;
        }
        return [
          ...prev,
          {
            id,
            sourceKind,
            file,
            localPath,
            preview,
            workUid: matched?.uid ?? "",
            workTitle: matched?.title ?? preview.suggestedWorkTitle,
            subcategory: matched?.subcategory ?? "Light Novel",
            unitKind: preview.suggestedUnitKind,
            numberLabel: preview.suggestedNumberLabel,
            unitTitle: preview.suggestedUnitTitle,
            status: "ready",
            error: null,
            result: null,
          },
        ];
      });
    },
    [readingWorks],
  );

  const handleInspectFiles = useCallback(
    async (fileList: FileList | File[]) => {
      const files = Array.from(fileList).filter((f) =>
        /\.epub$/i.test(f.name.trim()),
      );
      if (files.length === 0) {
        setGlobalError("Select one or more .epub files.");
        return;
      }
      setInspecting(true);
      setGlobalError(null);
      try {
        for (const file of files) {
          try {
            const preview = await services.inspectUploadedEpubFile(file);
            enqueuePreview("file", preview, file, undefined);
          } catch (err) {
            setGlobalError(err instanceof Error ? err.message : String(err));
          }
        }
      } finally {
        setInspecting(false);
        if (fileInputRef.current) {
          fileInputRef.current.value = "";
        }
      }
    },
    [enqueuePreview, services],
  );

  const handleInspectLocalPath = useCallback(async () => {
    const trimmed = localPathInput.trim();
    if (!trimmed) return;
    setInspecting(true);
    setGlobalError(null);
    try {
      const preview = await services.inspectLocalEpubPath(trimmed);
      enqueuePreview("local", preview, undefined, trimmed);
      setLocalPathInput("");
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    } finally {
      setInspecting(false);
    }
  }, [enqueuePreview, localPathInput, services]);

  const updateItem = useCallback(
    (id: string, patch: Partial<QueuedEpubItem>) => {
      setItems((prev) =>
        prev.map((item) => (item.id === id ? { ...item, ...patch } : item)),
      );
    },
    [],
  );

  const removeItem = useCallback((id: string) => {
    setItems((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const runImport = useCallback(
    async (openAfterSingle = false) => {
      const pending = items.filter((i) => i.status !== "done");
      if (pending.length === 0) return;
      setImporting(true);
      setGlobalError(null);
      const completed: ImportedEpubResult[] = [];
      let lastRes: ImportedEpubResult | null = null;

      for (const item of pending) {
        updateItem(item.id, { status: "importing", error: null });
        const target: ImportEpubTargetInput = {
          workUid: item.workUid || null,
          workTitle: item.workUid ? null : item.workTitle.trim() || item.preview.suggestedWorkTitle,
          subcategory: item.subcategory.trim() || "Light Novel",
          unitKind: item.unitKind,
          numberLabel: item.numberLabel.trim() || "1",
          unitTitle: item.unitTitle.trim() || item.preview.cleanedTitle,
        };
        try {
          const res =
            item.sourceKind === "file" && item.file
              ? await services.importUploadedEpubFile(item.file, target)
              : await services.importLocalEpubPath(item.localPath ?? "", target);
          updateItem(item.id, { status: "done", result: res, error: null });
          completed.push(res);
          lastRes = res;
        } catch (err) {
          const msg = err instanceof Error ? err.message : String(err);
          updateItem(item.id, { status: "error", error: msg });
        }
      }

      setImporting(false);
      if (lastRes && completed.length > 0) {
        onImported(completed);
        if (openAfterSingle && completed.length === 1 && onOpenReader) {
          onOpenReader(lastRes.work.work.uid, lastRes.unit.uid);
        }
      }
    },
    [items, onImported, onOpenReader, services, updateItem],
  );

  const pendingCount = items.filter((i) => i.status !== "done").length;
  const doneCount = items.filter((i) => i.status === "done").length;
  const singleDoneResult =
    items.length === 1 && items[0]?.status === "done"
      ? items[0].result ?? null
      : null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm">
      <div className="m3-surface-elevated flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden rounded-3xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] shadow-2xl">
        {/* Header */}
        <div className="flex items-center justify-between border-b border-[var(--m3-outline-variant)] px-6 py-4">
          <div className="flex items-center gap-3">
            <div className="flex h-10 w-10 items-center justify-center rounded-2xl bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]">
              <BookOpen className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-bold text-[var(--m3-on-surface)]">
                Import EPUB Books
              </h2>
              <p className="text-xs text-[var(--m3-on-surface-variant)]">
                Extracts metadata, cover art &amp; character counts from EPUB files
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close EPUB import"
            className="rounded-full p-2 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 space-y-4 overflow-y-auto px-6 py-5">
          {/* Drop / File Picker Zone */}
          <div
            onDragOver={(e) => {
              e.preventDefault();
              setIsDragging(true);
            }}
            onDragLeave={() => setIsDragging(false)}
            onDrop={(e) => {
              e.preventDefault();
              setIsDragging(false);
              if (e.dataTransfer.files?.length) {
                void handleInspectFiles(e.dataTransfer.files);
              }
            }}
            className={`flex flex-col items-center justify-center gap-2 rounded-2xl border-2 border-dashed p-5 text-center transition-colors ${
              isDragging
                ? "border-[var(--m3-primary)] bg-[var(--m3-primary-container)]/20"
                : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)]"
            }`}
          >
            <Upload className="h-6 w-6 text-[var(--m3-primary)]" />
            <div className="text-xs font-medium text-[var(--m3-on-surface)]">
              Drop one or more <code className="rounded bg-[var(--m3-surface-high)] px-1">.epub</code> files here
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2">
              <button
                type="button"
                disabled={inspecting || importing}
                onClick={() => fileInputRef.current?.click()}
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
              >
                {inspecting ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Upload className="h-3.5 w-3.5" />
                )}
                Choose EPUB Files
              </button>
              <input
                ref={fileInputRef}
                type="file"
                accept=".epub,application/epub+zip"
                multiple
                className="hidden"
                onChange={(e) => {
                  if (e.target.files?.length) {
                    void handleInspectFiles(e.target.files);
                  }
                }}
              />
            </div>

            {desktopRuntime && (
              <div className="mt-2 flex w-full max-w-xl items-center gap-2">
                <FolderOpen className="h-4 w-4 shrink-0 text-[var(--m3-on-surface-variant)]" />
                <input
                  type="text"
                  value={localPathInput}
                  onChange={(e) => setLocalPathInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleInspectLocalPath();
                    }
                  }}
                  placeholder="/path/to/book.epub (link local file without copying)"
                  className="flex-1 rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)] focus:border-[var(--m3-primary)] focus:outline-none"
                />
                <button
                  type="button"
                  disabled={!localPathInput.trim() || inspecting || importing}
                  onClick={() => void handleInspectLocalPath()}
                  className="rounded-xl bg-[var(--m3-surface-high)] px-3 py-1.5 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] disabled:opacity-40 cursor-pointer"
                >
                  Inspect Path
                </button>
              </div>
            )}
          </div>

          {globalError && (
            <div className="flex items-start gap-2 rounded-2xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
              <span>{globalError}</span>
            </div>
          )}

          {/* Queued EPUB Cards */}
          {items.length > 0 && (
            <div className="space-y-3">
              {items.map((item) => {
                const isDone = item.status === "done";
                return (
                  <div
                    key={item.id}
                    className={`rounded-2xl border p-4 transition-colors ${
                      isDone
                        ? "border-emerald-500/40 bg-emerald-500/5"
                        : item.status === "error"
                          ? "border-rose-500/40 bg-rose-500/5"
                          : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)]"
                    }`}
                  >
                    <div className="flex items-start gap-4">
                      {/* Cover Thumbnail */}
                      <div className="h-24 w-16 shrink-0 overflow-hidden rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)] flex items-center justify-center">
                        {item.preview.coverPreviewDataUrl ? (
                          <img
                            src={item.preview.coverPreviewDataUrl}
                            alt={item.preview.cleanedTitle}
                            className="h-full w-full object-cover"
                          />
                        ) : (
                          <BookOpen className="h-6 w-6 text-[var(--m3-on-surface-variant)]" />
                        )}
                      </div>

                      <div className="min-w-0 flex-1 space-y-2.5">
                        {/* Title row */}
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-sm font-bold text-[var(--m3-on-surface)]">
                                {item.preview.cleanedTitle}
                              </span>
                              {item.status === "importing" && (
                                <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--m3-primary)]" />
                              )}
                              {isDone && (
                                <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-semibold text-emerald-300">
                                  <CheckCircle2 className="h-3 w-3" />
                                  Imported
                                </span>
                              )}
                            </div>

                            <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-[var(--m3-on-surface-variant)]">
                              <span>{item.preview.fileName}</span>
                              <span>{formatBytesShort(item.preview.sizeBytes)}</span>
                              <span>
                                {item.preview.totalChars.toLocaleString()} chars ·{" "}
                                {item.preview.chapterCount} ch ·{" "}
                                {item.preview.direction.toUpperCase()}
                              </span>
                              {item.preview.author && (
                                <span>Author: {item.preview.author}</span>
                              )}
                              {item.preview.publisher && (
                                <span>Publisher: {item.preview.publisher}</span>
                              )}
                            </div>
                          </div>

                          {!isDone && !importing && (
                            <button
                              type="button"
                              onClick={() => removeItem(item.id)}
                              title="Remove from queue"
                              className="rounded-full p-1.5 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </button>
                          )}
                        </div>

                        {item.error && (
                          <div className="rounded-xl border border-rose-500/40 bg-rose-500/10 px-3 py-1.5 text-[11px] text-rose-200">
                            {item.error}
                          </div>
                        )}

                        {/* Editable Work / Unit Mapping */}
                        <div className="grid grid-cols-1 gap-2 sm:grid-cols-6">
                          <label className="block sm:col-span-2">
                            <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                              Target Work
                            </span>
                            <select
                              disabled={isDone || importing}
                              value={item.workUid}
                              onChange={(e) => {
                                const uid = e.target.value;
                                const picked = readingWorks.find((w) => w.uid === uid);
                                updateItem(item.id, {
                                  workUid: uid,
                                  workTitle:
                                    picked?.title ?? item.preview.suggestedWorkTitle,
                                  subcategory:
                                    picked?.subcategory ?? item.subcategory,
                                });
                              }}
                              className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                            >
                              <option value="">
                                + New Work ({item.preview.suggestedWorkTitle})
                              </option>
                              {readingWorks.map((w) => (
                                <option key={w.uid} value={w.uid}>
                                  {w.title}
                                  {w.variant ? ` (${w.variant})` : ""}
                                </option>
                              ))}
                            </select>
                          </label>

                          {!item.workUid ? (
                            <>
                              <label className="block sm:col-span-2">
                                <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                                  New Work Title
                                </span>
                                <input
                                  type="text"
                                  disabled={isDone || importing}
                                  value={item.workTitle}
                                  onChange={(e) =>
                                    updateItem(item.id, { workTitle: e.target.value })
                                  }
                                  className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                                />
                              </label>
                              <label className="block sm:col-span-2">
                                <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                                  Subcategory
                                </span>
                                <select
                                  disabled={isDone || importing}
                                  value={item.subcategory}
                                  onChange={(e) =>
                                    updateItem(item.id, {
                                      subcategory: e.target.value,
                                    })
                                  }
                                  className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                                >
                                  {READING_SUBCATEGORIES.map((sc) => (
                                    <option key={sc} value={sc}>
                                      {sc}
                                    </option>
                                  ))}
                                </select>
                              </label>
                            </>
                          ) : (
                            <div className="sm:col-span-4 flex items-end pb-1 text-[11px] text-[var(--m3-on-surface-variant)]">
                              Adds/matches unit under selected work without duplicating series entry
                            </div>
                          )}

                          <label className="block sm:col-span-1">
                            <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                              Kind
                            </span>
                            <select
                              disabled={isDone || importing}
                              value={item.unitKind}
                              onChange={(e) =>
                                updateItem(item.id, {
                                  unitKind: e.target.value as UnitKind,
                                })
                              }
                              className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2 py-1.5 text-xs text-[var(--m3-on-surface)]"
                            >
                              <option value="volume">Volume</option>
                              <option value="chapter">Chapter</option>
                              <option value="part">Part</option>
                            </select>
                          </label>

                          <label className="block sm:col-span-1">
                            <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                              # Label
                            </span>
                            <input
                              type="text"
                              disabled={isDone || importing}
                              value={item.numberLabel}
                              onChange={(e) =>
                                updateItem(item.id, { numberLabel: e.target.value })
                              }
                              className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                            />
                          </label>

                          <label className="block sm:col-span-4">
                            <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                              Unit Title (Cleaned)
                            </span>
                            <input
                              type="text"
                              disabled={isDone || importing}
                              value={item.unitTitle}
                              onChange={(e) =>
                                updateItem(item.id, { unitTitle: e.target.value })
                              }
                              className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                            />
                          </label>
                        </div>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--m3-outline-variant)] px-6 py-4">
          <div className="text-xs text-[var(--m3-on-surface-variant)]">
            {items.length === 0
              ? "Original EPUB bytes & SHA-256 hashes remain untouched for multi-device relinking"
              : `${doneCount}/${items.length} imported · ${pendingCount} pending`}
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={importing}
              onClick={onClose}
              className="rounded-full bg-[var(--m3-surface-high)] px-4 py-2 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
            >
              {doneCount > 0 && pendingCount === 0 ? "Done" : "Cancel"}
            </button>

            {singleDoneResult && onOpenReader && (
              <button
                type="button"
                onClick={() =>
                  onOpenReader(singleDoneResult.work.work.uid, singleDoneResult.unit.uid)
                }
                className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
              >
                <BookOpen className="h-3.5 w-3.5" />
                Open in Reader
              </button>
            )}

            {pendingCount > 0 && (
              <>
                {items.length === 1 && onOpenReader && (
                  <button
                    type="button"
                    disabled={importing || inspecting}
                    onClick={() => void runImport(true)}
                    className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-secondary-container)] px-4 py-2 text-xs font-semibold text-[var(--m3-on-secondary-container)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                  >
                    <BookOpen className="h-3.5 w-3.5" />
                    Import &amp; Read
                  </button>
                )}
                <button
                  type="button"
                  disabled={importing || inspecting}
                  onClick={() => void runImport(false)}
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 disabled:opacity-50 cursor-pointer"
                >
                  {importing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Upload className="h-3.5 w-3.5" />
                  )}
                  {pendingCount === 1
                    ? "Import EPUB"
                    : `Import ${pendingCount} EPUBs`}
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
