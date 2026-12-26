import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { ThemeProvider } from "../theme/ThemeContext";
import { LibraryView } from "./LibraryView";

beforeAll(() => {
  if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    };
  }
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get: () => 1100,
  });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 900,
  });
  HTMLElement.prototype.getBoundingClientRect = () =>
    ({
      width: 1100,
      height: 900,
      top: 0,
      left: 0,
      bottom: 900,
      right: 1100,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
});

afterEach(() => {
  cleanup();
  try {
    localStorage.clear();
  } catch {
    // ignore
  }
});

async function setupSeededLibrary() {
  const services = createMockServices();
  await services.saveLibraryPreferences({
    viewMode: "grid",
    gridZoom: 100,
    includeArchived: true,
    groupByCategory: false,
    sortConfig: null,
  });

  const seedWorks = (await services.getLibrarySnapshot({ includeArchived: true })).works;
  const book = seedWorks.find((w) => w.category === "Reading")!;
  const originalDetail = await services.getWorkDetail(book.uid);
  const originalDescription = originalDetail.work.description || "Keep my description!";
  if (!originalDetail.work.description) {
    await services.updateWork({
      uid: originalDetail.work.uid,
      title: originalDetail.work.title,
      variant: originalDetail.work.variant,
      category: originalDetail.work.category,
      subcategory: originalDetail.work.subcategory,
      status: originalDetail.work.status,
      trackingStatus: "Ongoing",
      language: originalDetail.work.language,
      description: originalDescription,
      coverBlobSha256: originalDetail.work.coverBlobSha256,
      characterCountTarget: originalDetail.work.characterCountTarget,
      unitCountTarget: originalDetail.work.unitCountTarget,
      extraData: originalDetail.work.extraData,
      tagUids: originalDetail.tags.map((t) => t.uid),
    });
  }

  render(
    <ThemeProvider services={services}>
      <LibraryView services={services} onTitleChange={vi.fn()} />
    </ThemeProvider>,
  );

  await waitFor(() => {
    expect(screen.getByText(book.title)).toBeTruthy();
  });

  return { services, book, originalDescription };
}

