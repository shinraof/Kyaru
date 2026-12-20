import type {
  CreateTagInput,
  MediaCategory,
  UnitKind,
} from "../services/types";

export type ProviderId =
  | "jiten"
  | "anilist"
  | "vndb"
  | "bookmeter"
  | "backloggd"
  | "dmm"
  | "imdb"
  | "bookwalker"
  | "cmoa"
  | "shonenjumpplus";

export type FieldProvenance = "direct" | "entireSeries";

export interface ImporterSearchHit {
  provider: ProviderId;
  externalId: string;
  title: string;
  subtitle?: string;
  url: string;
  coverUrl?: string;
  category?: MediaCategory;
  subcategory?: string;
}

export interface ProposedUnit {
  unitKind: UnitKind;
  sortIndex: number;
  numberLabel: string;
  title: string;
  characterCount: number;
  pageCount: number;
  durationSeconds: number;
  coverUrl?: string;
  subtitle?: string;
}

export interface ProposedMetadata {
  provider: ProviderId;
  providerLabel: string;
  sourceKey: string;
  sourceUrl: string;
  title?: string;
  category?: MediaCategory;
  subcategory?: string;
  language?: string;
  description?: string;
  coverUrl?: string;
  coverHeaders?: Record<string, string>;
  characterCountTarget?: number;
  unitCountTarget?: number;
  extraData: Record<string, string>;
  tags: CreateTagInput[];
  units: ProposedUnit[];
  fieldSources: Record<string, FieldProvenance>;
}

export type FetchTextFn = (
  url: string,
  method: "GET" | "POST",
  body?: string,
  headers?: Record<string, string>,
) => Promise<string>;

export interface MetadataProvider {
  id: ProviderId;
  label: string;
  sourceKey: string;
  supportsSearch: boolean;
  placeholder: string;
  matchesUrl(url: string): boolean;
  search(query: string, fetchText: FetchTextFn): Promise<ImporterSearchHit[]>;
  fetchDetails(
    idOrUrl: string,
    fetchText: FetchTextFn,
  ): Promise<ProposedMetadata>;
}
