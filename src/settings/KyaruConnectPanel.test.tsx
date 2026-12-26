import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import type { ConnectStatus, PendingPairingRequest } from "../services/types";
import { KyaruConnectPanel } from "./KyaruConnectPanel";

afterEach(() => {
  cleanup();
});

describe("KyaruConnectPanel", () => {
  it("switches into Host mode, generates a QR pairing ticket with countdown, approves incoming requests, revokes clients, and regenerates TLS cert", async () => {
    const services = createMockServices();
    const pendingReq: PendingPairingRequest = {
      requestId: "req-remote-1",
      clientDeviceId: "dev-android-1",
      clientDeviceName: "Pixel 9",
      clientPlatform: "android",
      remoteIp: "100.64.0.22",
      isLan: false,
      requiresPin: true,
      pinCode: null,
      status: "pending",
      createdAtMs: Date.now(),
      expiresAtMs: Date.now() + 300_000,
    };

    const baseGetStatus = services.getConnectStatus.bind(services);
    const baseUpdateConfig = services.updateConnectConfig.bind(services);
    let currentPending: PendingPairingRequest[] = [pendingReq];
    let currentPaired = [
      {
        deviceId: "dev-laptop-1",
        deviceName: "ThinkPad X1",
        platform: "linux",
        pairedAtMs: Date.now() - 86_400_000,
        lastSeenAtMs: Date.now() - 60_000,
        lastIp: "192.168.1.55",
      },
    ];

    vi.spyOn(services, "getConnectStatus").mockImplementation(async () => {
      const base: ConnectStatus = await baseGetStatus();
      return {
        ...base,
        pendingPairingRequests: currentPending,
        pairedClients: currentPaired,
      };
    });
    const updateSpy = vi
      .spyOn(services, "updateConnectConfig")
      .mockImplementation(async (patch) => {
        const base = await baseUpdateConfig(patch);
        return {
          ...base,
          pendingPairingRequests: currentPending,
          pairedClients: currentPaired,
        };
      });
    vi.spyOn(services, "respondConnectPairingRequest").mockImplementation(
      async ({ requestId, approve }) => {
        const updated: PendingPairingRequest = {
          ...pendingReq,
          requestId,
          status: approve ? "pin_required" : "denied",
          pinCode: approve ? "654321" : null,
        };
        currentPending = approve ? [updated] : [];
        return updated;
      },
    );
    vi.spyOn(services, "revokeConnectClient").mockImplementation(
      async (deviceId) => {
        currentPaired = currentPaired.filter((c) => c.deviceId !== deviceId);
        const base = await baseGetStatus();
        return {
          ...base,
          pendingPairingRequests: currentPending,
          pairedClients: currentPaired,
        };
      },
    );
    const regenSpy = vi.spyOn(services, "regenerateConnectHostCert");

    render(<KyaruConnectPanel services={services} />);

    // Initially Off
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Host This Device" })).toBeTruthy();
    });

    // Switch to Host mode (auto-saves immediately)
    fireEvent.click(screen.getByRole("button", { name: "Host This Device" }));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ role: "host" });
      expect(screen.getByText(/TLS SHA-256 Fingerprint/i)).toBeTruthy();
      expect(screen.getByText(/ffmpeg ready/i)).toBeTruthy();
    });

    // Show Pairing QR Code renders crisp SVG and live countdown
    fireEvent.click(screen.getByRole("button", { name: /Show Pairing QR Code/i }));
    await waitFor(() => {
      expect(
        screen.getByRole("img", { name: /Pairing QR code/i }),
      ).toBeTruthy();
      expect(screen.getByText(/Expires in \d{2}:\d{2}/i)).toBeTruthy();
      expect(
        screen.getByRole("button", { name: /Copy Pairing Link/i }),
      ).toBeTruthy();
    });

    // Approve incoming remote request -> displays 6-digit PIN
    expect(screen.getByText("Pixel 9")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    await waitFor(() => {
      expect(screen.getByText("654321")).toBeTruthy();
    });

    // Revoke paired device
    expect(screen.getByText("ThinkPad X1")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Revoke/i }));
    await waitFor(() => {
      expect(screen.queryByText("ThinkPad X1")).toBeNull();
    });

    // Expand Advanced and regenerate TLS certificate with confirmation
    fireEvent.click(screen.getByText("Advanced"));
    fireEvent.click(
      screen.getByRole("button", { name: /Regenerate TLS Certificate/i }),
    );
    fireEvent.click(screen.getByRole("button", { name: /Yes, Regenerate/i }));
    await waitFor(() => {
      expect(regenSpy).toHaveBeenCalledTimes(1);
    });
  });

  it("switches into Client mode, pairs via URI and PIN with cert-changed warning, syncs, and saves media/dictionary/quality preferences", async () => {
    const services = createMockServices();
    const updateSpy = vi.spyOn(services, "updateConnectConfig");
    const syncSpy = vi.spyOn(services, "runConnectSyncNow");
    vi.spyOn(services, "requestConnectPairing").mockResolvedValue({
      requestId: "req-pin-42",
      hostId: "host-remote-42",
      hostName: "Remote PC",
      certFingerprint: "ff".repeat(32),
      certChanged: true,
      status: "pin_required",
      requiresPin: true,
      host: null,
    });
    const completePinSpy = vi
      .spyOn(services, "completeConnectPinPairing")
      .mockImplementation(async () => {
        const paired = await services.pairConnectWithUri({
          pairingUri:
            "kyaru://pair?v=1&h=host-remote-42&n=Remote%20PC&fp=ffffffff&k=t.s&a=https%3A%2F%2F100.64.0.99%3A19640",
        });
        return paired;
      });

    render(<KyaruConnectPanel services={services} />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Connect to Host" })).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "Connect to Host" }));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ role: "client" });
      expect(screen.getByText("Discovered on LAN")).toBeTruthy();
      expect(screen.getByText("Meiya Desktop")).toBeTruthy();
    });

    // Enter manual Tailscale URL -> triggers certChanged warning + 6-digit PIN form
    const urlInput = screen.getByLabelText(/Manual Host URL/i);
    fireEvent.change(urlInput, {
      target: { value: "https://100.64.0.99:19640" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));

    await waitFor(() => {
      expect(screen.getByText(/Certificate Changed/i)).toBeTruthy();
      expect(screen.getByLabelText(/Enter the 6-digit PIN/i)).toBeTruthy();
    });

    fireEvent.change(screen.getByLabelText(/Enter the 6-digit PIN/i), {
      target: { value: "482910" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Verify PIN/i }));

    await waitFor(() => {
      expect(completePinSpy).toHaveBeenCalledWith({
        hostUrl: "https://100.64.0.99:19640",
        requestId: "req-pin-42",
        pin: "482910",
      });
      expect(screen.getByText(/Active Host · Remote PC/i)).toBeTruthy();
    });

    // Sync Now triggers runConnectSyncNow("manual")
    fireEvent.click(screen.getByRole("button", { name: /Sync Now/i }));
    await waitFor(() => {
      expect(syncSpy).toHaveBeenCalledWith("manual");
      expect(screen.getByText(/Synced with Host/i)).toBeTruthy();
    });

    // Dictionary mode & video quality auto-save
    fireEvent.click(screen.getByRole("button", { name: "Prefer Host" }));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ dictionaryMode: "prefer_host" });
    });

    fireEvent.click(screen.getByRole("button", { name: "720p" }));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ videoQuality: "720p" });
    });
  });
});
