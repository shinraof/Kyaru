import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { SyncSettingsPanel } from "./SyncSettingsPanel";

afterEach(() => {
  cleanup();
});

async function resetMockSync(services: ReturnType<typeof createMockServices>) {
  await services.disconnectGoogleDrive();
  await services.updateSyncConfig({
    enabled: false,
    transportKind: "disabled",
    profileId: "default",
    localFolderPath: "",
    syncCovers: true,
    syncMediaPolicy: "auto_novels_ondemand_manga",
    syncPreferences: true,
    syncMediaServers: false,
    syncJimaku: false,
    autoSyncIntervalMinutes: 0,
  });
}

describe("SyncSettingsPanel", () => {
  it("auto-saves provider switches, connects Google Drive with automatic initial sync, auto-saves What to Sync options, and disconnects cleanly", async () => {
    const services = createMockServices();
    await resetMockSync(services);
    const updateSpy = vi.spyOn(services, "updateSyncConfig");
    const runSyncSpy = vi.spyOn(services, "runSync");

    render(<SyncSettingsPanel services={services} />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Google Drive" })).toBeTruthy();
    });

    // No manual Save button or conflict queue
    expect(screen.queryByRole("button", { name: /^Save$/i })).toBeNull();
    expect(screen.queryByText(/conflict/i)).toBeNull();

    // Advanced & Recovery details starts collapsed
    const advDetails = screen.getByTestId(
      "sync-advanced-details",
    ) as HTMLDetailsElement;
    expect(advDetails.open).toBe(false);

    // Switch provider to Google Drive -> auto-saves immediately
    fireEvent.click(screen.getByRole("button", { name: "Google Drive" }));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          transportKind: "google_drive",
          enabled: true,
        }),
      );
    });
    expect(screen.getByText(/Kyaru Sync/i)).toBeTruthy();

    // One-click Connect Google Drive -> signs in AND automatically runs initial sync
    fireEvent.click(screen.getByRole("button", { name: /Connect Google Drive/i }));

    await waitFor(() => {
      expect(screen.getByText(/Connected as/i)).toBeTruthy();
      expect(screen.getByText("demo@gmail.com")).toBeTruthy();
      expect(runSyncSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/Connected & synced:/i)).toBeTruthy();
    });

    // Books & Manga Files media policy defaults to auto_novels_ondemand_manga and auto-saves on change
    const defaultPolicyRadio = screen.getByLabelText(
      /Auto-Download Novels · On-Demand Manga/i,
    ) as HTMLInputElement;
    const autoAllRadio = screen.getByLabelText(
      /Auto-Download All Books & Manga/i,
    ) as HTMLInputElement;
    expect(defaultPolicyRadio.checked).toBe(true);

    fireEvent.click(autoAllRadio);
    await waitFor(() => {
      expect(updateSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          syncMediaPolicy: "auto_all",
        }),
      );
    });

    // Preferences & Settings, Cover Images, and opt-in Media Servers / Jimaku toggles auto-save immediately
    const prefsCheckbox = screen.getByLabelText(
      /Preferences & Settings/i,
    ) as HTMLInputElement;
    const coversCheckbox = screen.getByLabelText(
      /Cover Images/i,
    ) as HTMLInputElement;
    const mediaServersCheckbox = screen.getByLabelText(
      /Media Servers \(Jellyfin \/ Plex\)/i,
    ) as HTMLInputElement;
    const jimakuCheckbox = screen.getByLabelText(
      /Jimaku API Key/i,
    ) as HTMLInputElement;

    expect(prefsCheckbox.checked).toBe(true);
    expect(coversCheckbox.checked).toBe(true);
    expect(mediaServersCheckbox.checked).toBe(false);
    expect(jimakuCheckbox.checked).toBe(false);

    fireEvent.click(prefsCheckbox);
    fireEvent.click(coversCheckbox);
    fireEvent.click(mediaServersCheckbox);
    fireEvent.click(jimakuCheckbox);

    await waitFor(() => {
      expect(updateSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          syncMediaPolicy: "auto_all",
          syncPreferences: false,
          syncCovers: false,
          syncMediaServers: true,
          syncJimaku: true,
        }),
      );
    });

    // Sync Now is never blocked by an unsaved form
    const syncNow = screen.getByRole("button", { name: /Sync Now/i }) as HTMLButtonElement;
    expect(syncNow.disabled).toBe(false);
    fireEvent.click(syncNow);
    await waitFor(() => {
      expect(runSyncSpy).toHaveBeenCalledTimes(2);
      expect(screen.getByText(/Sync finished:/i)).toBeTruthy();
    });

    // Disconnect returns to Connect Google Drive state
    fireEvent.click(screen.getByRole("button", { name: /Disconnect/i }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Connect Google Drive/i })).toBeTruthy();
    });
  });

  it("supports Shared Folder browsing, auto-save on folder pick, and Test Connection", async () => {
    const services = createMockServices();
    await resetMockSync(services);
    const pickSpy = vi
      .spyOn(services, "pickLocalFolder")
      .mockResolvedValue("/mnt/syncthing/kyaru");
    const updateSpy = vi.spyOn(services, "updateSyncConfig");
    const testSpy = vi.spyOn(services, "testSyncConnection");

    render(<SyncSettingsPanel services={services} />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Shared Folder" })).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "Shared Folder" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Choose Folder/i })).toBeTruthy();
    });

    // Desktop never shows a manual text input for the sync folder path
    expect(
      screen.queryByPlaceholderText("/path/to/syncthing/kyaru-sync"),
    ).toBeNull();
    expect(screen.getByText("No sync folder selected")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Choose Folder/i }));
    await waitFor(() => {
      expect(pickSpy).toHaveBeenCalledWith("Select Sync Folder");
      expect(updateSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          transportKind: "local_folder",
          enabled: true,
          localFolderPath: "/mnt/syncthing/kyaru",
        }),
      );
    });
    expect(screen.getByText("/mnt/syncthing/kyaru")).toBeTruthy();

    const testBtn = screen.getByRole("button", { name: /Test Connection/i }) as HTMLButtonElement;
    expect(testBtn.disabled).toBe(false);
    fireEvent.click(testBtn);
    await waitFor(() => {
      expect(testSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/Connected cleanly/i)).toBeTruthy();
    });
  });

  it("exposes interval, profile, custom OAuth override with tabular-nums project ID, Hoshi panel, and confirmed recovery inside Advanced & Recovery", async () => {
    const services = createMockServices();
    await resetMockSync(services);
    await services.startGoogleDriveAuth();
    await services.updateSyncConfig({
      enabled: true,
      transportKind: "google_drive",
      profileId: "default",
      localFolderPath: "",
      syncCovers: true,
      syncMediaPolicy: "auto_novels_ondemand_manga",
      syncPreferences: true,
      syncMediaServers: false,
      syncJimaku: false,
      autoSyncIntervalMinutes: 0,
    });
    const updateSpy = vi.spyOn(services, "updateSyncConfig");
    const oauthSpy = vi.spyOn(services, "updateGoogleDriveOAuthConfig");
    const replaceSpy = vi.spyOn(services, "replaceLocalFromRemote");
    const publishSpy = vi.spyOn(services, "forcePublishLocal");

    render(<SyncSettingsPanel services={services} />);

    const advDetails = (await screen.findByTestId(
      "sync-advanced-details",
    )) as HTMLDetailsElement;
    expect(advDetails.open).toBe(false);
    fireEvent.click(screen.getByText(/Advanced & Recovery/i));

    // OAuth project ID displayed with tabular-nums
    const oauthMeta = screen.getByText(/OAuth Project:\s*123456789012/i);
    expect(oauthMeta.className).toContain("tabular-nums");

    // Auto-save background interval on blur
    const intervalInput = screen.getByLabelText(
      /Background Sync Interval/i,
    ) as HTMLInputElement;
    fireEvent.change(intervalInput, { target: { value: "30" } });
    fireEvent.blur(intervalInput);
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith(
        expect.objectContaining({ autoSyncIntervalMinutes: 30 }),
      );
    });

    // Save custom OAuth Client ID override
    const clientIdInput = screen.getByLabelText(/OAuth Client ID/i) as HTMLInputElement;
    fireEvent.change(clientIdInput, {
      target: { value: "987654321098-custom.apps.googleusercontent.com" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Save OAuth Override/i }));
    await waitFor(() => {
      expect(oauthSpy).toHaveBeenCalledWith({
        clientId: "987654321098-custom.apps.googleusercontent.com",
        clientSecret: null,
      });
      expect(screen.getByText(/OAuth Project:\s*987654321098/i)).toBeTruthy();
    });

    // Hoshi-Reader-Android compatibility panel is mounted inside Advanced & Recovery
    expect(screen.getByText(/Hoshi-Reader-Android Compatibility/i)).toBeTruthy();

    // Recovery confirmation for Replace Device from Cloud
    fireEvent.click(screen.getByRole("button", { name: /Replace Device from Cloud/i }));
    expect(screen.getByText(/emergency ZIP backup will be created first/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Confirm Replace Device/i }));
    await waitFor(() => {
      expect(replaceSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/Replaced device from cloud:/i)).toBeTruthy();
    });

    // Recovery confirmation for Overwrite Cloud with Device
    fireEvent.click(screen.getByRole("button", { name: /Overwrite Cloud with Device/i }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm Overwrite Cloud/i }));
    await waitFor(() => {
      expect(publishSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/Overwrote cloud with device:/i)).toBeTruthy();
    });
  });

  it("shows pulled works, sessions, and media counts in the post-sync notice instead of 'up to date'", async () => {
    const services = createMockServices();
    await resetMockSync(services);
    await services.startGoogleDriveAuth();
    await services.updateSyncConfig({
      enabled: true,
      transportKind: "google_drive",
      profileId: "default",
      localFolderPath: "",
      syncCovers: true,
      syncMediaPolicy: "auto_novels_ondemand_manga",
      syncPreferences: true,
      syncMediaServers: false,
      syncJimaku: false,
      autoSyncIntervalMinutes: 0,
    });
    const status = await services.getSyncStatus();
    vi.spyOn(services, "runSync").mockResolvedValue({
      status,
      pushedGeneration: null,
      pulledChunks: 0,
      pushedChunks: 0,
      invalidatedDates: [],
      localChanged: true,
      pulledWorks: 3,
      pulledSessions: 12,
      downloadedMediaBlobs: 2,
    });

    render(<SyncSettingsPanel services={services} />);

    const syncNow = (await screen.findByRole("button", {
      name: /Sync Now/i,
    })) as HTMLButtonElement;
    expect(syncNow.disabled).toBe(false);
    fireEvent.click(syncNow);

    await waitFor(() => {
      expect(
        screen.getByText(
          /Sync finished: pulled 3 works, pulled 12 sessions, downloaded 2 files\./i,
        ),
      ).toBeTruthy();
    });
    expect(screen.queryByText(/Sync finished: up to date\./i)).toBeNull();
  });
});
