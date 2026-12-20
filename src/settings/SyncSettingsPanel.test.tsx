import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { createMockServices } from "../services/mock";
import { SyncSettingsPanel } from "./SyncSettingsPanel";

afterEach(() => {
  cleanup();
});

describe("SyncSettingsPanel Google Drive sync", () => {
  it("switches to Google Drive, signs in, toggles cover sync, runs sync, and signs out", async () => {
    const services = createMockServices();
    await services.disconnectGoogleDrive();
    await services.updateSyncConfig({
      enabled: false,
      transportKind: "disabled",
      profileId: "default",
      localFolderPath: "",
      syncCovers: true,
      autoSyncIntervalMinutes: 0,
    });

    render(<SyncSettingsPanel services={services} />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Google Drive" })).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "Google Drive" }));
    expect(screen.getByText("Not connected")).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: /Test Connection/i }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    // Sign in with Google via mock OAuth flow
    fireEvent.click(screen.getByRole("button", { name: /Sign in with Google/i }));

    await waitFor(() => {
      expect(screen.getByText("demo@gmail.com")).toBeTruthy();
      expect(screen.getByText("Connected")).toBeTruthy();
      expect(screen.getByText(/appDataFolder/i)).toBeTruthy();
    });

    // Toggle cover sync off, save, and verify Sync Now succeeds
    const coversCheckbox = screen.getByLabelText(
      /Sync cover images to Google Drive/i,
    ) as HTMLInputElement;
    expect(coversCheckbox.checked).toBe(true);
    fireEvent.click(coversCheckbox);
    expect(coversCheckbox.checked).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: /Save Sync Settings/i }));
    await waitFor(() => {
      expect(screen.getByText("Sync configuration saved.")).toBeTruthy();
    });

    const syncNow = screen.getByRole("button", { name: /Sync Now/i }) as HTMLButtonElement;
    expect(syncNow.disabled).toBe(false);
    fireEvent.click(syncNow);

    await waitFor(() => {
      expect(screen.getByText(/Sync finished:/i)).toBeTruthy();
    });

    // Sign out clears connection and disables Test Connection again
    fireEvent.click(screen.getByRole("button", { name: /Sign out/i }));
    await waitFor(() => {
      expect(screen.getByText("Not connected")).toBeTruthy();
      expect(
        (screen.getByRole("button", { name: /Test Connection/i }) as HTMLButtonElement)
          .disabled,
      ).toBe(true);
    });
  });
});
