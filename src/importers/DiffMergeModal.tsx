import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { ArrowRight, Check, Download, ExternalLink, Loader2, Search, X } from "lucide-react";
import { CoverImage } from "../library/CoverImage";
import { groupByTagNamespace } from "../library/tagGroups";
import type { AppServices, WorkDetail } from "../services/types";
import {
  buildApplyImportInput,
  computeMetadataDiff,
  defaultDiffSelection,
  tagKey,
  type DiffSelectionState,
  type ScalarFieldId,
} from "./diffEngine";
import {
  detectProviderFromUrl,
  getProvider,
  METADATA_PROVIDERS,
  type ImporterSearchHit,
  type ProposedMetadata,
  type ProviderId,
} from "./index";

interface DiffMergeModalProps {
  services: AppServices;
  existingDetail?: WorkDetail | null;
  initialSource?: { provider: ProviderId; url: string } | null;
  initialMode?: "jiten" | "url";
  onApplied: (detail: WorkDetail) => void;
  onClose: () => void;
}

export function DiffMergeModal({
  services,
  existingDetail = null,
  initialSource = null,
  initialMode,
  onApplied,
  onClose,
}: DiffMergeModalProps) {
  const [providerId, setProviderId] = useState<ProviderId>(
    initialMode === "jiten" ? "jiten" : (initialSource?.provider ?? "jiten"),
  );
  const [query, setQuery] = useState(
    initialMode === "url"
      ? (initialSource?.url ?? "")
      : (initialSource?.url ?? existingDetail?.work.title ?? ""),
  );
  const [searching, setSearching] = useState(false);
  const [hits, setHits] = useState<ImporterSearchHit[]>([]);

  const [loadingDetails, setLoadingDetails] = useState(false);
  const [proposed, setProposed] = useState<ProposedMetadata | null>(null);
  const [previewCoverDataUrl, setPreviewCoverDataUrl] = useState<string | null>(
    null,
  );
  const [coverDownloading, setCoverDownloading] = useState(false);
  const [selection, setSelection] = useState<DiffSelectionState | null>(null);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestIdRef = useRef(0);

  const provider = useMemo(() => getProvider(providerId), [providerId]);

  const loadProposal = useCallback(
    async (targetProviderId: ProviderId, idOrUrl: string) => {
      const reqId = ++requestIdRef.current;
      setError(null);
      setLoadingDetails(true);
      setProposed(null);
      setPreviewCoverDataUrl(null);
      setCoverDownloading(false);
      try {
        const prov = getProvider(targetProviderId);
        const meta = await prov.fetchDetails(idOrUrl, services.fetchExternalText);
        if (requestIdRef.current !== reqId) return;
        const plan = computeMetadataDiff(existingDetail, meta);
        setProposed(meta);
        setSelection(defaultDiffSelection(plan));

        if (meta.coverUrl) {
          setCoverDownloading(true);
          void services
            .previewCover(meta.coverUrl, meta.coverHeaders)
            .then((dataUrl) => {
              if (requestIdRef.current === reqId) {
                setPreviewCoverDataUrl(dataUrl);
              }
            })
            .catch(() => {
              if (requestIdRef.current === reqId) {
                setPreviewCoverDataUrl(null);
              }
            })
            .finally(() => {
              if (requestIdRef.current === reqId) {
                setCoverDownloading(false);
              }
            });
        }
      } catch (err) {
        if (requestIdRef.current === reqId) {
          setError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        if (requestIdRef.current === reqId) {
          setLoadingDetails(false);
        }
      }
    },
    [services, existingDetail],
  );

  useEffect(() => {
    if (initialSource) {
      void loadProposal(initialSource.provider, initialSource.url);
    }
  }, [initialSource, loadProposal]);

  const handleSearchOrFetch = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (!trimmed) return;
    setError(null);

    const detected = detectProviderFromUrl(trimmed);
    if (detected) {
      setProviderId(detected.id);
      await loadProposal(detected.id, trimmed);
      return;
    }

    if (!provider.supportsSearch) {
      await loadProposal(provider.id, trimmed);
      return;
    }

    setSearching(true);
    setHits([]);
    try {
      const results = await provider.search(trimmed, services.fetchExternalText);
      setHits(results);
      if (results.length === 0) {
        setError(`No results found on ${provider.label} for "${trimmed}".`);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSearching(false);
    }
  };

  const diffPlan = useMemo(() => {
    if (!proposed) return null;
    return computeMetadataDiff(existingDetail, proposed);
  }, [existingDetail, proposed]);

  const toggleScalar = (id: ScalarFieldId) => {
    setSelection((prev) => {
      if (!prev) return prev;
      const next = new Set(prev.selectedScalars);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return { ...prev, selectedScalars: next };
    });
  };

  const toggleExtra = (key: string) => {
    setSelection((prev) => {
      if (!prev) return prev;
      const next = new Set(prev.selectedExtraKeys);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return { ...prev, selectedExtraKeys: next };
    });
  };

  const toggleTag = (key: string) => {
    setSelection((prev) => {
      if (!prev) return prev;
      const next = new Set(prev.selectedTagKeys);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return { ...prev, selectedTagKeys: next };
    });
  };

  const toggleUnit = (sortIndex: number) => {
    setSelection((prev) => {
      if (!prev) return prev;
      const next = new Set(prev.selectedUnitIndices);
      if (next.has(sortIndex)) next.delete(sortIndex);
      else next.add(sortIndex);
      return { ...prev, selectedUnitIndices: next };
    });
  };

  const setAllUnits = (selectAll: boolean) => {
    if (!proposed) return;
    setSelection((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        selectedUnitIndices: selectAll
          ? new Set(proposed.units.map((u) => u.sortIndex))
          : new Set(),
      };
    });
  };

  const handleApply = async () => {
    if (!proposed || !selection) return;
    setApplying(true);
    setError(null);
    try {
      let mainCoverSha: string | null = null;
      if (selection.selectedScalars.has("cover") && proposed.coverUrl) {
        try {
          mainCoverSha = await services.downloadAndStoreCover(
            proposed.coverUrl,
            proposed.coverHeaders,
          );
        } catch {
          mainCoverSha = null;
        }
      }

      const unitCoverShaBySortIndex = new Map<number, string>();
      const unitCoverTargets = proposed.units.filter(
        (u) => selection.selectedUnitIndices.has(u.sortIndex) && Boolean(u.coverUrl),
      );
      const BATCH_SIZE = 4;
      for (let i = 0; i < unitCoverTargets.length; i += BATCH_SIZE) {
        const batch = unitCoverTargets.slice(i, i + BATCH_SIZE);
        await Promise.all(
          batch.map(async (u) => {
            if (!u.coverUrl) return;
            try {
              const sha = await services.downloadAndStoreCover(
                u.coverUrl,
                proposed.coverHeaders,
              );
              unitCoverShaBySortIndex.set(u.sortIndex, sha);
            } catch {
              // Ignore individual unit cover failures so metadata scaffolding still succeeds.
            }
          }),
        );
      }

      const payload = buildApplyImportInput(
        existingDetail,
        proposed,
        selection,
        mainCoverSha,
        unitCoverShaBySortIndex,
      );
      const updated = await services.applyMetadataImport(payload);
      onApplied(updated);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setApplying(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs">
      <div className="flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-elevated)] shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-6 py-4">
          <div>
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              {existingDetail
                ? `Enrich Metadata — ${existingDetail.work.title}`
                : "Import Work Metadata"}
            </h2>
            <p className="text-xs text-[var(--text-muted)]">
              Fetch from {METADATA_PROVIDERS.length} providers through Kyaru's SSRF-hardened proxy and review changes before applying.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            aria-label="Close modal"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-5 overflow-y-auto p-6">
          {/* Provider tabs + Search/URL bar */}
          <div className="space-y-3">
            <div className="flex flex-wrap gap-1.5">
              {METADATA_PROVIDERS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => {
                    setProviderId(p.id);
                    setHits([]);
                    setError(null);
                  }}
                  className={`rounded-lg border px-3 py-1.5 text-xs font-medium transition-colors ${
                    providerId === p.id
                      ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                  }`}
                >
                  {p.label}
                </button>
              ))}
            </div>

            <form onSubmit={handleSearchOrFetch} className="flex gap-2">
              <div className="relative flex-1">
                <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--text-muted)]" />
                <input
                  type="text"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder={provider.placeholder}
                  className="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] py-2 pl-9 pr-3 text-sm text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
                />
              </div>
              <button
                type="submit"
                disabled={searching || loadingDetails}
                className="inline-flex items-center gap-1.5 rounded-xl bg-[var(--accent)] px-4 py-2 text-xs font-semibold text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
              >
                {searching || loadingDetails ? (
                  <Loader2 className="h-4 w-4 animate-spin" />
                ) : (
                  <Download className="h-4 w-4" />
                )}
                {provider.supportsSearch && !detectProviderFromUrl(query)
                  ? "Search"
                  : "Fetch"}
              </button>
            </form>
          </div>

          {error && (
            <div className="rounded-xl border border-[var(--danger)]/40 bg-[var(--danger)]/10 px-4 py-2.5 text-xs text-[var(--danger)]">
              {error}
            </div>
          )}

          {loadingDetails && (
            <div className="flex items-center justify-center gap-2 py-10 text-sm text-[var(--text-secondary)]">
              <Loader2 className="h-4 w-4 animate-spin" />
              Fetching metadata from {provider.label}...
            </div>
          )}

          {/* Search results picker */}
          {!proposed && !loadingDetails && hits.length > 0 && (
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {hits.map((hit) => (
                <button
                  key={`${hit.provider}:${hit.externalId}`}
                  type="button"
                  onClick={() => void loadProposal(hit.provider, hit.url)}
                  className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3 text-left transition-colors hover:border-[var(--accent)]/60 hover:bg-[var(--surface-hover)]"
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-sm font-semibold text-[var(--text-primary)]">
                      {hit.title}
                    </div>
                    {hit.subtitle && (
                      <div className="mt-0.5 truncate text-xs text-[var(--text-muted)]">
                        {hit.subtitle}
                      </div>
                    )}
                  </div>
                  <ArrowRight className="h-4 w-4 shrink-0 text-[var(--text-muted)]" />
                </button>
              ))}
            </div>
          )}

          {/* Interactive Diff-Merge View */}
          {proposed && diffPlan && selection && (
            <div className="space-y-5">
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-3">
                <div className="flex items-center gap-2 text-xs">
                  <span className="rounded-full bg-[var(--accent-soft)] px-2.5 py-0.5 font-semibold text-[var(--accent)]">
                    {proposed.providerLabel}
                  </span>
                  <a
                    href={proposed.sourceUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    onClick={(e) => {
                      e.preventDefault();
                      void services.openExternalUrl(proposed.sourceUrl).catch((err) => {
                        setError(err instanceof Error ? err.message : String(err));
                      });
                    }}
                    className="inline-flex items-center gap-1 text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:underline cursor-pointer"
                  >
                    {proposed.sourceUrl}
                    <ExternalLink className="h-3 w-3" />
                  </a>
                </div>
                {hits.length > 0 && (
                  <button
                    type="button"
                    onClick={() => setProposed(null)}
                    className="text-xs text-[var(--accent)] hover:underline"
                  >
                    Back to search results
                  </button>
                )}
              </div>

              {/* Side-by-side cover preview */}
              {proposed.coverUrl && (
                <div className="flex items-center gap-4 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
                  <div className="flex items-center gap-3">
                    {existingDetail && (
                      <>
                        <div className="text-center">
                          <div className="mb-1 text-[10px] font-semibold uppercase text-[var(--text-muted)]">
                            Old
                          </div>
                          <CoverImage
                            services={services}
                            sha256={existingDetail.work.coverBlobSha256}
                            title={existingDetail.work.title}
                            className="h-24 w-16"
                          />
                        </div>
                        <ArrowRight className="h-4 w-4 text-[var(--text-muted)]" />
                      </>
                    )}
                    <div className="text-center">
                      <div className="mb-1 text-[10px] font-semibold uppercase text-[var(--accent)]">
                        New
                      </div>
                      {coverDownloading ? (
                        <div className="flex h-24 w-16 items-center justify-center rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-2)]">
                          <Loader2 className="h-4 w-4 animate-spin text-[var(--text-muted)]" />
                        </div>
                      ) : previewCoverDataUrl ? (
                        <img
                          src={previewCoverDataUrl}
                          alt={proposed.title ?? "Cover"}
                          className="h-24 w-16 rounded-lg border border-[var(--border-subtle)] object-cover"
                        />
                      ) : (
                        <CoverImage
                          services={services}
                          sha256={null}
                          title={proposed.title ?? "Cover"}
                          className="h-24 w-16"
                        />
                      )}
                    </div>
                  </div>
                  <div className="text-xs text-[var(--text-secondary)]">
                    {previewCoverDataUrl
                      ? "Cover preview verified (persisted to store only when applied)."
                      : coverDownloading
                        ? "Downloading & validating cover..."
                        : "Cover preview unavailable; download failed or unsupported format."}
                  </div>
                </div>
              )}

              {/* Scalar field diffs */}
              <div className="space-y-2">
                <h3 className="text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                  Core Fields
                </h3>
                {diffPlan.scalars.map((row) => (
                  <label
                    key={row.id}
                    className="flex cursor-pointer items-start gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3 hover:bg-[var(--surface-hover)]/40"
                  >
                    <input
                      type="checkbox"
                      checked={selection.selectedScalars.has(row.id)}
                      onChange={() => toggleScalar(row.id)}
                      className="mt-1 accent-[var(--accent)]"
                    />
                    <div className="min-w-0 flex-1 space-y-1 text-xs">
                      <div className="flex items-center gap-2">
                        <span className="font-semibold text-[var(--text-primary)]">
                          {row.label}
                        </span>
                        {row.provenance === "entireSeries" && (
                          <span className="rounded bg-[var(--warning)]/20 px-1.5 py-0.5 text-[10px] font-medium text-[var(--warning)]">
                            From Entire Series
                          </span>
                        )}
                      </div>
                      {row.oldDisplay && (
                        <div className="line-through text-[var(--text-muted)]">
                          {row.oldDisplay}
                        </div>
                      )}
                      <div className="whitespace-pre-wrap text-[var(--success)]">
                        {row.newDisplay}
                      </div>
                    </div>
                  </label>
                ))}
              </div>

              {/* extra_data diffs */}
              {diffPlan.extraData.length > 0 && (
                <div className="space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                    extra_data Facets
                  </h3>
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    {diffPlan.extraData.map((row) => (
                      <label
                        key={row.key}
                        className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2.5 text-xs"
                      >
                        <input
                          type="checkbox"
                          checked={selection.selectedExtraKeys.has(row.key)}
                          onChange={() => toggleExtra(row.key)}
                          className="mt-0.5 accent-[var(--accent)]"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
                            <span className="truncate">{row.key}</span>
                            {row.provenance === "entireSeries" && (
                              <span className="rounded bg-[var(--warning)]/20 px-1 py-0.2 text-[9px] text-[var(--warning)]">
                                Series
                              </span>
                            )}
                          </div>
                          {row.oldValue !== undefined && row.changed && (
                            <div className="truncate line-through text-[var(--text-muted)]">
                              {row.oldValue}
                            </div>
                          )}
                          <div className="truncate text-[var(--text-secondary)]">
                            {row.newValue}
                          </div>
                        </div>
                      </label>
                    ))}
                  </div>
                </div>
              )}

              {/* Tags grouped by category */}
              {diffPlan.tags.length > 0 && (
                <div className="space-y-3">
                  {groupByTagNamespace(
                    diffPlan.tags,
                    (row) => row.tag.namespace,
                  ).map((group) => (
                    <div key={group.namespace} className="space-y-1.5">
                      <h3 className="text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                        {group.label}
                      </h3>
                      <div className="flex flex-wrap gap-1.5">
                        {group.items.map((row) => {
                          const k = tagKey(row.tag);
                          const checked = selection.selectedTagKeys.has(k);
                          return (
                            <button
                              key={k}
                              type="button"
                              onClick={() => toggleTag(k)}
                              className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-xs cursor-pointer ${
                                checked
                                  ? "border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                                  : "border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-muted)]"
                              }`}
                            >
                              {checked && <Check className="h-3 w-3" />}
                              {row.tag.name}
                              {row.alreadyPresent && " (linked)"}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  ))}
                </div>
              )}

              {/* Unit Scaffolder (Jiten child volumes/episodes) */}
              {diffPlan.units.length > 0 && (
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <h3 className="text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                      Child Units Scaffolder ({diffPlan.units.length})
                    </h3>
                    <div className="flex gap-2 text-xs">
                      <button
                        type="button"
                        onClick={() => setAllUnits(true)}
                        className="text-[var(--accent)] hover:underline"
                      >
                        Select all
                      </button>
                      <button
                        type="button"
                        onClick={() => setAllUnits(false)}
                        className="text-[var(--text-muted)] hover:underline"
                      >
                        Deselect all
                      </button>
                    </div>
                  </div>
                  <div className="max-h-56 space-y-1.5 overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
                    {diffPlan.units.map((row) => (
                      <label
                        key={`${row.unit.unitKind}-${row.unit.sortIndex}`}
                        className="flex cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-xs hover:bg-[var(--surface-hover)]"
                      >
                        <div className="flex min-w-0 items-center gap-2">
                          <input
                            type="checkbox"
                            checked={selection.selectedUnitIndices.has(
                              row.unit.sortIndex,
                            )}
                            onChange={() => toggleUnit(row.unit.sortIndex)}
                            className="accent-[var(--accent)]"
                          />
                          <span className="shrink-0 font-medium text-[var(--text-secondary)]">
                            {row.unit.unitKind} {row.unit.numberLabel}
                          </span>
                          <span className="truncate text-[var(--text-primary)]">
                            {row.unit.title}
                          </span>
                        </div>
                        <div className="flex shrink-0 items-center gap-2 text-[var(--text-muted)]">
                          {row.unit.characterCount > 0 && (
                            <span className="tabular-nums">
                              {row.unit.characterCount.toLocaleString()} chars
                            </span>
                          )}
                          {row.unit.subtitle && (
                            <span className="rounded bg-[var(--surface-2)] px-1.5 py-0.5 text-[10px]">
                              {row.unit.subtitle}
                            </span>
                          )}
                          <span className="rounded bg-[var(--bg-elevated)] px-1.5 py-0.5 text-[10px]">
                            {row.alreadyExists ? "Existing (keeps status)" : "New"}
                          </span>
                        </div>
                      </label>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--border-subtle)] px-6 py-4">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-[var(--border-subtle)] px-4 py-2 text-sm text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={!proposed || applying || coverDownloading}
            onClick={() => void handleApply()}
            className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] px-4 py-2 text-sm font-medium text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
          >
            {applying && <Loader2 className="h-4 w-4 animate-spin" />}
            {existingDetail ? "Apply Selected Changes" : "Import Work"}
          </button>
        </div>
      </div>
    </div>
  );
}
