import { useState } from "react";
import {
  CheckCircle2,
  Database,
  FileUp,
  FolderOpen,
  Loader2,
  X,
} from "lucide-react";
import type {
  AppServices,
  GsmImportPreview,
  GsmImportResult,
  GsmWorkMappingInput,
  MediaCategory,
  WorkSummary,
} from "../services/types";

interface GsmImportModalProps {
  services: AppServices;
  works: WorkSummary[];
  onClose: () => void;
  onImported: () => void;
}

interface EditableMapping {
  gameName: string;
  mode: "existing" | "create" | "skip";
  targetWorkUid: string;
  createTitle: string;
  category: MediaCategory;
  subcategory: string;
}

function inferCategoryForSubcategory(sub: string): MediaCategory {
  const lower = sub.trim().toLowerCase();
  if (lower === "anime" || lower === "movie" || lower === "drama") return "Watching";
  if (lower === "podcast" || lower === "audiobook") return "Listening";
  if (lower === "manga" || lower === "novel" || lower === "light novel") return "Reading";
  return "Playing";
}

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      resolve(commaIdx >= 0 ? result.slice(commaIdx + 1) : result);
    };
    reader.onerror = () => reject(new Error("Failed to read selected file"));
    reader.readAsDataURL(file);
  });
}

export function GsmImportModal({
  services,
  works,
  onClose,
  onImported,
}: GsmImportModalProps) {
  const isWeb = services.kind === "web";
  const [dbPath, setDbPath] = useState("");
  const [dbBase64, setDbBase64] = useState<string | null>(null);
  const [fileName, setFileName] = useState<string | null>(null);
  const [preview, setPreview] = useState<GsmImportPreview | null>(null);
  const [mappings, setMappings] = useState<EditableMapping[]>([]);
  const [loading, setLoading] = useState(false);
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<GsmImportResult | null>(null);

  const inspectDatabase = async (opts: { path?: string; b64?: string | null }) => {
    setLoading(true);
    setError(null);
    setResult(null);
    try {
      const prev = await services.previewGsmImport({
        dbPath: opts.path?.trim() || null,
        dbBase64: opts.b64 ?? null,
      });
      setPreview(prev);
      setMappings(
        prev.works.map((w) => ({
          gameName: w.gameName,
          mode: w.matchedWorkUid ? "existing" : "create",
          targetWorkUid: w.matchedWorkUid ?? works[0]?.uid ?? "",
          createTitle: w.gameName,
          category: w.suggestedCategory,
          subcategory: w.suggestedSubcategory,
        })),
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  };

  const handleFileChange = async (file: File | null) => {
    if (!file) return;
    setFileName(file.name);
    setDbPath("");
    try {
      const b64 = await fileToBase64(file);
      setDbBase64(b64);
      await inspectDatabase({ b64 });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleBrowseGsmDb = async () => {
    setError(null);
    try {
      const picked = await services.pickLocalFile({
        title: "Select GameSentenceMiner Database (gsm.db)",
        filters: [
          {
            name: "SQLite Database",
            extensions: ["db", "sqlite", "sqlite3"],
          },
        ],
      });
      if (!picked?.trim()) return;
      const trimmed = picked.trim();
      setDbPath(trimmed);
      setDbBase64(null);
      setFileName(null);
      await inspectDatabase({ path: trimmed, b64: null });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleUseDefaultDb = async () => {
    setDbPath("");
    setDbBase64(null);
    setFileName(null);
    await inspectDatabase({ path: "", b64: null });
  };

  const handleApplyImport = async () => {
    if (!preview) return;
    setImporting(true);
    setError(null);
    try {
      const payloadMappings: GsmWorkMappingInput[] = mappings.map((m) => ({
        gameName: m.gameName,
        targetWorkUid: m.mode === "existing" ? m.targetWorkUid || null : null,
        createTitle: m.mode === "create" ? m.createTitle.trim() || m.gameName : null,
        category: m.category,
        subcategory: m.subcategory,
        skip: m.mode === "skip",
      }));
      const res = await services.applyGsmImport({
        dbPath: dbPath.trim() || null,
        dbBase64: dbBase64,
        mappings: payloadMappings,
      });
      setResult(res);
      onImported();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setImporting(false);
    }
  };

  const updateMapping = (idx: number, patch: Partial<EditableMapping>) => {
    setMappings((prev) => prev.map((m, i) => (i === idx ? { ...m, ...patch } : m)));
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="flex max-h-[88vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-4">
          <div className="flex items-center gap-2.5">
            <Database className="h-4 w-4 text-[var(--m3-primary)]" />
            <div>
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                Import GameSentenceMiner History (gsm.db)
              </h2>
              <p className="text-xs text-[var(--text-muted)]">
                Opens gsm.db strictly read-only, deduplicates previously imported lines, and preserves Anki note links.
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
            aria-label="Close GSM import modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-5">
          {error && (
            <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-2.5 text-xs text-rose-300">
              {error}
            </div>
          )}

          {result ? (
            <div className="space-y-4 rounded-xl border border-[var(--m3-success)]/30 bg-[var(--m3-success)]/10 p-5">
              <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
                <CheckCircle2 className="h-5 w-5 text-[var(--m3-success)]" />
                Import Complete
              </div>
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                  <div className="text-[11px] text-[var(--text-muted)]">Sentences Imported</div>
                  <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--text-primary)]">
                    {result.sentencesImported.toLocaleString()}
                  </div>
                </div>
                <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                  <div className="text-[11px] text-[var(--text-muted)]">Duplicates Skipped</div>
                  <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--text-secondary)]">
                    {result.duplicatesSkipped.toLocaleString()}
                  </div>
                </div>
                <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                  <div className="text-[11px] text-[var(--text-muted)]">Sessions Created</div>
                  <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--text-primary)]">
                    {result.sessionsCreated.toLocaleString()}
                  </div>
                </div>
                <div className="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                  <div className="text-[11px] text-[var(--text-muted)]">Anki Links</div>
                  <div className="mt-0.5 font-mono text-lg font-semibold tabular-nums text-[var(--m3-primary)]">
                    {result.miningLinksCreated.toLocaleString()}
                  </div>
                </div>
              </div>
              <p className="text-xs text-[var(--text-secondary)]">
                Background tokenization and daily rollup recalculation have been queued automatically.
              </p>
            </div>
          ) : (
            <>
              {/* Source selection */}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                <label className="flex cursor-pointer flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-[var(--border-subtle)] bg-[var(--surface-1)] p-4 text-center transition-colors hover:border-[var(--m3-primary)]/60">
                  <FileUp className="h-5 w-5 text-[var(--m3-primary)]" />
                  <div className="text-xs font-medium text-[var(--text-primary)]">
                    {fileName ? `Selected: ${fileName}` : "Select gsm.db file"}
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)]">
                    Upload or drop your SQLite gsm.db file
                  </div>
                  <input
                    type="file"
                    accept=".db,.sqlite,.sqlite3"
                    className="hidden"
                    onChange={(e) => void handleFileChange(e.target.files?.[0] ?? null)}
                  />
                </label>

                <div className="flex flex-col justify-between gap-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
                  {isWeb ? (
                    <div>
                      <label className="block text-xs font-medium text-[var(--text-primary)]">
                        Or enter local gsm.db path
                      </label>
                      <input
                        type="text"
                        value={dbPath}
                        onChange={(e) => {
                          setDbPath(e.target.value);
                          setDbBase64(null);
                          setFileName(null);
                        }}
                        placeholder="/home/user/.config/GameSentenceMiner/gsm.db"
                        className="mt-1.5 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-1.5 font-mono text-xs text-[var(--text-primary)]"
                      />
                    </div>
                  ) : (
                    <div className="space-y-1.5">
                      <span className="block text-xs font-medium text-[var(--text-primary)]">
                        Local gsm.db Database
                      </span>
                      <div
                        aria-label="Selected gsm.db path"
                        title={dbPath.trim() || "Auto-detected default gsm.db"}
                        className={`flex items-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-1.5 font-mono text-xs ${
                          dbPath.trim()
                            ? "text-[var(--text-primary)]"
                            : "text-[var(--text-muted)]"
                        }`}
                      >
                        <span className="truncate">
                          {dbPath.trim() || "Auto-detected default gsm.db"}
                        </span>
                      </div>
                    </div>
                  )}

                  <div className="flex flex-wrap items-center gap-2">
                    {!isWeb && (
                      <button
                        type="button"
                        disabled={loading}
                        onClick={() => void handleBrowseGsmDb()}
                        className="inline-flex items-center justify-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        Browse gsm.db…
                      </button>
                    )}
                    {!isWeb && dbPath.trim().length > 0 && (
                      <button
                        type="button"
                        disabled={loading}
                        onClick={() => void handleUseDefaultDb()}
                        className="inline-flex items-center justify-center rounded-lg border border-[var(--border-subtle)] px-2.5 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                      >
                        Use Default
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={loading}
                      onClick={() => void inspectDatabase({ path: dbPath, b64: dbBase64 })}
                      className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
                    >
                      {loading && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                      Inspect Database
                    </button>
                  </div>
                </div>
              </div>

              {preview && (
                <div className="space-y-4">
                  <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">Total Lines</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--text-primary)]">
                        {preview.totalLines.toLocaleString()}
                      </div>
                    </div>
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">New to Import</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--m3-primary)]">
                        {preview.newLines.toLocaleString()}
                      </div>
                    </div>
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">Already Imported</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--text-secondary)]">
                        {preview.alreadyImportedLines.toLocaleString()}
                      </div>
                    </div>
                    <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
                      <div className="text-[11px] text-[var(--text-muted)]">Mined Lines</div>
                      <div className="mt-0.5 font-mono text-base font-semibold tabular-nums text-[var(--m3-success)]">
                        {preview.minedLines.toLocaleString()}
                      </div>
                    </div>
                  </div>

                  <div>
                    <div className="mb-2 flex items-center justify-between text-xs">
                      <span className="font-medium text-[var(--text-secondary)]">
                        Map GSM Titles to Kyaru Works ({preview.works.length})
                      </span>
                      {preview.firstDate && preview.lastDate && (
                        <span className="font-mono text-[11px] tabular-nums text-[var(--text-muted)]">
                          {preview.firstDate} → {preview.lastDate}
                        </span>
                      )}
                    </div>

                    <div className="max-h-[280px] overflow-y-auto rounded-xl border border-[var(--border-subtle)]">
                      <table className="w-full border-collapse text-left text-xs">
                        <thead className="sticky top-0 bg-[var(--surface-1)] text-[var(--text-muted)]">
                          <tr className="border-b border-[var(--border-subtle)]">
                            <th className="px-3 py-2 font-medium">GSM Game</th>
                            <th className="px-3 py-2 text-right font-medium">Lines</th>
                            <th className="px-3 py-2 font-medium">Action</th>
                            <th className="px-3 py-2 font-medium">Target / New Work</th>
                          </tr>
                        </thead>
                        <tbody className="divide-y divide-[var(--border-subtle)] bg-[var(--bg-elevated)]">
                          {preview.works.map((w, idx) => {
                            const m = mappings[idx];
                            if (!m) return null;
                            return (
                              <tr key={w.gameName}>
                                <td className="px-3 py-2.5">
                                  <div className="font-medium text-[var(--text-primary)]">
                                    {w.gameName}
                                  </div>
                                  <div className="font-mono text-[10px] tabular-nums text-[var(--text-muted)]">
                                    {w.totalChars.toLocaleString()} chars · {w.minedLineCount} mined
                                  </div>
                                </td>
                                <td className="px-3 py-2.5 text-right font-mono tabular-nums text-[var(--text-secondary)]">
                                  <div>{w.lineCount.toLocaleString()}</div>
                                  {w.alreadyImportedCount > 0 && (
                                    <div className="text-[10px] text-[var(--text-muted)]">
                                      ({w.alreadyImportedCount} dup)
                                    </div>
                                  )}
                                </td>
                                <td className="px-3 py-2.5">
                                  <select
                                    value={m.mode}
                                    onChange={(e) =>
                                      updateMapping(idx, {
                                        mode: e.target.value as EditableMapping["mode"],
                                      })
                                    }
                                    className="rounded-md border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 text-xs text-[var(--text-primary)]"
                                  >
                                    <option value="existing">Match existing</option>
                                    <option value="create">Create new work</option>
                                    <option value="skip">Skip</option>
                                  </select>
                                </td>
                                <td className="px-3 py-2.5">
                                  {m.mode === "existing" ? (
                                    <select
                                      value={m.targetWorkUid}
                                      onChange={(e) =>
                                        updateMapping(idx, { targetWorkUid: e.target.value })
                                      }
                                      className="w-full rounded-md border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 text-xs text-[var(--text-primary)]"
                                    >
                                      {works.map((wk) => (
                                        <option key={wk.uid} value={wk.uid}>
                                          {wk.title} ({wk.subcategory})
                                        </option>
                                      ))}
                                    </select>
                                  ) : m.mode === "create" ? (
                                    <div className="flex items-center gap-1.5">
                                      <input
                                        type="text"
                                        value={m.createTitle}
                                        onChange={(e) =>
                                          updateMapping(idx, { createTitle: e.target.value })
                                        }
                                        className="min-w-0 flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 text-xs text-[var(--text-primary)]"
                                      />
                                      <select
                                        value={m.subcategory}
                                        onChange={(e) => {
                                          const nextSub = e.target.value;
                                          updateMapping(idx, {
                                            subcategory: nextSub,
                                            category: inferCategoryForSubcategory(nextSub),
                                          });
                                        }}
                                        className="rounded-md border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 text-xs text-[var(--text-primary)]"
                                      >
                                        <option value="Game">Playing · Game</option>
                                        <option value="Visual Novel">Playing · Visual Novel</option>
                                        <option value="Anime">Watching · Anime</option>
                                        <option value="Manga">Reading · Manga</option>
                                        <option value="Novel">Reading · Novel</option>
                                        <option value="Podcast">Listening · Podcast</option>
                                      </select>
                                    </div>
                                  ) : (
                                    <span className="text-[11px] text-[var(--text-muted)]">
                                      Will not be imported
                                    </span>
                                  )}
                                </td>
                              </tr>
                            );
                          })}
                        </tbody>
                      </table>
                    </div>
                  </div>
                </div>
              )}
            </>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-3">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-[var(--border-subtle)] px-3 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          >
            {result ? "Done" : "Cancel"}
          </button>
          {!result && (
            <button
              type="button"
              disabled={!preview || importing || preview.newLines === 0}
              onClick={() => void handleApplyImport()}
              className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--m3-primary)] px-4 py-1.5 text-xs font-medium text-[var(--m3-on-primary)] transition-opacity hover:opacity-90 disabled:opacity-45"
            >
              {importing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              Import {preview ? preview.newLines.toLocaleString() : ""} Sentences
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
