import { beforeEach, describe, expect, it, vi } from "vitest";
import { buildAgentConfigPayload } from "../core/configBuilder";
import { createSetupDraft } from "../core/defaults";
import {
  BUNDLED_MODEL_MANIFEST,
  getModelsForProvider,
  getProvidersForPlatform,
  isNewerManifest,
  isValidManifest,
  loadInitialManifest,
  refreshManifestFromRemote,
  saveCachedManifest,
} from "../core/modelManifest";
import { getPlatform, getPlatformStatusCopy, PLATFORM_LIST } from "../core/platforms";
import {
  ensureDefaultEnvironments,
  loadEnvironments,
  removeEnvironmentById,
  upsertEnvironment,
} from "../core/storage";
import { ConnectionSupervisor } from "../core/transports/supervisor";

describe("V2 Platform Registry & Copy Accuracy", () => {
  it("registers OpenClaw, Hermes Agent, and n8n Nod with distinct ports and accurate status copy", () => {
    expect(PLATFORM_LIST.map((p) => p.id)).toEqual(["openclaw", "hermes", "nod"]);
    expect(getPlatform("openclaw").defaultPort).toBe(18789);
    expect(getPlatform("hermes").defaultPort).toBe(8642);
    expect(getPlatform("nod").defaultPort).toBe(4310);

    for (const status of ["not_installed", "stopped", "starting", "running", "error"] as const) {
      const hermesCopy = getPlatformStatusCopy("hermes", status);
      const nodCopy = getPlatformStatusCopy("nod", status);
      expect(hermesCopy.title).not.toMatch(/openclaw/i);
      expect(hermesCopy.subtitle).not.toMatch(/openclaw/i);
      expect(nodCopy.title).not.toMatch(/openclaw/i);
      expect(nodCopy.subtitle).not.toMatch(/openclaw/i);
    }

    expect(getPlatformStatusCopy("nod", "stopped", 4310)).toMatchObject({
      title: "n8n Nod is stopped",
      primaryAction: "Start n8n Nod",
    });
  });
});

describe("V2 Remote-Refreshable Model Manifest", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
  });

  it("loads bundled manifest offline and enforces updatedAt precedence over cached copy", () => {
    expect(isValidManifest(BUNDLED_MODEL_MANIFEST)).toBe(true);
    expect(loadInitialManifest().source).toBe("bundled");

    // Older cache must NOT override bundled manifest
    saveCachedManifest({
      ...BUNDLED_MODEL_MANIFEST,
      updatedAt: "2024-01-01T00:00:00Z",
    });
    expect(loadInitialManifest().source).toBe("bundled");

    // Newer cache MUST override bundled manifest
    saveCachedManifest({
      ...BUNDLED_MODEL_MANIFEST,
      updatedAt: "2028-01-01T00:00:00Z",
    });
    const loaded = loadInitialManifest();
    expect(loaded.source).toBe("cached");
    expect(loaded.manifest.updatedAt).toBe("2028-01-01T00:00:00Z");
  });

  it("refreshes manifest from remote URL when updatedAt is newer", async () => {
    const remoteManifest = {
      ...BUNDLED_MODEL_MANIFEST,
      updatedAt: "2029-05-01T00:00:00Z",
      providers: {
        ...BUNDLED_MODEL_MANIFEST.providers,
        anthropic: [
          { value: "anthropic/claude-opus-5", label: "Claude Opus 5", description: "Next gen" },
          ...BUNDLED_MODEL_MANIFEST.providers.anthropic,
        ],
      },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValueOnce(
        new Response(JSON.stringify(remoteManifest), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        }),
      ),
    );

    const res = await refreshManifestFromRemote("https://example.test/model-manifest.json");
    expect(res.refreshed).toBe(true);
    expect(res.source).toBe("remote");
    expect(res.manifest.providers.anthropic[0].value).toBe("anthropic/claude-opus-5");
    expect(isNewerManifest(res.manifest.updatedAt, BUNDLED_MODEL_MANIFEST.updatedAt)).toBe(true);
  });

  it("filters providers per platform and merges dynamically detected local models", () => {
    expect(getProvidersForPlatform(BUNDLED_MODEL_MANIFEST, "nod")).toContain("google");
    const merged = getModelsForProvider(BUNDLED_MODEL_MANIFEST, "ollama", ["qwen3:32b"]);
    expect(merged[0]).toMatchObject({ value: "ollama/qwen3:32b", label: "qwen3:32b" });
  });
});

describe("V2 Setup Draft & Config Payload Builder", () => {
  it("prevents default port leakage across platform switches and configures remote SSH Nod public URL", () => {
    const nodFromOpenClaw = createSetupDraft("nod", "cloud", BUNDLED_MODEL_MANIFEST, {
      gateway_port: 18789,
      provider: "google",
      model: "google/gemini-3.1-pro-preview",
    });
    expect(nodFromOpenClaw.gatewayPort).toBe(4310);
    expect(nodFromOpenClaw.nodPublicUrl).toBe("http://127.0.0.1:28789");

    const payload = buildAgentConfigPayload(nodFromOpenClaw);
    expect(payload.gateway_port).toBe(4310);
    expect(payload.nod_public_url).toBe("http://127.0.0.1:28789");

    const hermesFromNod = createSetupDraft("hermes", "local", BUNDLED_MODEL_MANIFEST, {
      gateway_port: 4310,
    });
    expect(hermesFromNod.gatewayPort).toBe(8642);
  });
});

describe("V2 Environment Storage", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("seeds all three local platforms and stores remote SSH environments per platform", () => {
    const seeded = ensureDefaultEnvironments();
    expect(seeded.map((e) => e.id)).toEqual(["local-openclaw", "local-hermes", "local-nod"]);

    const remoteNod = upsertEnvironment({
      platform: "nod",
      type: "cloud",
      remoteIp: "203.0.113.10",
      remoteUser: "ubuntu",
    });
    expect(remoteNod.name).toBe("ubuntu@203.0.113.10");
    expect(loadEnvironments()).toHaveLength(4);

    removeEnvironmentById(remoteNod.id);
    expect(loadEnvironments()).toHaveLength(3);
  });
});

describe("V2 ConnectionSupervisor", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("discards stale events when disconnecting or switching environments", async () => {
    const statuses: string[] = [];
    const fetchMock = vi.fn().mockImplementation(
      () =>
        new Promise((resolve) => {
          setTimeout(() => resolve(new Response(JSON.stringify({ ok: true }), { status: 200 })), 20);
        }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const sup = new ConnectionSupervisor({
      onStatus: (s) => statuses.push(s),
      onAgents: () => {},
      onThreads: () => {},
      onMessages: () => {},
      onStreamDelta: () => {},
      onTurnComplete: () => {},
    });

    const p = sup.attach({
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

    sup.disconnect();
    await p;

    expect(statuses[statuses.length - 1]).toBe("disconnected");
    expect(statuses).not.toContain("connected");
  });
});
