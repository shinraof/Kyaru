import { useCallback, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  BookOpen,
  CheckCircle2,
  Globe,
  Images,
  Layers,
  Loader2,
  Sparkles,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import type {
  AppServices,
  EpubImportPreview,
  ImportedEpubResult,
  ImportedMangaResult,
  ImportEpubTargetInput,
  ImportMangaTargetInput,
  MangaImportPreview,
  UnitKind,
  WorkSummary,
} from "../services/types";
import {
  deduplicateVolumeLabels,
  detectBookshelfGrouping,
} from "./epub/bookshelfGrouping";
import { MokuroCatalogPanel } from "./MokuroCatalogPanel";
import { WebnovelImportPanel } from "./WebnovelImportPanel";

export interface EpubImportModalProps {
  services: AppServices;
  existingWorks: WorkSummary[];
  mode?: "novel" | "manga";
  onImported: (results: Array<ImportedEpubResult | ImportedMangaResult>) => void;
  onOpenReader?: (workUid: string, unitUid: string) => void;
  onClose: () => void;
}

type ImportItemKind = "epub" | "manga";

interface QueuedImportItem {
  id: string;
  kind: ImportItemKind;
  sourceKind: "file" | "local";
  file?: File;
  localPath?: string;
  pairedMokuroFile?: File | null;
  epubPreview?: EpubImportPreview;
  mangaPreview?: MangaImportPreview;
  workUid: string;
  workTitle: string;
  subcategory: string;
  unitKind: UnitKind;
  numberLabel: string;
  numberLabelEdited?: boolean;
  unitTitle: string;
  status: "ready" | "importing" | "done" | "error";
  error?: string | null;
  result?: ImportedEpubResult | ImportedMangaResult | null;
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

function fileStemLower(name: string): string {
  const base = name.trim().replace(/^.*[\\/]/, "");
  const dot = base.lastIndexOf(".");
  return (dot > 0 ? base.slice(0, dot) : base).trim().toLowerCase();
}

function isEpubName(name: string): boolean {
  return /\.epub$/i.test(name.trim());
}

function isMangaArchiveName(name: string): boolean {
  return /\.(cbz|zip)$/i.test(name.trim());
}

function isMokuroName(name: string): boolean {
  return /\.mokuro$/i.test(name.trim());
}

export function EpubImportModal({
  services,
  existingWorks,
  mode = "novel",
  onImported,
  onOpenReader,
  onClose,
}: EpubImportModalProps) {
  const isMangaMode = mode === "manga";
  const [mangaSourceTab, setMangaSourceTab] = useState<"local" | "catalog">("local");
  const [novelSourceTab, setNovelSourceTab] = useState<"local" | "webnovel">("local");
  const [items, setItems] = useState<QueuedImportItem[]>([]);
  const [inspecting, setInspecting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [isDragging, setIsDragging] = useState(false);
  const [globalError, setGlobalError] = useState<string | null>(null);
  const [groupChoice, setGroupChoice] = useState<boolean | null>(null);
  const [bookshelfTargetModeChoice, setBookshelfTargetModeChoice] = useState<
    "new" | "existing" | null
  >(null);
  const [bookshelfNameDraft, setBookshelfNameDraft] = useState<string | null>(
    null,
  );
  const [bookshelfExistingUidChoice, setBookshelfExistingUidChoice] = useState<
    string | null
  >(null);
  const [bookshelfSubcategoryChoice, setBookshelfSubcategoryChoice] = useState<
    string | null
  >(null);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const readingWorks = useMemo(
    () =>
      existingWorks
        .filter((w) => w.category === "Reading")
        .sort((a, b) => a.title.localeCompare(b.title)),
    [existingWorks],
  );

  const epubItems = useMemo(
    () => items.filter((i) => i.kind === "epub" && Boolean(i.epubPreview)),
    [items],
  );

  const groupingSuggestion = useMemo(() => {
    if (isMangaMode || epubItems.length < 2) return null;
    return detectBookshelfGrouping(
      epubItems.map((i) => ({
        title: i.epubPreview!.cleanedTitle,
        suggestedWorkTitle: i.epubPreview!.suggestedWorkTitle,
        suggestedNumberLabel: i.numberLabel || i.epubPreview!.suggestedNumberLabel,
        matchedWorkUid: i.epubPreview!.matchedWorkUid ?? null,
      })),
    );
  }, [epubItems, isMangaMode]);

  const isGrouped = Boolean(
    groupingSuggestion && (groupChoice ?? groupingSuggestion.isSimilar),
  );

  const matchedExistingBookshelf = useMemo(() => {
    if (!groupingSuggestion?.matchedWorkUid) return null;
    return (
      readingWorks.find((w) => w.uid === groupingSuggestion.matchedWorkUid) ??
      null
    );
  }, [groupingSuggestion, readingWorks]);

  const effectiveBookshelfTargetMode: "new" | "existing" =
    readingWorks.length === 0
      ? "new"
      : bookshelfTargetModeChoice ??
        (matchedExistingBookshelf ? "existing" : "new");

  const effectiveBookshelfExistingUid =
    bookshelfExistingUidChoice ??
    matchedExistingBookshelf?.uid ??
    readingWorks[0]?.uid ??
    "";

  const selectedExistingBookshelf = useMemo(
    () =>
      readingWorks.find((w) => w.uid === effectiveBookshelfExistingUid) ?? null,
    [effectiveBookshelfExistingUid, readingWorks],
  );

  const effectiveBookshelfName =
    bookshelfNameDraft ?? groupingSuggestion?.suggestedBookshelfName ?? "";

  const effectiveBookshelfSubcategory =
    bookshelfSubcategoryChoice ??
    (effectiveBookshelfTargetMode === "existing"
      ? selectedExistingBookshelf?.subcategory
      : undefined) ??
    "Light Novel";

  const activeBookshelfDisplayName =
    effectiveBookshelfTargetMode === "existing"
      ? selectedExistingBookshelf?.title || "Existing Bookshelf"
      : effectiveBookshelfName.trim() ||
        groupingSuggestion?.suggestedBookshelfName ||
        "New Bookshelf";

  const groupedNumberLabelById = useMemo(() => {
    const map = new Map<string, string>();
    if (!isGrouped || !groupingSuggestion) return map;
    epubItems.forEach((item, idx) => {
      const val = item.numberLabelEdited
        ? item.numberLabel
        : groupingSuggestion.volumeLabels[idx] || item.numberLabel;
      map.set(item.id, val);
    });
    return map;
  }, [epubItems, groupingSuggestion, isGrouped]);

  const enqueueEpubPreview = useCallback(
    (
      sourceKind: "file" | "local",
      preview: EpubImportPreview,
      file?: File,
      localPath?: string,
    ) => {
      const id = `epub:${sourceKind}:${preview.sha256}:${file?.name ?? localPath ?? preview.fileName}`;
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
        if (prev.some((p) => p.id === id)) return prev;
        return [
          ...prev,
          {
            id,
            kind: "epub",
            sourceKind,
            file,
            localPath,
            epubPreview: preview,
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

  const enqueueMangaPreview = useCallback(
    (
      sourceKind: "file" | "local",
      preview: MangaImportPreview,
      file?: File,
      localPath?: string,
      pairedMokuroFile?: File | null,
    ) => {
      const id = `manga:${sourceKind}:${preview.sha256}:${file?.name ?? localPath ?? preview.fileName}`;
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
          if (!pairedMokuroFile) return prev;
          return prev.map((p) =>
            p.id === id ? { ...p, pairedMokuroFile } : p,
          );
        }
        return [
          ...prev,
          {
            id,
            kind: "manga",
            sourceKind,
            file,
            localPath,
            pairedMokuroFile: pairedMokuroFile ?? null,
            mangaPreview: preview,
            workUid: matched?.uid ?? "",
            workTitle: matched?.title ?? preview.suggestedWorkTitle,
            subcategory: matched?.subcategory ?? "Manga",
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
      const all = Array.from(fileList);
      const epubFiles = isMangaMode ? [] : all.filter((f) => isEpubName(f.name));
      const archiveFiles = isMangaMode
        ? all.filter((f) => isMangaArchiveName(f.name))
        : [];
      const mokuroFiles = isMangaMode
        ? all.filter((f) => isMokuroName(f.name))
        : [];

      if (
        epubFiles.length === 0 &&
        archiveFiles.length === 0 &&
        mokuroFiles.length === 0
      ) {
        setGlobalError(
          isMangaMode
            ? "Select .cbz, .zip, or .mokuro files."
            : "Select one or more .epub files.",
        );
        return;
      }

      // Auto-pair .mokuro sidecars with matching-stem .cbz/.zip archives in the same drop
      const mokuroByStem = new Map<string, File>();
      for (const m of mokuroFiles) {
        mokuroByStem.set(fileStemLower(m.name), m);
      }
      const consumedMokuroStems = new Set<string>();

      setInspecting(true);
      setGlobalError(null);
      try {
        for (const file of epubFiles) {
          try {
            const preview = await services.inspectUploadedEpubFile(file);
            enqueueEpubPreview("file", preview, file, undefined);
          } catch (err) {
            setGlobalError(err instanceof Error ? err.message : String(err));
          }
        }

        for (const file of archiveFiles) {
          const stem = fileStemLower(file.name);
          const paired = mokuroByStem.get(stem) ?? null;
          if (paired) consumedMokuroStems.add(stem);
          try {
            const preview = await services.inspectUploadedMangaFile(file);
            enqueueMangaPreview("file", preview, file, undefined, paired);
          } catch (err) {
            setGlobalError(err instanceof Error ? err.message : String(err));
          }
        }

        for (const mokuroFile of mokuroFiles) {
          const stem = fileStemLower(mokuroFile.name);
          if (consumedMokuroStems.has(stem)) continue;

          // If a matching CBZ/ZIP is already queued, pair onto it instead of duplicating
          const existingArchive = items.find(
            (item) =>
              item.kind === "manga" &&
              isMangaArchiveName(item.file?.name ?? item.localPath ?? "") &&
              fileStemLower(item.file?.name ?? item.localPath ?? "") === stem,
          );
          if (existingArchive) {
            setItems((prev) =>
              prev.map((p) =>
                p.id === existingArchive.id
                  ? { ...p, pairedMokuroFile: mokuroFile }
                  : p,
              ),
            );
            continue;
          }

          try {
            const preview = await services.inspectUploadedMangaFile(mokuroFile);
            enqueueMangaPreview("file", preview, mokuroFile, undefined, null);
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
    [enqueueEpubPreview, enqueueMangaPreview, isMangaMode, items, services],
  );

  const updateItem = useCallback(
    (id: string, patch: Partial<QueuedImportItem>) => {
      setItems((prev) =>
        prev.map((item) => (item.id === id ? { ...item, ...patch } : item)),
      );
    },
    [],
  );

  const removeItem = useCallback((id: string) => {
    setItems((prev) => {
      const next = prev.filter((item) => item.id !== id);
      const remainingEpubs = next.filter((i) => i.kind === "epub");
      if (remainingEpubs.length < 2) {
        setGroupChoice(null);
        setBookshelfTargetModeChoice(null);
        setBookshelfNameDraft(null);
        setBookshelfExistingUidChoice(null);
        setBookshelfSubcategoryChoice(null);
      }
      return next;
    });
  }, []);

  const runImport = useCallback(
    async (openAfterSingle = false) => {
      const pending = items.filter((i) => i.status !== "done");
      if (pending.length === 0) return;

      const trimmedBookshelfName = effectiveBookshelfName.trim();
      if (isGrouped) {
        if (effectiveBookshelfTargetMode === "new" && !trimmedBookshelfName) {
          setGlobalError("Enter a Bookshelf name before importing grouped novels.");
          return;
        }
        if (
          effectiveBookshelfTargetMode === "existing" &&
          !effectiveBookshelfExistingUid
        ) {
          setGlobalError("Select an existing Bookshelf before importing.");
          return;
        }
      }

      setImporting(true);
      setGlobalError(null);
      const completed: Array<ImportedEpubResult | ImportedMangaResult> = [];
      let lastRes: ImportedEpubResult | ImportedMangaResult | null = null;

      let resolvedBookshelfWorkUid: string | null =
        isGrouped && effectiveBookshelfTargetMode === "existing"
          ? effectiveBookshelfExistingUid || null
          : null;
      if (isGrouped && !resolvedBookshelfWorkUid) {
        const priorDone = items.find(
          (i) =>
            i.kind === "epub" &&
            i.status === "done" &&
            Boolean(i.result?.work.work.uid),
        );
        if (priorDone?.result) {
          resolvedBookshelfWorkUid = priorDone.result.work.work.uid;
        }
      }

      const dedupedLabelById = new Map<string, string>();
      if (isGrouped) {
        const reservedLabels = items
          .filter((i) => i.kind === "epub" && i.status === "done")
          .map((i) => i.result?.unit.numberLabel ?? i.numberLabel);
        const pendingEpubs = pending.filter((i) => i.kind === "epub");
        const dedupedLabels = deduplicateVolumeLabels(
          pendingEpubs.map((i) => {
            const displayed = groupedNumberLabelById.get(i.id) ?? i.numberLabel;
            return displayed.trim() || i.epubPreview?.suggestedNumberLabel || "";
          }),
          reservedLabels,
        );
        pendingEpubs.forEach((item, idx) => {
          if (dedupedLabels[idx]) {
            dedupedLabelById.set(item.id, dedupedLabels[idx]);
          }
        });
      }

      for (const item of pending) {
        updateItem(item.id, { status: "importing", error: null });
        try {
          if (item.kind === "manga" && item.mangaPreview) {
            const target: ImportMangaTargetInput = {
              workUid: item.workUid || null,
              workTitle: item.workUid
                ? null
                : item.workTitle.trim() || item.mangaPreview.suggestedWorkTitle,
              subcategory: item.subcategory.trim() || "Manga",
              unitKind: item.unitKind,
              numberLabel: item.numberLabel.trim() || "1",
              unitTitle: item.unitTitle.trim() || item.mangaPreview.cleanedTitle,
            };
            const res =
              item.sourceKind === "file" && item.file
                ? await services.importUploadedMangaFile(item.file, target)
                : await services.importLocalMangaPath(
                    item.localPath ?? "",
                    target,
                  );
            let finalRes: ImportedMangaResult = res;
            if (item.pairedMokuroFile) {
              const attachedManifest = await services.attachUnitUploadedMokuro(
                res.unit.uid,
                item.pairedMokuroFile,
              );
              finalRes = { ...res, manifest: attachedManifest };
            }
            updateItem(item.id, { status: "done", result: finalRes, error: null });
            completed.push(finalRes);
            lastRes = finalRes;
          } else if (item.epubPreview) {
            const resolvedNumberLabel = isGrouped
              ? dedupedLabelById.get(item.id) ??
                (item.numberLabel.trim() || "1")
              : item.numberLabel.trim() || "1";
            const target: ImportEpubTargetInput = isGrouped
              ? {
                  workUid: resolvedBookshelfWorkUid,
                  workTitle: resolvedBookshelfWorkUid
                    ? null
                    : trimmedBookshelfName || item.epubPreview.suggestedWorkTitle,
                  subcategory:
                    effectiveBookshelfSubcategory.trim() || "Light Novel",
                  unitKind: item.unitKind,
                  numberLabel: resolvedNumberLabel,
                  unitTitle:
                    item.unitTitle.trim() || item.epubPreview.cleanedTitle,
                }
              : {
                  workUid: item.workUid || null,
                  workTitle: item.workUid
                    ? null
                    : item.workTitle.trim() || item.epubPreview.suggestedWorkTitle,
                  subcategory: item.subcategory.trim() || "Light Novel",
                  unitKind: item.unitKind,
                  numberLabel: resolvedNumberLabel,
                  unitTitle:
                    item.unitTitle.trim() || item.epubPreview.cleanedTitle,
                };
            const res =
              item.sourceKind === "file" && item.file
                ? await services.importUploadedEpubFile(item.file, target)
                : await services.importLocalEpubPath(
                    item.localPath ?? "",
                    target,
                  );
            if (isGrouped && !resolvedBookshelfWorkUid) {
              resolvedBookshelfWorkUid = res.work.work.uid;
            }
            updateItem(item.id, {
              status: "done",
              result: res,
              error: null,
              numberLabel: resolvedNumberLabel,
            });
            completed.push(res);
            lastRes = res;
          }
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
    [
      effectiveBookshelfExistingUid,
      effectiveBookshelfName,
      effectiveBookshelfSubcategory,
      effectiveBookshelfTargetMode,
      groupedNumberLabelById,
      isGrouped,
      items,
      onImported,
      onOpenReader,
      services,
      updateItem,
    ],
  );

  const pendingItems = items.filter((i) => i.status !== "done");
  const pendingCount = pendingItems.length;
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
              {isMangaMode ? (
                <Images className="h-5 w-5" />
              ) : (
                <BookOpen className="h-5 w-5" />
              )}
            </div>
            <div>
              <h2 className="text-base font-bold text-[var(--m3-on-surface)]">
                {isMangaMode ? "Import Manga" : "Import Novel"}
              </h2>
              <p className="text-xs text-[var(--m3-on-surface-variant)]">
                {isMangaMode
                  ? "Add ZIP / CBZ manga archives with optional Mokuro OCR data"
                  : "Extracts metadata, cover art & chapter structure from .epub files"}
              </p>
            </div>
          </div>
            <button
              type="button"
              onClick={onClose}
              aria-label="Close import modal"
              className="rounded-full p-2 text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          {isMangaMode ? (
            <div className="flex items-center gap-1.5 border-b border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-6 py-2.5">
              <button
                type="button"
                onClick={() => setMangaSourceTab("local")}
                className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
                  mangaSourceTab === "local"
                    ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <Upload className="h-3.5 w-3.5" />
                Local Files
              </button>
              <button
                type="button"
                onClick={() => setMangaSourceTab("catalog")}
                className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
                  mangaSourceTab === "catalog"
                    ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <Globe className="h-3.5 w-3.5" />
                Mokuro Catalog
              </button>
            </div>
          ) : (
            <div className="flex items-center gap-1.5 border-b border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] px-6 py-2.5">
              <button
                type="button"
                onClick={() => setNovelSourceTab("local")}
                className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
                  novelSourceTab === "local"
                    ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <Upload className="h-3.5 w-3.5" />
                Local EPUB
              </button>
              <button
                type="button"
                onClick={() => setNovelSourceTab("webnovel")}
                className={`inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-semibold transition cursor-pointer ${
                  novelSourceTab === "webnovel"
                    ? "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                    : "text-[var(--m3-on-surface-variant)] hover:bg-[var(--m3-surface-high)]"
                }`}
              >
                <Globe className="h-3.5 w-3.5" />
                Web Novel URL
              </button>
            </div>
          )}

        {/* Body */}
        <div className="flex-1 space-y-4 overflow-y-auto px-6 py-5">
          {isMangaMode && mangaSourceTab === "catalog" ? (
            <MokuroCatalogPanel
              services={services}
              readingWorks={readingWorks}
              onImported={onImported}
              onOpenReader={onOpenReader}
            />
          ) : !isMangaMode && novelSourceTab === "webnovel" ? (
            <WebnovelImportPanel
              services={services}
              existingWorks={existingWorks}
              onImported={() => onImported([])}
              onOpenReader={(workUid, unitUid) => {
                onOpenReader?.(workUid, unitUid);
              }}
              onClose={onClose}
            />
          ) : (
            <>
              {isMangaMode && (
                <div className="space-y-2 rounded-2xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)] p-4 text-xs leading-relaxed text-[var(--m3-on-surface)]">
                  <p>
                    This reader is designed for manga processed with{" "}
                    <strong>mokuro</strong>, which extracts Japanese text from manga
                    pages for use with a popup dictionary.
                  </p>
              <p className="text-[var(--m3-on-surface-variant)]">
                To add a volume, provide your manga images (
                <strong>ZIP</strong>, <strong>CBZ</strong>, or{" "}
                <strong>folder</strong> on desktop) along with the{" "}
                <code className="rounded bg-[var(--m3-surface-high)] px-1 font-mono text-[var(--m3-on-surface)]">
                  .mokuro
                </code>{" "}
                file that contains the OCR text data. The reader pairs them
                automatically — whether the{" "}
                <code className="rounded bg-[var(--m3-surface-high)] px-1 font-mono text-[var(--m3-on-surface)]">
                  .mokuro
                </code>{" "}
                file is inside the archive, alongside it, or in a parent folder.
              </p>
              <p className="text-[var(--m3-on-surface-variant)]">
                <strong className="text-[var(--m3-on-surface)]">
                  Image-only comics:
                </strong>{" "}
                You can also add comics without a{" "}
                <code className="rounded bg-[var(--m3-surface-high)] px-1 font-mono text-[var(--m3-on-surface)]">
                  .mokuro
                </code>{" "}
                file. These won&apos;t have text overlays, but are useful for
                reference copies in other languages.
              </p>
              <p className="text-[var(--m3-on-surface-variant)]">
                The reader handles nested archives, mixed folders, and special
                characters in filenames automatically.
              </p>
            </div>
          )}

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
              {isMangaMode ? (
                <>
                  Drop{" "}
                  <code className="rounded bg-[var(--m3-surface-high)] px-1">
                    .zip
                  </code>
                  ,{" "}
                  <code className="rounded bg-[var(--m3-surface-high)] px-1">
                    .cbz
                  </code>
                  , or{" "}
                  <code className="rounded bg-[var(--m3-surface-high)] px-1">
                    .mokuro
                  </code>{" "}
                  files here
                </>
              ) : (
                <>
                  Drop one or more{" "}
                  <code className="rounded bg-[var(--m3-surface-high)] px-1">
                    .epub
                  </code>{" "}
                  files here
                </>
              )}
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
                Choose Files
              </button>
              <input
                ref={fileInputRef}
                type="file"
                accept={
                  isMangaMode
                    ? ".cbz,.zip,.mokuro,application/zip"
                    : ".epub,application/epub+zip"
                }
                multiple
                className="hidden"
                onChange={(e) => {
                  if (e.target.files?.length) {
                    void handleInspectFiles(e.target.files);
                  }
                }}
              />
            </div>
          </div>

          {globalError && (
            <div className="flex items-start gap-2 rounded-2xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
              <span>{globalError}</span>
            </div>
          )}

          {/* Bookshelf Grouping Card (2+ novel EPUBs queued) */}
          {!isMangaMode && groupingSuggestion && (
            <div
              className={`space-y-3 rounded-2xl border p-4 transition-colors ${
                isGrouped
                  ? "border-[var(--m3-primary)]/45 bg-[var(--m3-primary-container)]/15"
                  : "border-[var(--m3-outline-variant)] bg-[var(--m3-surface-low)]"
              }`}
            >
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex items-start gap-2.5">
                  <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]">
                    <Layers className="h-4 w-4" />
                  </div>
                  <div className="space-y-0.5">
                    <div className="text-xs font-bold text-[var(--m3-on-surface)]">
                      {groupingSuggestion.isSimilar
                        ? `These ${epubItems.length} books look like part of the same series — Group them into one Bookshelf?`
                        : `Group these ${epubItems.length} books into one Bookshelf?`}
                    </div>
                    <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
                      {isGrouped
                        ? "All queued books will be imported as separate volumes inside this Bookshelf."
                        : "Enable grouping to organize these novels together under a single Bookshelf."}
                    </p>
                  </div>
                </div>

                <label className="inline-flex shrink-0 cursor-pointer items-center gap-2 rounded-full border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs font-semibold text-[var(--m3-on-surface)]">
                  <input
                    type="checkbox"
                    checked={isGrouped}
                    disabled={importing || doneCount === items.length}
                    onChange={(e) => setGroupChoice(e.target.checked)}
                    className="h-3.5 w-3.5 accent-[var(--m3-primary)] cursor-pointer"
                  />
                  <span>Group into one Bookshelf</span>
                </label>
              </div>

              {isGrouped && (
                <div className="space-y-3 border-t border-[var(--m3-outline-variant)]/60 pt-3">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <button
                      type="button"
                      disabled={importing || doneCount === items.length}
                      onClick={() => setBookshelfTargetModeChoice("new")}
                      className={`rounded-full px-3 py-1 text-xs font-semibold transition cursor-pointer disabled:opacity-50 ${
                        effectiveBookshelfTargetMode === "new"
                          ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                          : "border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                      }`}
                    >
                      Create new Bookshelf
                    </button>
                    <button
                      type="button"
                      disabled={
                        importing ||
                        doneCount === items.length ||
                        readingWorks.length === 0
                      }
                      onClick={() => setBookshelfTargetModeChoice("existing")}
                      className={`rounded-full px-3 py-1 text-xs font-semibold transition cursor-pointer disabled:opacity-50 ${
                        effectiveBookshelfTargetMode === "existing"
                          ? "bg-[var(--m3-primary)] text-[var(--m3-on-primary)]"
                          : "border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] text-[var(--m3-on-surface-variant)] hover:text-[var(--m3-on-surface)]"
                      }`}
                    >
                      Existing Bookshelf
                    </button>
                  </div>

                  <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-6">
                    {effectiveBookshelfTargetMode === "new" ? (
                      <label className="block sm:col-span-4">
                        <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                          Bookshelf Name
                        </span>
                        <input
                          type="text"
                          disabled={importing || doneCount === items.length}
                          value={effectiveBookshelfName}
                          onChange={(e) => setBookshelfNameDraft(e.target.value)}
                          placeholder="Enter bookshelf name..."
                          className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)]"
                        />
                      </label>
                    ) : (
                      <label className="block sm:col-span-4">
                        <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                          Existing Bookshelf
                        </span>
                        <select
                          disabled={importing || doneCount === items.length}
                          value={effectiveBookshelfExistingUid}
                          onChange={(e) =>
                            setBookshelfExistingUidChoice(e.target.value)
                          }
                          className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-3 py-1.5 text-xs text-[var(--m3-on-surface)]"
                        >
                          {readingWorks.map((w) => (
                            <option key={w.uid} value={w.uid}>
                              {w.title}
                              {w.variant ? ` (${w.variant})` : ""}
                            </option>
                          ))}
                        </select>
                      </label>
                    )}

                    <label className="block sm:col-span-2">
                      <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                        Subcategory
                      </span>
                      <select
                        disabled={importing || doneCount === items.length}
                        value={effectiveBookshelfSubcategory}
                        onChange={(e) =>
                          setBookshelfSubcategoryChoice(e.target.value)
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
                  </div>
                </div>
              )}
            </div>
          )}

          {/* Queued Items */}
          {items.length > 0 && (
            <div className="space-y-3">
              {items.map((item) => {
                const isDone = item.status === "done";
                const isManga = item.kind === "manga";
                const preview = isManga ? item.mangaPreview : item.epubPreview;
                if (!preview) return null;
                const hasMokuro =
                  isManga &&
                  Boolean(
                    item.mangaPreview?.hasMokuro || item.pairedMokuroFile,
                  );
                const isItemGrouped = !isManga && isGrouped;
                const displayedNumberLabel = isItemGrouped
                  ? groupedNumberLabelById.get(item.id) ?? item.numberLabel
                  : item.numberLabel;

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
                      <div className="flex h-24 w-16 shrink-0 items-center justify-center overflow-hidden rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface-high)]">
                        {preview.coverPreviewDataUrl ? (
                          <img
                            src={preview.coverPreviewDataUrl}
                            alt={preview.cleanedTitle}
                            className="h-full w-full object-cover"
                          />
                        ) : isManga ? (
                          <Images className="h-6 w-6 text-[var(--m3-on-surface-variant)]" />
                        ) : (
                          <BookOpen className="h-6 w-6 text-[var(--m3-on-surface-variant)]" />
                        )}
                      </div>

                      <div className="min-w-0 flex-1 space-y-2.5">
                        {/* Title row */}
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span
                                className={`rounded-full px-2 py-0.5 text-[10px] font-bold uppercase ${
                                  isManga
                                    ? "bg-[var(--m3-secondary-container)] text-[var(--m3-on-secondary-container)]"
                                    : "bg-[var(--m3-primary-container)] text-[var(--m3-on-primary-container)]"
                                }`}
                              >
                                {isManga ? "MANGA" : "EPUB"}
                              </span>
                              <span className="text-sm font-bold text-[var(--m3-on-surface)]">
                                {preview.cleanedTitle}
                              </span>
                              {isItemGrouped && (
                                <span className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-secondary-container)] px-2.5 py-0.5 text-[10px] font-semibold text-[var(--m3-on-secondary-container)]">
                                  → Bookshelf: {activeBookshelfDisplayName}
                                </span>
                              )}
                              {hasMokuro && (
                                <span className="inline-flex items-center gap-1 rounded-full bg-[var(--m3-primary-container)] px-2 py-0.5 text-[10px] font-semibold text-[var(--m3-on-primary-container)]">
                                  <Sparkles className="h-2.5 w-2.5" />
                                  Mokuro OCR
                                </span>
                              )}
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
                              <span>{preview.fileName}</span>
                              <span>{formatBytesShort(preview.sizeBytes)}</span>
                              {isManga && item.mangaPreview ? (
                                <span>{item.mangaPreview.pageCount} pages</span>
                              ) : item.epubPreview ? (
                                <span>
                                  {item.epubPreview.chapterCount} ch ·{" "}
                                  {item.epubPreview.direction.toUpperCase()}
                                </span>
                              ) : null}
                              {item.pairedMokuroFile && (
                                <span>
                                  Paired: {item.pairedMokuroFile.name}
                                </span>
                              )}
                              {item.epubPreview?.author && (
                                <span>Author: {item.epubPreview.author}</span>
                              )}
                              {item.epubPreview?.publisher && (
                                <span>
                                  Publisher: {item.epubPreview.publisher}
                                </span>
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
                          {!isItemGrouped && (
                            <>
                              <label className="block sm:col-span-2">
                                <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                                  {isManga ? "Target Work" : "Target Bookshelf"}
                                </span>
                                <select
                                  disabled={isDone || importing}
                                  value={item.workUid}
                                  onChange={(e) => {
                                    const uid = e.target.value;
                                    const picked = readingWorks.find(
                                      (w) => w.uid === uid,
                                    );
                                    updateItem(item.id, {
                                      workUid: uid,
                                      workTitle:
                                        picked?.title ??
                                        preview.suggestedWorkTitle,
                                      subcategory:
                                        picked?.subcategory ?? item.subcategory,
                                    });
                                  }}
                                  className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                                >
                                  <option value="">
                                    {isManga
                                      ? `+ New Work (${preview.suggestedWorkTitle})`
                                      : `+ New Bookshelf (${preview.suggestedWorkTitle})`}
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
                                      {isManga
                                        ? "New Work Title"
                                        : "New Bookshelf Title"}
                                    </span>
                                    <input
                                      type="text"
                                      disabled={isDone || importing}
                                      value={item.workTitle}
                                      onChange={(e) =>
                                        updateItem(item.id, {
                                          workTitle: e.target.value,
                                        })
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
                                  {isManga
                                    ? "Adds/matches unit under selected work without duplicating series entry"
                                    : "Adds/matches volume under selected bookshelf without duplicating bookshelf entry"}
                                </div>
                              )}
                            </>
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
                              value={displayedNumberLabel}
                              onChange={(e) =>
                                updateItem(item.id, {
                                  numberLabel: e.target.value,
                                  numberLabelEdited: true,
                                })
                              }
                              className="mt-0.5 w-full rounded-xl border border-[var(--m3-outline-variant)] bg-[var(--m3-surface)] px-2.5 py-1.5 text-xs text-[var(--m3-on-surface)]"
                            />
                          </label>

                          <label className="block sm:col-span-4">
                            <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--m3-on-surface-variant)]">
                              {isItemGrouped
                                ? "Book Title (Cleaned)"
                                : "Unit Title (Cleaned)"}
                            </span>
                            <input
                              type="text"
                              disabled={isDone || importing}
                              value={item.unitTitle}
                              onChange={(e) =>
                                updateItem(item.id, {
                                  unitTitle: e.target.value,
                                })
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
            </>
          )}
        </div>

        {/* Footer */}
        {!(!isMangaMode && novelSourceTab === "webnovel") && (
          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--m3-outline-variant)] px-6 py-4">
            <div className="text-xs text-[var(--m3-on-surface-variant)]">
              {isMangaMode && mangaSourceTab === "catalog"
                ? "Browse the Mokuro catalog or paste a catalog / .cbz URL to download offline."
                : items.length === 0
                  ? isMangaMode
                    ? "Original archive files remain untouched on disk"
                    : "Original EPUB files remain untouched on disk"
                  : `${doneCount}/${items.length} imported · ${pendingCount} pending`}
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={importing}
                onClick={onClose}
                className="rounded-full bg-[var(--m3-surface-high)] px-4 py-2 text-xs font-medium text-[var(--m3-on-surface)] hover:bg-[var(--m3-surface-highest)] cursor-pointer"
              >
                {isMangaMode && mangaSourceTab === "catalog"
                  ? "Close"
                  : doneCount > 0 && pendingCount === 0
                    ? "Done"
                    : "Cancel"}
              </button>

              {(!isMangaMode || mangaSourceTab === "local") && singleDoneResult && onOpenReader && (
                <button
                  type="button"
                  onClick={() =>
                    onOpenReader(
                      singleDoneResult.work.work.uid,
                      singleDoneResult.unit.uid,
                    )
                  }
                  className="inline-flex items-center gap-1.5 rounded-full bg-[var(--m3-primary)] px-5 py-2 text-xs font-semibold text-[var(--m3-on-primary)] hover:opacity-90 cursor-pointer"
                >
                  <BookOpen className="h-3.5 w-3.5" />
                  Open in Reader
                </button>
              )}

              {(!isMangaMode || mangaSourceTab === "local") && pendingCount > 0 && (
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
                      ? isMangaMode
                        ? "Import Manga"
                        : "Import Novel"
                      : isMangaMode
                        ? `Import ${pendingCount} Volumes`
                        : isGrouped
                          ? `Import ${pendingCount} Books to Bookshelf`
                          : `Import ${pendingCount} Novels`}
                  </button>
                </>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
