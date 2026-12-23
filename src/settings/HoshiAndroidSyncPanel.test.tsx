import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { HoshiAndroidSyncPanel } from "./HoshiAndroidSyncPanel";

afterEach(() => {
  cleanup();
});

describe("HoshiAndroidSyncPanel", () => {
  it("previews and syncs Hoshi progress via Google Drive, local folder, and backup archive", async () => {
    const services = createMockServices();
    const previewSpy = vi.spyOn(services, "previewHoshiAndroidSync");
    const runSpy = vi.spyOn(services, "runHoshiAndroidSync");
    const importSpy = vi.spyOn(services, "importHoshiAndroidArchive");
    const exportSpy = vi.spyOn(services, "exportHoshiAndroidArchive");
    const onDataChanged = vi.fn();

    const gdriveStatus = {
      connected: true,
      accountEmail: "demo@gmail.com",
      accountName: "Kyaru Demo",
      tokenExpiresAtMs: Date.now() + 3_600_000,
      oauthConfigured: true,
      credentialSource: "env" as const,
      customClientId: "",
      hasCustomClientSecret: false,
      hoshiDriveScopeGranted: true,
      authFlowState: "succeeded" as const,
      authFlowError: null,
    };

    render(
      <HoshiAndroidSyncPanel
        services={services}
        googleDriveStatus={gdriveStatus}
        onDataChanged={onDataChanged}
      />,
    );

    expect(await screen.findByText("Drive linked for Hoshi")).toBeTruthy();

    // Preview & sync Google Drive
    fireEvent.click(screen.getByRole("button", { name: /Preview Hoshi Sync/i }));
    await waitFor(() => {
      expect(previewSpy).toHaveBeenCalledWith(
        expect.objectContaining({ targetKind: "google_drive" }),
      );
    });
    expect(await screen.findByText(/Dry-run Preview/)).toBeTruthy();
    expect(screen.getByText(/Ascendance of a Bookworm Vol\. 1/i)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Sync Hoshi Progress/i }));
    await waitFor(() => {
      expect(runSpy).toHaveBeenCalledWith(
        expect.objectContaining({ targetKind: "google_drive" }),
      );
      expect(onDataChanged).toHaveBeenCalledTimes(1);
    });

    // Switch to Local / Syncthing Folder
    fireEvent.click(
      screen.getByRole("button", { name: /Local \/ Syncthing Folder/i }),
    );
    fireEvent.change(
      screen.getByPlaceholderText("/home/user/Sync/Hoshi Reader"),
      { target: { value: "/home/user/Sync/Hoshi Reader" } },
    );
    fireEvent.click(screen.getByRole("button", { name: /Save Hoshi Adapter/i }));
    expect(
      await screen.findByText(/Hoshi-Reader-Android adapter settings saved/i),
    ).toBeTruthy();

    // Switch to Backup Archive (.hoshi / .zip)
    fireEvent.click(
      screen.getByRole("button", { name: /Backup Archive \(\.hoshi \/ \.zip\)/i }),
    );
    const fileInput = screen.getByLabelText("Choose Hoshi backup archive");
    const rawBytes = new TextEncoder().encode("PK\x05\x06");
    const mockFile = new File([rawBytes], "books.hoshi", {
      type: "application/zip",
    });
    Object.defineProperty(mockFile, "arrayBuffer", {
      value: async () => rawBytes.buffer,
    });
    fireEvent.change(fileInput, { target: { files: [mockFile] } });
    expect(await screen.findByText(/Ready:/i)).toBeTruthy();

    fireEvent.click(
      screen.getByRole("button", { name: /Import Backup Progress/i }),
    );
    await waitFor(() => {
      expect(importSpy).toHaveBeenCalledWith(
        expect.objectContaining({ fileName: "books.hoshi", dryRun: false }),
      );
    });

    // Export Kyaru EPUB progress ZIP
    const origCreateObjectUrl = URL.createObjectURL;
    const origRevokeObjectUrl = URL.revokeObjectURL;
    URL.createObjectURL = vi.fn().mockReturnValue("blob:mock");
    URL.revokeObjectURL = vi.fn();
    try {
      fireEvent.click(
        screen.getByRole("button", { name: /Export Kyaru EPUB Progress/i }),
      );
      await waitFor(() => {
        expect(exportSpy).toHaveBeenCalledTimes(1);
      });
      expect(
        await screen.findByText(/Exported 1 EPUB progress record\(s\)/i),
      ).toBeTruthy();
    } finally {
      URL.createObjectURL = origCreateObjectUrl;
      URL.revokeObjectURL = origRevokeObjectUrl;
    }
  });
});
