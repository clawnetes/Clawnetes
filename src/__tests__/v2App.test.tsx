import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { invokeMock, openExternalMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  openExternalMock: vi.fn(),
}));

vi.mock("../lib/tauri", () => ({
  invoke: invokeMock,
  openExternal: openExternalMock,
  openDialog: vi.fn().mockResolvedValue(null),
}));

import App from "../App";
import { BUNDLED_MODEL_MANIFEST } from "../core/modelManifest";

function mockInspectResult(platform: "openclaw" | "hermes" | "nod", serviceStatus: "not_installed" | "stopped" | "running") {
  const port = platform === "nod" ? 4310 : platform === "hermes" ? 8642 : 18789;
  return {
    platform,
    target: "local",
    serviceStatus,
    installed: serviceStatus !== "not_installed",
    version: serviceStatus === "not_installed" ? "Not installed" : platform === "nod" ? "v0.11.1" : "v1.0.7",
    prereqs: [
      { id: "runtime", label: "Runtime", ok: true, severity: "required", detail: "Ready", fixAction: null },
    ],
    readyToInstall: true,
    config: serviceStatus === "not_installed" ? null : { provider: "google", model: "google/gemini-3.1-pro-preview", gateway_port: port },
    dashboardUrl: serviceStatus === "not_installed" ? null : `http://127.0.0.1:${port}`,
    tunnelActive: false,
    statusDetail: serviceStatus === "stopped" ? `${platform === "nod" ? "n8n Nod" : platform === "hermes" ? "Hermes Agent" : "OpenClaw"} is not listening on port ${port}.` : null,
    inspectDurationMs: 14,
  };
}

