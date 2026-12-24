import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { EpubImportModal } from "./EpubImportModal";
import { WebnovelImportPanel } from "./WebnovelImportPanel";
import { WebnovelUpdateControl } from "./WebnovelUpdateControl";

afterEach(() => {
  cleanup();
});

describe("WebnovelImportPanel & EpubImportModal integration", () => {
  it("switches to Web Novel URL tab, inspects a Hameln novel, respects the prefaces toggle, and imports a single EPUB", async () => {
    const services = createMockServices();
    const inspectSpy = vi.spyOn(services, "inspectWebnovelUrl");
    const downloadSpy = vi.spyOn(services, "downloadWebnovel");
    const onImported = vi.fn();
    const onOpenReader = vi.fn();
    const onClose = vi.fn();

    render(
      <EpubImportModal
        services={services}
        existingWorks={[]}
        mode="novel"
        onImported={onImported}
        onOpenReader={onOpenReader}
        onClose={onClose}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Web Novel URL/i }));

    const urlInput = screen.getByLabelText("Web Novel URL");
    fireEvent.change(urlInput, {
      target: { value: "https://syosetu.org/novel/432227/#" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^Inspect$/i }));

    await waitFor(() => {
      expect(inspectSpy).toHaveBeenCalledWith("https://syosetu.org/novel/432227/#");
    });

    expect(await screen.findByText(/ハーメルン作品 #432227/)).toBeTruthy();
    expect(screen.getByText(/24 chapters/i)).toBeTruthy();

    // Prefaces & afterwords toggle defaults to checked; toggle off to verify propagation.
    const notesToggle = screen.getByLabelText(
      /Include chapter prefaces & afterwords/i,
    ) as HTMLInputElement;
    expect(notesToggle.checked).toBe(true);
    fireEvent.click(notesToggle);
    expect(notesToggle.checked).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: /Download & Import/i }));

    await waitFor(() => {
      expect(downloadSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          url: "https://syosetu.org/novel/432227/",
          includeNotes: false,
          subcategory: "Web Novel",
        }),
      );
      expect(onImported).toHaveBeenCalledTimes(1);
    });

    const readBtn = await screen.findByRole("button", { name: /Read Now/i });
    fireEvent.click(readBtn);
    expect(onOpenReader).toHaveBeenCalledTimes(1);
  });

  it("supports Narou R18 URLs automatically and shows an error for unsupported sites", async () => {
    const services = createMockServices();
    render(
      <WebnovelImportPanel
        services={services}
        existingWorks={[]}
        onImported={vi.fn()}
        onOpenReader={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    const urlInput = screen.getByLabelText("Web Novel URL");
    fireEvent.change(urlInput, {
      target: { value: "https://example.com/novel/123" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^Inspect$/i }));
    expect(await screen.findByRole("alert")).toBeTruthy();

    fireEvent.change(urlInput, {
      target: { value: "https://novel18.syosetu.com/n9876cd/" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^Inspect$/i }));

    expect(await screen.findByText(/Narou \(R18\)/i)).toBeTruthy();
    expect(screen.getByText(/36 chapters/i)).toBeTruthy();
  });
});

describe("WebnovelUpdateControl", () => {
  it("checks for new chapters and downloads updates in place", async () => {
    const services = createMockServices();
    const imported = await services.downloadWebnovel({
      url: "https://syosetu.org/novel/432227/",
      includeNotes: true,
    });
    const checkSpy = vi.spyOn(services, "checkWebnovelUpdates");
    const updateSpy = vi.spyOn(services, "updateWebnovel");
    const onUpdated = vi.fn();

    render(
      <WebnovelUpdateControl
        services={services}
        workUid={imported.workUid}
        provider="hameln"
        url="https://syosetu.org/novel/432227/"
        chaptersCount={imported.totalChapters}
        onUpdated={onUpdated}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Check for New Chapters/i }));

    await waitFor(() => {
      expect(checkSpy).toHaveBeenCalledWith(imported.workUid);
    });
    expect(await screen.findByText(/\+3 new chapters available/i)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Download \+3/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith(
        expect.objectContaining({ workUid: imported.workUid }),
      );
      expect(onUpdated).toHaveBeenCalledTimes(1);
    });
    expect(await screen.findByText(/Updated \(\+3, 27 total\)/i)).toBeTruthy();
  });
});
