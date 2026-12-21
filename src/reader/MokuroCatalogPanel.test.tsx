import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { EpubImportModal } from "./EpubImportModal";

afterEach(() => {
  cleanup();
});

describe("Mokuro Catalog importer inside Import Manga", () => {
  it("switches to Mokuro Catalog, filters series, selects a volume, and imports it", async () => {
    const services = createMockServices();
    const snap = await services.getLibrarySnapshot();
    const onImported = vi.fn();

    render(
      <EpubImportModal
        services={services}
        existingWorks={snap.works}
        mode="manga"
        onImported={onImported}
        onClose={() => {}}
      />,
    );

    // Switch to Mokuro Catalog tab
    fireEvent.click(screen.getByRole("button", { name: /Mokuro Catalog/i }));

    // Catalog loads seeded series
    expect(await screen.findByText("葬送のフリーレン")).toBeTruthy();

    // Filter by English / Romaji query
    const searchInput = screen.getByPlaceholderText(/Search Mokuro catalog/i);
    fireEvent.change(searchInput, { target: { value: "Frieren" } });
    expect(screen.getByText("葬送のフリーレン")).toBeTruthy();
    expect(screen.queryByText("ぼっち・ざ・ろっく!")).toBeNull();

    // Click series to open volume picker
    fireEvent.click(screen.getByText("葬送のフリーレン"));
    expect(await screen.findByText("Sousou no Frieren 01")).toBeTruthy();

    // Select volume 1 and import
    const vol1Checkbox = screen.getByLabelText(/Sousou no Frieren 01/i);
    fireEvent.click(vol1Checkbox);
    fireEvent.click(
      screen.getByRole("button", { name: /Download & Import \(1\)/i }),
    );

    await waitFor(() => {
      expect(onImported).toHaveBeenCalledTimes(1);
    });
    expect(await screen.findByText("Imported")).toBeTruthy();
  });

  it("resolves a pasted direct .cbz URL and imports it", async () => {
    const services = createMockServices();
    const snap = await services.getLibrarySnapshot();
    const onImported = vi.fn();

    render(
      <EpubImportModal
        services={services}
        existingWorks={snap.works}
        mode="manga"
        onImported={onImported}
        onClose={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Mokuro Catalog/i }));
    await screen.findByText("葬送のフリーレン");

    const urlInput = screen.getByPlaceholderText(/mokuro\.moe\/catalog#Series/i);
    fireEvent.change(urlInput, {
      target: {
        value:
          "https://reader.mokuro.app/#/upload?cbz=https%3A%2F%2Fmokuro.moe%2Fmokuro-reader%2FYotsuba%2FYotsuba%252002.cbz",
      },
    });
    fireEvent.click(screen.getByRole("button", { name: /Open URL/i }));

    expect(await screen.findByText("Direct Volume URL Ready")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Download & Import/i }));

    await waitFor(() => {
      expect(onImported).toHaveBeenCalledTimes(1);
    });
  });

  it("filters catalog series by multi-select genre tag pills", async () => {
    const services = createMockServices();
    const snap = await services.getLibrarySnapshot();

    render(
      <EpubImportModal
        services={services}
        existingWorks={snap.works}
        mode="manga"
        onImported={() => {}}
        onClose={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Mokuro Catalog/i }));
    await screen.findByText("葬送のフリーレン");

    // Click Comedy pill -> keeps Yotsubato & Bocchi, hides Frieren
    fireEvent.click(screen.getByRole("button", { name: /Comedy/i }));
    expect(screen.getByText("よつばと!")).toBeTruthy();
    expect(screen.getByText("ぼっち・ざ・ろっく!")).toBeTruthy();
    expect(screen.queryByText("葬送のフリーレン")).toBeNull();

    // Add Music pill -> narrows to Bocchi only (AND filter)
    fireEvent.click(screen.getByRole("button", { name: /Music/i }));
    expect(screen.getByText("ぼっち・ざ・ろっく!")).toBeTruthy();
    expect(screen.queryByText("よつばと!")).toBeNull();

    // Clear tags restores all series
    fireEvent.click(screen.getByRole("button", { name: /Clear tags/i }));
    expect(screen.getByText("葬送のフリーレン")).toBeTruthy();
  });
});