describe("Clawnetes V2 App Integration & Platform Accuracy Invariants", () => {
  beforeEach(() => {
    localStorage.clear();
    invokeMock.mockReset();
    openExternalMock.mockReset();
    vi.restoreAllMocks();
  });

  it("shows platform-accurate 'n8n Nod is stopped' recovery card with zero OpenClaw leaks and starts service on click", async () => {
    let nodRunning = false;
    invokeMock.mockImplementation((cmd: string, args?: any) => {
      if (cmd === "get_model_manifest") {
        return Promise.resolve({ manifest: BUNDLED_MODEL_MANIFEST, source: "bundled", refreshed: false, remoteUrl: "" });
      }
      if (cmd === "env_inspect") {
        if (args?.platform === "nod") {
          return Promise.resolve(mockInspectResult("nod", nodRunning ? "running" : "stopped"));
        }
        return Promise.resolve(mockInspectResult(args?.platform || "openclaw", "not_installed"));
      }
      if (cmd === "env_service" && args?.platform === "nod" && args?.action === "start") {
        nodRunning = true;
        return Promise.resolve("n8n Nod stack started");
      }
      if (cmd === "resolve_dashboard_launch_url" && args?.platform === "nod") {
        return Promise.resolve("http://127.0.0.1:4310/#access=tok");
      }
      if (cmd === "prepare_platform_chat_bootstrap" && args?.platform === "nod") {
        return Promise.resolve({
          wsUrl: "",
          authToken: "tok",
          targetEnvironment: "local",
          gatewayPort: 4310,
          tunnelActive: false,
          openClawVersion: "v0.11.1",
          platform: "nod",
          chatTransport: "nod-api",
          apiBaseUrl: "http://127.0.0.1:4310",
          apiKey: "tok",
          supportsRuns: false,
          supportsAgentDiscovery: true,
        });
      }
      return Promise.resolve(null);
    });

    vi.stubGlobal(
      "fetch",
      vi.fn().mockImplementation((url: string) => {
        if (url.endsWith("/api/health")) return Promise.resolve(new Response(JSON.stringify({ ok: true }), { status: 200 }));
        if (url.endsWith("/api/state")) return Promise.resolve(new Response(JSON.stringify({ bots: [] }), { status: 200 }));
        if (url.endsWith("/api/messages")) return Promise.resolve(new Response(JSON.stringify({ messages: [] }), { status: 200 }));
        return Promise.resolve(new Response("{}", { status: 200 }));
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    // Switch to n8n Nod
    await user.click(screen.getByTestId("env-switcher-trigger"));
    await user.click(screen.getByTestId("env-option-local-nod"));

    // Must display n8n Nod stopped state and ZERO "OpenClaw" text in the main workspace!
    await waitFor(() => {
      expect(screen.getByTestId("state-card-title")).toHaveTextContent("n8n Nod is stopped");
    });
    expect(screen.getByTestId("v2-workspace").textContent).not.toMatch(/OpenClaw/i);

    // Click "Start n8n Nod" and verify transition to Connected
    await user.click(screen.getByTestId("btn-state-start-service"));

    await waitFor(() => {
      expect(screen.getByTestId("workspace-status-pill")).toHaveTextContent("Connected");
    });
    expect(invokeMock).toHaveBeenCalledWith(
      "env_service",
      expect.objectContaining({ platform: "nod", action: "start", remote: null }),
    );

    // Clicking Open Web UI in Settings/Inspector resolves the auto-authenticated URL
    await user.click(screen.getByTestId("btn-toggle-inspector"));
    await user.click(screen.getByTestId("inspector-open-dashboard"));
    await waitFor(() => {
      expect(openExternalMock).toHaveBeenCalledWith("http://127.0.0.1:4310/#access=tok");
    });
  });

  it("refreshes the remote model manifest inside Setup Studio and shows updated models", async () => {
    invokeMock.mockImplementation((cmd: string, args?: any) => {
      if (cmd === "get_model_manifest") {
        return Promise.resolve({ manifest: BUNDLED_MODEL_MANIFEST, source: "bundled", refreshed: false, remoteUrl: "" });
      }
      if (cmd === "refresh_model_manifest") {
        return Promise.resolve({
          manifest: {
            ...BUNDLED_MODEL_MANIFEST,
            updatedAt: "2029-09-01T00:00:00Z",
            providers: {
              ...BUNDLED_MODEL_MANIFEST.providers,
              anthropic: [
                { value: "anthropic/claude-opus-next", label: "Claude Opus Next", description: "Fresh remote" },
                ...BUNDLED_MODEL_MANIFEST.providers.anthropic,
              ],
            },
          },
          source: "remote",
          refreshed: true,
          remoteUrl: "https://example.test/model-manifest.json",
        });
      }
      if (cmd === "env_inspect") {
        return Promise.resolve(mockInspectResult(args?.platform || "openclaw", "not_installed"));
      }
      return Promise.resolve(null);
    });

    const user = userEvent.setup();
    render(<App />);

    await user.click(screen.getByTestId("btn-open-setup"));
    await user.click(screen.getByTestId("setup-platform-hermes"));
    await user.click(screen.getByTestId("btn-target-next"));
    await waitFor(() => expect(screen.getByTestId("btn-preflight-next")).toBeEnabled());
    await user.click(screen.getByTestId("btn-preflight-next"));

    expect(screen.getByTestId("v2-setup-studio").textContent).not.toMatch(/OpenClaw/i);

    await user.click(screen.getByTestId("btn-refresh-models"));
    await waitFor(() => {
      expect(screen.getByTestId("manifest-source-badge")).toHaveTextContent("remote · 2029-09-01");
    });
    expect(screen.getByTestId("manifest-feedback")).toHaveTextContent("Updated");

    // Open custom themed Select dropdown (zero native <select> elements) and pick refreshed model
    expect(document.querySelectorAll("select").length).toBe(0);
    await user.click(screen.getByTestId("select-model"));
    const option = screen.getByRole("option", { name: /Claude Opus Next/i });
    expect(option).toBeInTheDocument();
    await user.click(option);
    expect(screen.getByTestId("select-model")).toHaveAttribute("data-value", "anthropic/claude-opus-next");
  });
});
