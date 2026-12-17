import { useEffect, useState } from "react";
import type { AppServices } from "../services/types";

interface CoverImageProps {
  services: AppServices;
  sha256: string | null | undefined;
  title: string;
  className?: string;
}

export function CoverImage({
  services,
  sha256,
  title,
  className = "h-24 w-16",
}: CoverImageProps) {
  const [src, setSrc] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    if (!sha256) {
      setSrc(null);
      return;
    }
    void services
      .loadCoverUrl(sha256)
      .then((resolved) => {
        if (active) setSrc(resolved);
      })
      .catch(() => {
        if (active) setSrc(null);
      });
    return () => {
      active = false;
    };
  }, [services, sha256]);

  if (src) {
    return (
      <img
        src={src}
        alt={`${title} cover`}
        loading="lazy"
        className={`shrink-0 rounded-2xl bg-[var(--m3-surface-high)] object-cover ${className}`}
      />
    );
  }

  const glyph = title.trim().slice(0, 1).toUpperCase() || "K";
  return (
    <div
      aria-hidden="true"
      className={`flex shrink-0 items-center justify-center rounded-2xl bg-[var(--m3-surface-high)] text-sm font-bold text-[var(--m3-on-surface-variant)] ${className}`}
    >
      {glyph}
    </div>
  );
}
