import { anilistProvider } from "./providers/anilist";
import { backloggdProvider } from "./providers/backloggd";
import { bookmeterProvider } from "./providers/bookmeter";
import { bookwalkerProvider } from "./providers/bookwalker";
import { cmoaProvider } from "./providers/cmoa";
import { dmmProvider } from "./providers/dmm";
import { imdbProvider } from "./providers/imdb";
import { jitenProvider } from "./providers/jiten";
import { shonenjumpplusProvider } from "./providers/shonenjumpplus";
import { vndbProvider } from "./providers/vndb";
import type { MetadataProvider, ProviderId } from "./types";

export type {
  FetchTextFn,
  FieldProvenance,
  ImporterSearchHit,
  MetadataProvider,
  ProposedMetadata,
  ProposedUnit,
  ProviderId,
} from "./types";

export const METADATA_PROVIDERS: MetadataProvider[] = [
  jitenProvider,
  anilistProvider,
  vndbProvider,
  bookmeterProvider,
  bookwalkerProvider,
  cmoaProvider,
  shonenjumpplusProvider,
  imdbProvider,
  backloggdProvider,
  dmmProvider,
];

export function getProvider(id: ProviderId): MetadataProvider {
  const found = METADATA_PROVIDERS.find((p) => p.id === id);
  if (!found) {
    throw new Error(`Unknown metadata provider: ${id}`);
  }
  return found;
}

export function detectProviderFromUrl(url: string): MetadataProvider | null {
  const trimmed = url.trim();
  if (!/^https?:\/\//i.test(trimmed)) {
    return null;
  }
  return METADATA_PROVIDERS.find((p) => p.matchesUrl(trimmed)) ?? null;
}

export function findRefreshableSource(
  extraData: Record<string, string>,
): { provider: MetadataProvider; url: string } | null {
  for (const provider of METADATA_PROVIDERS) {
    const target = provider.sourceKey.toLowerCase();
    for (const [k, v] of Object.entries(extraData)) {
      if (k.toLowerCase() === target && /^https?:\/\//i.test(v.trim())) {
        return { provider, url: v.trim() };
      }
    }
  }
  return null;
}
