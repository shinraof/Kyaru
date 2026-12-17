const seedCache = new Map<string, string>();

function toHexByte(n: number): string {
  return Math.max(0, Math.min(255, Math.round(n)))
    .toString(16)
    .padStart(2, "0");
}

/**
 * Samples a downscaled 24x24 canvas of a cover image and picks the most
 * visually expressive vibrant pixel cluster as an M3 seed hex.
 */
export async function extractSeedFromCoverUrl(url: string): Promise<string | null> {
  const cached = seedCache.get(url);
  if (cached) {
    return cached;
  }

  return new Promise((resolve) => {
    const img = new Image();
    img.crossOrigin = "anonymous";

    img.onload = () => {
      try {
        const size = 24;
        const canvas = document.createElement("canvas");
        canvas.width = size;
        canvas.height = size;
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          resolve(null);
          return;
        }
        ctx.drawImage(img, 0, 0, size, size);
        const { data } = ctx.getImageData(0, 0, size, size);

        let bestScore = -1;
        let bestRgb: [number, number, number] | null = null;
        let sumR = 0;
        let sumG = 0;
        let sumB = 0;
        let count = 0;

        for (let i = 0; i < data.length; i += 4) {
          const a = data[i + 3];
          if (a < 128) continue;
          const r = data[i];
          const g = data[i + 1];
          const b = data[i + 2];

          sumR += r;
          sumG += g;
          sumB += b;
          count += 1;

          const max = Math.max(r, g, b);
          const min = Math.min(r, g, b);
          const luma = (max + min) / 510;
          const chroma = (max - min) / 255;
          // Prefer vibrant mid-luminance pixels over pure black/white backgrounds.
          const midWeight = 1 - Math.abs(luma - 0.52) * 1.4;
          const score = chroma * Math.max(0.15, midWeight);

          if (score > bestScore) {
            bestScore = score;
            bestRgb = [r, g, b];
          }
        }

        const chosen =
          bestRgb && bestScore > 0.12
            ? bestRgb
            : count > 0
              ? [sumR / count, sumG / count, sumB / count]
              : null;

        if (!chosen) {
          resolve(null);
          return;
        }

        const hex = `#${toHexByte(chosen[0])}${toHexByte(chosen[1])}${toHexByte(chosen[2])}`;
        seedCache.set(url, hex);
        resolve(hex);
      } catch {
        resolve(null);
      }
    };

    img.onerror = () => resolve(null);
    img.src = url;
  });
}
