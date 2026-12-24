import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
let platformOrigin = "kyaru-media://localhost/";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
  // Mirrors real Tauri v2 convertFileSrc behavior: percent-encodes the entire path argument
  convertFileSrc: (filePath: string, protocol = "asset") => {
    const base =
      protocol === "kyaru-media" ? platformOrigin : `${protocol}://localhost/`;
    return `${base}${encodeURIComponent(filePath)}`;
  },
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: vi.fn(),
  }),
}));

import { createDesktopServices } from "./desktop";

describe("createDesktopServices kyaru-media URL routing", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue({});
    platformOrigin = "kyaru-media://localhost/";
  });

  it("builds unencoded slash-separated EPUB, manga, and unit asset URLs on Linux/macOS", async () => {
    const svc = createDesktopServices();

    await svc.openUnitEpub("unit-123");
    expect(invokeMock).toHaveBeenLastCalledWith("open_unit_epub_cmd", {
      unitUid: "unit-123",
      assetBase: "kyaru-media://localhost/epub/unit-123",
    });

    await svc.loadUnitEpubChapter("unit-123", 2);
    expect(invokeMock).toHaveBeenLastCalledWith("load_unit_epub_chapter_cmd", {
      unitUid: "unit-123",
      chapterIndex: 2,
      assetBase: "kyaru-media://localhost/epub/unit-123",
    });

    expect(svc.getUnitEpubResourceUrl("unit-123", "OEBPS/Images/挿絵 01.jpg")).toBe(
      "kyaru-media://localhost/epub/unit-123/OEBPS/Images/%E6%8C%BF%E7%B5%B5%2001.jpg",
    );
    expect(svc.getUnitMangaPageUrl("unit-123", 4)).toBe(
      "kyaru-media://localhost/manga/unit-123/4",
    );
    expect(svc.resolveUnitMediaStreamUrl("unit-123", "managed://ep1.mkv")).toBe(
      "kyaru-media://localhost/unit/unit-123",
    );
  });

  it("preserves Windows http://kyaru-media.localhost origin without encoding route slashes", async () => {
    platformOrigin = "http://kyaru-media.localhost/";
    const svc = createDesktopServices();

    await svc.loadUnitEpubChapter("unit-win", 0);
    expect(invokeMock).toHaveBeenLastCalledWith("load_unit_epub_chapter_cmd", {
      unitUid: "unit-win",
      chapterIndex: 0,
      assetBase: "http://kyaru-media.localhost/epub/unit-win",
    });
  });
});