describe("LibraryView upgrades", () => {
  it("hydrates and persists view modes, grid zoom, and category grouping with aligned badges", async () => {
    const { services, book } = await setupSeededLibrary();

    // Status and media type badges sit side-by-side in both Grid and List views
    const expectedStatus = (await services.getWorkDetail(book.uid)).work.trackingStatus;
    const expectedMediaType =
      book.subcategory.trim() && book.subcategory.trim().toLowerCase() !== "unknown"
        ? book.subcategory.trim()
        : book.category;
    const gridCard = screen.getByText(book.title).closest("button")!;
    const gridStatusBadge = within(gridCard).getByText(expectedStatus);
    expect(gridStatusBadge.nextElementSibling?.textContent).toBe(expectedMediaType);

    fireEvent.click(screen.getByRole("button", { name: "List view" }));
    await waitFor(() => {
      const listCard = screen.getByText(book.title).closest("button")!;
      const listStatusBadge = within(listCard).getByText(expectedStatus);
      expect(listStatusBadge.nextElementSibling?.textContent).toBe(expectedMediaType);
    });
    fireEvent.click(screen.getByRole("button", { name: "Poster view" }));
    await waitFor(async () => {
      expect((await services.getLibraryPreferences()).viewMode).toBe("poster");
      expect(screen.getByText(book.title)).toBeTruthy();
    });
    fireEvent.click(screen.getByRole("button", { name: "Grid view" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Zoom in grid" })).toBeTruthy();
    });

    // Grid Zoom controls persist new zoom level
    fireEvent.click(screen.getByRole("button", { name: "Zoom in grid" }));
    await waitFor(async () => {
      const prefs = await services.getLibraryPreferences();
      expect(prefs.gridZoom).toBe(115);
    });
    expect(screen.getByText("115%")).toBeTruthy();

    // Group by category via Sort popover persists and renders category headers
    fireEvent.click(screen.getByRole("button", { name: "Sort" }));
    fireEvent.click(screen.getByLabelText("Group by category"));
    await waitFor(async () => {
      expect(screen.getByRole("heading", { name: "Reading" })).toBeTruthy();
      expect((await services.getLibraryPreferences()).groupByCategory).toBe(true);
    });
    fireEvent.click(screen.getByRole("button", { name: "Close sort options" }));
  });

  it("nests archived and tag filters inside Filters popover, excludes reader controls, and preserves description on context actions", async () => {
    const { services, book, originalDescription } = await setupSeededLibrary();

    // Reader and EPUB import controls are strictly absent from Stats -> Media
    expect(screen.queryByRole("button", { name: "Import EPUB" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Open in Reader" })).toBeNull();

    // Quick category, status, archived & tag-category filters are nested under the Filters button popover
    const filtersBtn = screen.getByRole("button", { name: /^Filters/i });
    expect(screen.queryByRole("group", { name: "Category filters" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Status filters" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Genres filters" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Tags filters" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Custom filters" })).toBeNull();
    fireEvent.click(filtersBtn);
    expect(screen.getByRole("switch", { name: "Hide Archived" })).toBeTruthy();
    const catGroup = screen.getByRole("group", { name: "Category filters" });
    const popoverEl = catGroup.closest(".fixed") as HTMLElement | null;
    expect(popoverEl).not.toBeNull();
    expect(parseFloat(popoverEl!.style.left)).toBeGreaterThanOrEqual(12);

    const genresGroup = screen.getByRole("group", { name: "Genres filters" });
    const tagsGroup = screen.getByRole("group", { name: "Tags filters" });
    const customGroup = screen.getByRole("group", { name: "Custom filters" });
    expect(within(genresGroup).getByRole("button", { name: "Fantasy" })).toBeTruthy();
    expect(within(tagsGroup).getByRole("button", { name: "Bookworm" })).toBeTruthy();
    expect(within(customGroup).getByRole("button", { name: "Core Immersion" })).toBeTruthy();
    expect(popoverEl!.textContent).not.toMatch(/\b(genre|tag|custom):/i);

    fireEvent.click(within(catGroup).getByRole("button", { name: "Playing" }));
    await waitFor(() => {
      expect(screen.queryByText(book.title)).toBeNull();
    });
    expect(screen.getByRole("button", { name: /^Filters\s*1$/i })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Reset Filters/i }));
    await waitFor(() => {
      expect(screen.getByText(book.title)).toBeTruthy();
    });
    fireEvent.click(screen.getByRole("button", { name: "Close filter builder" }));
    expect(screen.queryByRole("group", { name: "Category filters" })).toBeNull();

    // Right-click context menu Mark Complete preserves description
    const targetCard = screen.getByText(book.title).closest("button")!;
    fireEvent.contextMenu(targetCard, { clientX: 120, clientY: 140 });
    const markCompleteItem = await screen.findByRole("menuitem", { name: "Mark Complete" });
    fireEvent.click(markCompleteItem);

    await waitFor(async () => {
      const updated = await services.getWorkDetail(book.uid);
      expect(updated.work.trackingStatus).toBe("Complete");
      expect(updated.work.description).toBe(originalDescription);
    });
  });

  it("supports WorkDetail Prev/Next navigation, Reading Speed override, Variant creation, Cover Upload, and Recent Sessions deletion", async () => {
    const services = createMockServices();
    const snap = await services.getLibrarySnapshot({ includeArchived: true });
    const readingWork = snap.works.find((w) => w.category === "Reading" && w.sessionCount > 0)!;
    const initialSessions = await services.listWorkSessions(readingWork.uid, 50);
    expect(initialSessions.length).toBeGreaterThan(0);

    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);

    render(
      <ThemeProvider services={services}>
        <LibraryView
          services={services}
          onTitleChange={vi.fn()}
          externalOpenWorkUid={readingWork.uid}
        />
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: readingWork.title })).toBeTruthy();
      expect(screen.getByText(`Recent Sessions (${initialSessions.length})`)).toBeTruthy();
    });

    // Reading Speed override modal persists extra_data["Reading speed"] via overflow menu
    fireEvent.click(screen.getByRole("button", { name: "More work actions" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Reading Speed|\d+ cph/i }));
    const speedInput = await screen.findByPlaceholderText("e.g. 18000");
    fireEvent.change(speedInput, { target: { value: "21500" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(async () => {
      const detail = await services.getWorkDetail(readingWork.uid);
      expect(detail.work.extraData["Reading speed"]).toBe("21500");
      expect(screen.getByText("Reading Speed (Custom)")).toBeTruthy();
    });

    // Local cover upload on WorkDetail
    const fileInput = document.querySelector('input[type="file"]') as HTMLInputElement;
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const file = new File([pngBytes], "custom.png", { type: "image/png" });
    Object.defineProperty(file, "arrayBuffer", {
      value: () => Promise.resolve(pngBytes.buffer),
    });
    fireEvent.change(fileInput, { target: { files: [file] } });
    await waitFor(async () => {
      const detail = await services.getWorkDetail(readingWork.uid);
      expect(detail.work.coverBlobSha256).toMatch(/^cov-/);
    });

    // Delete first session from Recent Sessions
    const deleteBtns = screen.getAllByRole("button", { name: "Delete session" });
    fireEvent.click(deleteBtns[0]);
    await waitFor(async () => {
      const remaining = await services.listWorkSessions(readingWork.uid, 50);
      expect(remaining.length).toBe(initialSessions.length - 1);
    });

    // Prev/Next jump bar switches works
    const jumpSelect = screen.getByLabelText("Jump to work") as HTMLSelectElement;
    expect(jumpSelect.options.length).toBeGreaterThan(1);
    const otherUid = Array.from(jumpSelect.options).find((o) => o.value !== readingWork.uid)!.value;
    fireEvent.change(jumpSelect, { target: { value: otherUid } });
    await waitFor(() => {
      expect(jumpSelect.value).toBe(otherUid);
    });

    // Create Variant clones work under new variant via overflow menu
    fireEvent.click(screen.getByRole("button", { name: "More work actions" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Create Variant" }));
    const variantInput = await screen.findByPlaceholderText(/Reread, Manga/i);
    fireEvent.change(variantInput, { target: { value: "Bunko Test" } });
    fireEvent.click(screen.getByRole("button", { name: "Create Variant" }));
    await waitFor(() => {
      expect(screen.getAllByText("Bunko Test").length).toBeGreaterThan(0);
    });

    confirmSpy.mockRestore();
  });

  it("portals FilterBuilder directly under document.body with fixed z-50 and handles clicks without closing or clicking through", async () => {
    const { book } = await setupSeededLibrary();

    const filtersBtn = screen.getByRole("button", { name: /^Filters/i });
    const toolbarEl = filtersBtn.closest(".backdrop-blur-md") as HTMLElement | null;
    expect(toolbarEl).not.toBeNull();
    expect(toolbarEl!.className).toContain("relative");
    expect(toolbarEl!.className).toContain("z-20");

    fireEvent.click(filtersBtn);

    const popoverEl = document.querySelector(
      "[data-filter-popover='true']",
    ) as HTMLElement | null;
    expect(popoverEl).not.toBeNull();
    expect(popoverEl!.parentElement).toBe(document.body);
    expect(popoverEl!.className).toContain("fixed");
    expect(popoverEl!.className).toContain("z-50");

    // Simulate full mouseDown + click on a filter chip inside the portaled popover
    const statusGroup = within(popoverEl!).getByRole("group", {
      name: "Status filters",
    });
    const ongoingChip = within(statusGroup).getByRole("button", {
      name: "Ongoing",
    });
    fireEvent.mouseDown(ongoingChip);
    fireEvent.click(ongoingChip);

    // Popover must remain open and NOT navigate into any underlying work card
    expect(document.querySelector("[data-filter-popover='true']")).not.toBeNull();
    expect(screen.queryByRole("heading", { level: 1 })).toBeNull();
    expect(screen.getByRole("button", { name: /^Filters\s*1$/i })).toBeTruthy();

    // Clicking outside the popover closes it
    fireEvent.mouseDown(document.body);
    await waitFor(() => {
      expect(document.querySelector("[data-filter-popover='true']")).toBeNull();
    });

    // Underlying card is still clickable after closing
    expect(screen.getByText(book.title)).toBeTruthy();
  });

  it("merges two media entries from context menu and WorkDetailView with direction swapping", async () => {
    const { services } = await setupSeededLibrary();
    const initialSnap = await services.getLibrarySnapshot({ includeArchived: true });
    const bookworm = initialSnap.works.find((w) => w.uid === "work-bookworm")!;
    const yotsuba = initialSnap.works.find((w) => w.uid === "work-yotsuba")!;
    const initialBookwormSessions = await services.listWorkSessions(bookworm.uid, 100);
    const initialYotsubaSessions = await services.listWorkSessions(yotsuba.uid, 100);

    // 1) Open MergeWorkModal via right-click context menu on Yotsuba
    const yotsubaCard = screen.getByText(yotsuba.title).closest("button")!;
    fireEvent.contextMenu(yotsubaCard, { clientX: 160, clientY: 180 });
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Merge with another work..." }),
    );

    const dialog = await screen.findByRole("dialog", {
      name: "Merge Media Entries",
    });

    // Select Bookworm from candidate list
    const searchInput = within(dialog).getByLabelText("Search media entries to merge");
    fireEvent.change(searchInput, { target: { value: bookworm.title } });
    const bookwormOption = within(dialog).getByRole("option", {
      name: new RegExp(bookworm.title),
    });
    fireEvent.click(bookwormOption);

    // Initially Keep = Yotsuba, Merge & Remove = Bookworm; swap so Keep = Bookworm, Remove = Yotsuba
    expect(
      dialog.querySelector("[data-merge-slot='keep']")?.textContent,
    ).toContain(yotsuba.title);
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Swap merge direction" }),
    );
    expect(
      dialog.querySelector("[data-merge-slot='keep']")?.textContent,
    ).toContain(bookworm.title);
    expect(
      dialog.querySelector("[data-merge-slot='remove']")?.textContent,
    ).toContain(yotsuba.title);

    // Confirm merge
    fireEvent.click(within(dialog).getByRole("button", { name: "Merge Entries" }));

    await waitFor(async () => {
      expect(screen.queryByRole("dialog", { name: "Merge Media Entries" })).toBeNull();
      expect(screen.queryByText(yotsuba.title)).toBeNull();
      expect(screen.getByText(bookworm.title)).toBeTruthy();

      const mergedDetail = await services.getWorkDetail(bookworm.uid);
      // Yotsuba had tag-sol ("Slice of Life") which should now be on Bookworm
      expect(mergedDetail.tags.some((t) => t.uid === "tag-sol")).toBe(true);
      const combinedSessions = await services.listWorkSessions(bookworm.uid, 100);
      expect(combinedSessions.length).toBe(
        initialBookwormSessions.length + initialYotsubaSessions.length,
      );
    });

    // 2) Open Bookworm detail view, merge it INTO Frieren via overflow menu + Swap direction,
    //    and confirm WorkDetailView switches to the surviving target work (Frieren).
    const frieren = initialSnap.works.find((w) => w.uid === "work-frieren")!;
    fireEvent.click(screen.getByText(bookworm.title).closest("button")!);
    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: bookworm.title })).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "More work actions" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Merge Works" }));

    const detailDialog = await screen.findByRole("dialog", {
      name: "Merge Media Entries",
    });
    const frierenOption = within(detailDialog).getByRole("option", {
      name: new RegExp(frieren.title),
    });
    fireEvent.click(frierenOption);

    // Swap so Bookworm is merged into Frieren (Frieren survives)
    fireEvent.click(
      within(detailDialog).getByRole("button", { name: "Swap merge direction" }),
    );
    fireEvent.click(
      within(detailDialog).getByRole("button", { name: "Merge Entries" }),
    );

    await waitFor(() => {
      expect(screen.getByRole("heading", { level: 1, name: frieren.title })).toBeTruthy();
    });
  });

  it("auto-defaults category from subcategory in WorkFormModal with manual override + reset, and offers one-click alignment in WorkDetailView and LibraryView", async () => {
    const { services } = await setupSeededLibrary();

    // Seeded works are aligned, so Align categories button stays hidden.
    expect(screen.queryByRole("button", { name: /^Align categories/i })).toBeNull();

    // 1) Open Add Work modal and verify auto-defaulting + manual override + Reset to default
    fireEvent.click(screen.getByRole("button", { name: "Add Work" }));
    const titleInput = screen.getByLabelText(/Title \*/i);
    const categorySelect = screen.getByLabelText("Category") as HTMLSelectElement;
    const subcategoryInput = screen.getByLabelText("Subcategory") as HTMLInputElement;

    expect(categorySelect.value).toBe("Reading");

    // Typing "Video Game" automatically updates Category to "Playing"
    fireEvent.change(subcategoryInput, { target: { value: "Video Game" } });
    expect(categorySelect.value).toBe("Playing");
    expect(screen.queryByRole("button", { name: /Reset to default/i })).toBeNull();

    // Typing "Audiobook" updates Category to "Listening"
    fireEvent.change(subcategoryInput, { target: { value: "Audiobook" } });
    expect(categorySelect.value).toBe("Listening");

    // Typing "Video Game" again updates back to "Playing"
    fireEvent.change(subcategoryInput, { target: { value: "Video Game" } });
    expect(categorySelect.value).toBe("Playing");

    // Manually overriding Category to "Watching" preserves subcategory and locks against auto-revert
    fireEvent.change(categorySelect, { target: { value: "Watching" } });
    expect(categorySelect.value).toBe("Watching");
    expect(subcategoryInput.value).toBe("Video Game");
    expect(
      screen.getByRole("button", { name: "Reset to default (Playing)" }),
    ).toBeTruthy();

    // Editing subcategory while overridden does NOT revert manual Watching choice
    fireEvent.change(subcategoryInput, { target: { value: "Visual Novel" } });
    expect(categorySelect.value).toBe("Watching");
    expect(
      screen.getByRole("button", { name: "Reset to default (Playing)" }),
    ).toBeTruthy();

    // Clicking Reset to default restores Playing and re-enables auto-defaulting
    fireEvent.click(
      screen.getByRole("button", { name: "Reset to default (Playing)" }),
    );
    expect(categorySelect.value).toBe("Playing");
    expect(screen.queryByRole("button", { name: /Reset to default/i })).toBeNull();

    // Override back to Watching for a Video Game and save it as a misclassified work
    fireEvent.change(subcategoryInput, { target: { value: "Video Game" } });
    fireEvent.change(categorySelect, { target: { value: "Watching" } });
    fireEvent.change(titleInput, { target: { value: "Persona 5 Royal" } });
    fireEvent.click(screen.getByRole("button", { name: "Create Work" }));

    await waitFor(() => {
      expect(screen.getByText("Persona 5 Royal")).toBeTruthy();
      expect(
        screen.getByRole("button", { name: "Align categories (1)" }),
      ).toBeTruthy();
    });

    // 2) Open WorkDetailView for the misclassified work -> verify Edit Work preserves override & inline Move to Playing works
    fireEvent.click(screen.getByText("Persona 5 Royal").closest("button")!);
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { level: 1, name: "Persona 5 Royal" }),
      ).toBeTruthy();
    });

    // Edit Work preserves intentional custom category and shows Reset to default (Playing)
    fireEvent.click(screen.getByRole("button", { name: "Edit Work" }));
    const editCategorySelect = screen.getByLabelText("Category") as HTMLSelectElement;
    const editSubcategoryInput = screen.getByLabelText("Subcategory") as HTMLInputElement;
    expect(editCategorySelect.value).toBe("Watching");
    expect(
      screen.getByRole("button", { name: "Reset to default (Playing)" }),
    ).toBeTruthy();
    fireEvent.change(editSubcategoryInput, { target: { value: "Video Game RPG" } });
    expect(editCategorySelect.value).toBe("Watching");
    fireEvent.click(screen.getByRole("button", { name: "Close modal" }));

    // Inline one-click Move to Playing aligns it cleanly
    const moveBtn = screen.getByRole("button", { name: "Move to Playing" });
    fireEvent.click(moveBtn);
    await waitFor(async () => {
      expect(screen.queryByRole("button", { name: "Move to Playing" })).toBeNull();
      const snap = await services.getLibrarySnapshot({ includeArchived: true });
      const updated = snap.works.find((w) => w.title === "Persona 5 Royal")!;
      expect(updated.category).toBe("Playing");
    });

    // 3) Return to Media catalog, create another misclassified work with description, and test one-click Align categories
    fireEvent.click(screen.getByRole("button", { name: "Media" }));
    fireEvent.click(screen.getByRole("button", { name: "Add Work" }));
    fireEvent.change(screen.getByLabelText(/Title \*/i), {
      target: { value: "Higurashi" },
    });
    fireEvent.change(screen.getByLabelText("Subcategory"), {
      target: { value: "Visual Novel" },
    });
    fireEvent.change(screen.getByLabelText("Category"), {
      target: { value: "Reading" },
    });
    fireEvent.change(screen.getByLabelText("Description"), {
      target: { value: "Keep VN description" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Work" }));

    const alignBtn = await screen.findByRole("button", {
      name: "Align categories (1)",
    });
    fireEvent.click(alignBtn);

    await waitFor(async () => {
      expect(screen.queryByRole("button", { name: /^Align categories/i })).toBeNull();
      const snap = await services.getLibrarySnapshot({ includeArchived: true });
      const aligned = snap.works.find((w) => w.title === "Higurashi")!;
      expect(aligned.category).toBe("Playing");
      const alignedDetail = await services.getWorkDetail(aligned.uid);
      expect(alignedDetail.work.description).toBe("Keep VN description");
    });
  });
});
