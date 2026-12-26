import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { SyncSettingsPanel } from "./SyncSettingsPanel";

afterEach(() => {
  cleanup();
});

describe("SyncSettingsPanel Google Drive sync", () => {
  it("switches to Google Drive, signs in, toggles sync scope options, displays OAuth project ID, runs sync, and signs out", async () => {
    const services = createMockServices();
    await services.disconnectGoogleDrive();
    await services.updateSyncConfig({
      enabled: false,
      transportKind: "disabled",
      profileId: "default",
      localFolderPath: "",
      syncCovers: true,
      syncMediaServers: false,
      syncJimaku: false,
      autoSyncIntervalMinutes: 0,
    });
    const updateSpy = vi.spyOn(services, "updateSyncConfig");

    render(<SyncSettingsPanel services={services} />);

    await waitFor(() => {
      expect(screen.getAllByRole("button", { name: "Google Drive" }).length).toBeGreaterThan(0);
    });

    // Hoshi Reader compatibility section is collapsed by default
    const hoshiDetails = screen.getByTestId(
      "hoshi-compatibility-details",
    ) as HTMLDetailsElement;
    expect(hoshiDetails.open).toBe(false);
    expect(
      screen.getByText(
        /Hoshi Reader App Compatibility \(External App Progress Only\)/i,
      ),
    ).toBeTruthy();

    fireEvent.click(screen.getAllByRole("button", { name: "Google Drive" })[0]);
    expect(screen.getByText("Not connected")).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: /^Test$/i }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    // Displays OAuth Project ID and appDataFolder note
    expect(screen.getByText(/OAuth Project: 123456789012/i)).toBeTruthy();
    expect(screen.getByText(/appDataFolder/i)).toBeTruthy();

    // Sign in with Google via mock OAuth flow
    fireEvent.click(screen.getByRole("button", { name: /Sign in with Google/i }));

    await waitFor(() => {
      expect(screen.getByText("demo@gmail.com")).toBeTruthy();
      expect(screen.getByText("Connected")).toBeTruthy();
      expect(screen.getByText("Private")).toBeTruthy();
    });

    // Toggle cover sync off and opt-in Media Servers + Jimaku toggles on
    const coversCheckbox = screen.getByLabelText(
      /Sync cover images/i,
    ) as HTMLInputElement;
    const mediaServersCheckbox = screen.getByLabelText(
      /Sync Jellyfin \/ Plex media servers/i,
    ) as HTMLInputElement;
    const jimakuCheckbox = screen.getByLabelText(
      /Sync Jimaku API key/i,
    ) as HTMLInputElement;

    expect(coversCheckbox.checked).toBe(true);
    expect(mediaServersCheckbox.checked).toBe(false);
    expect(jimakuCheckbox.checked).toBe(false);

    fireEvent.click(coversCheckbox);
    fireEvent.click(mediaServersCheckbox);
    fireEvent.click(jimakuCheckbox);

    expect(coversCheckbox.checked).toBe(false);
    expect(mediaServersCheckbox.checked).toBe(true);
    expect(jimakuCheckbox.checked).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: /^Save$/i }));
    await waitFor(() => {
      expect(screen.getByText("Sync settings saved.")).toBeTruthy();
    });
    expect(updateSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({
        syncCovers: false,
        syncMediaServers: true,
        syncJimaku: true,
      }),
    );

    const syncNow = screen.getByRole("button", { name: /Sync Now/i }) as HTMLButtonElement;
    expect(syncNow.disabled).toBe(false);
    fireEvent.click(syncNow);

    await waitFor(() => {
      expect(screen.getByText(/Sync finished:/i)).toBeTruthy();
    });

    // Sign out clears connection and disables Test again
    fireEvent.click(screen.getByRole("button", { name: /Sign out/i }));
    await waitFor(() => {
      expect(screen.getByText("Not connected")).toBeTruthy();
      expect(
        (screen.getByRole("button", { name: /^Test$/i }) as HTMLButtonElement)
          .disabled,
      ).toBe(true);
    });
  });

  it("shows pulled works and sessions in the post-sync notice instead of 'up to date'", async () => {
    const services = createMockServices();
    await services.startGoogleDriveAuth();
    await services.updateSyncConfig({
      enabled: true,
      transportKind: "google_drive",
      profileId: "default",
      localFolderPath: "",
      syncCovers: true,
      syncMediaServers: false,
      syncJimaku: false,
      autoSyncIntervalMinutes: 0,
    });
    const status = await services.getSyncStatus();
    vi.spyOn(services, "runSync").mockResolvedValue({
      status,
      conflicts: [],
      pushedGeneration: null,
      pulledChunks: 0,
      pushedChunks: 0,
      invalidatedDates: [],
      localChanged: true,
      pulledWorks: 3,
      pulledSessions: 12,
    });

    render(<SyncSettingsPanel services={services} />);

    const syncNow = (await screen.findByRole("button", {
      name: /Sync Now/i,
    })) as HTMLButtonElement;
    expect(syncNow.disabled).toBe(false);
    fireEvent.click(syncNow);

    await waitFor(() => {
      expect(
        screen.getByText(/Sync finished: pulled 3 works, pulled 12 sessions\./i),
      ).toBeTruthy();
    });
    expect(screen.queryByText(/Sync finished: up to date\./i)).toBeNull();
  });
});
