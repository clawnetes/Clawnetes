import bundledManifestJson from "../presets/model-manifest.json";
import type { AgentPlatform, ModelManifest, ModelManifestResponse, ModelOption } from "./types";
import { getModelManifestIpc, refreshModelManifestIpc } from "./api";

const STORAGE_KEY = "clawnetes.v2.modelManifest";
const LAST_REFRESH_KEY = "clawnetes.v2.modelManifestLastRefresh";
const AUTO_REFRESH_INTERVAL_MS = 6 * 60 * 60 * 1000; // 6 hours
export const DEFAULT_REMOTE_CATALOG_URL = "https://models.dev/api.json";

export const BUNDLED_MODEL_MANIFEST: ModelManifest = bundledManifestJson as ModelManifest;

export function isNewerManifest(candidate: string, baseline: string): boolean {
  return candidate.trim() > baseline.trim();
}

export function isValidManifest(value: unknown): value is ModelManifest {
  if (!value || typeof value !== "object") return false;
  const m = value as Partial<ModelManifest>;
  return (
    typeof m.schemaVersion === "number" &&
    m.schemaVersion >= 1 &&
    typeof m.updatedAt === "string" &&
    m.updatedAt.trim().length > 0 &&
    Boolean(m.providers) &&
    typeof m.providers === "object" &&
    Object.keys(m.providers).length > 0
  );
}

export function loadInitialManifest(): { manifest: ModelManifest; source: "bundled" | "cached" } {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (isValidManifest(parsed) && isNewerManifest(parsed.updatedAt, BUNDLED_MODEL_MANIFEST.updatedAt)) {
        return { manifest: parsed, source: "cached" };
      }
    }
  } catch {
    // Ignore corrupt cache and fall back to bundled manifest.
  }
  return { manifest: BUNDLED_MODEL_MANIFEST, source: "bundled" };
}

export function saveCachedManifest(manifest: ModelManifest) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(manifest));
    localStorage.setItem(LAST_REFRESH_KEY, String(Date.now()));
  } catch {
    // Ignore storage quota errors.
  }
}

export function shouldAutoRefreshManifest(): boolean {
  try {
    const last = Number(localStorage.getItem(LAST_REFRESH_KEY) || "0");
    return !Number.isFinite(last) || Date.now() - last > AUTO_REFRESH_INTERVAL_MS;
  } catch {
    return false;
  }
}

function hasTauriIpc(): boolean {
  if (typeof window === "undefined") return false;
  const w = window as unknown as Record<string, unknown>;
  return Boolean(w.__TAURI_INTERNALS__ || w.__TAURI__);
}

export function countManifestModels(manifest: ModelManifest): number {
  return Object.values(manifest.providers).reduce((sum, list) => sum + list.length, 0);
}

export async function loadBestManifest(): Promise<ModelManifestResponse> {
  const local = loadInitialManifest();
  try {
    const fromBackend = await getModelManifestIpc();
    if (fromBackend && isValidManifest(fromBackend.manifest)) {
      if (isNewerManifest(fromBackend.manifest.updatedAt, local.manifest.updatedAt)) {
        saveCachedManifest(fromBackend.manifest);
        return fromBackend;
      }
    }
  } catch {
    // Non-Tauri browser or test runtime: bundled/localStorage manifest is authoritative.
  }
  return {
    manifest: local.manifest,
    source: local.source,
    refreshed: false,
    remoteUrl: DEFAULT_REMOTE_CATALOG_URL,
  };
}

export async function refreshManifestFromRemote(overrideUrl?: string): Promise<ModelManifestResponse> {
  const current = loadInitialManifest();

  try {
    const res = await refreshModelManifestIpc(overrideUrl);
    if (res && isValidManifest(res.manifest)) {
      const newer = isNewerManifest(res.manifest.updatedAt, current.manifest.updatedAt);
      if (newer || res.refreshed) {
        saveCachedManifest(res.manifest);
        return {
          ...res,
          source: "remote",
          refreshed: true,
        };
      }
      localStorage.setItem(LAST_REFRESH_KEY, String(Date.now()));
      const verifiedSame = res.manifest.updatedAt.trim() === current.manifest.updatedAt.trim();
      return {
        ...res,
        manifest: current.manifest,
        source: verifiedSame && res.source === "remote" ? "remote" : current.source,
        refreshed: false,
      };
    }
  } catch (err) {
    // Inside the real Tauri desktop runtime, surface real network errors instead of
    // silently returning the stale bundled manifest.
    if (hasTauriIpc()) {
      throw err instanceof Error ? err : new Error(String(err));
    }

    // Outside Tauri (Vite dev / unit tests), fall back to browser fetch.
    const url = overrideUrl || "/model-manifest.json";
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`Failed to fetch model manifest (${response.status})`);
    }
    const parsed = await response.json();
    if (!isValidManifest(parsed)) {
      throw new Error("Remote model manifest failed schema validation");
    }
    const updated = isNewerManifest(parsed.updatedAt, current.manifest.updatedAt);
    if (updated) {
      saveCachedManifest(parsed);
      return { manifest: parsed, source: "remote", refreshed: true, remoteUrl: url };
    }
    return { manifest: current.manifest, source: current.source, refreshed: false, remoteUrl: url };
  }

  return {
    manifest: current.manifest,
    source: current.source,
    refreshed: false,
    remoteUrl: overrideUrl || DEFAULT_REMOTE_CATALOG_URL,
  };
}

export const PROVIDER_DISPLAY_NAMES: Record<string, string> = {
  anthropic: "Anthropic",
  openai: "OpenAI",
  google: "Google Gemini",
  openrouter: "OpenRouter",
  xai: "xAI (Grok)",
  ollama: "Ollama (Local)",
  lmstudio: "LM Studio (Local)",
  local: "Custom OpenAI-Compatible",
};

export function getProviderLabel(provider: string): string {
  return PROVIDER_DISPLAY_NAMES[provider] || provider.charAt(0).toUpperCase() + provider.slice(1);
}

export function getProvidersForPlatform(manifest: ModelManifest, platform: AgentPlatform): string[] {
  const configured = manifest.platformProviders?.[platform];
  if (Array.isArray(configured) && configured.length > 0) {
    return configured.filter((p) => p in manifest.providers || p === "ollama" || p === "lmstudio" || p === "local");
  }
  return Object.keys(manifest.providers);
}

export function getModelsForProvider(
  manifest: ModelManifest,
  provider: string,
  dynamicModels: string[] = [],
): ModelOption[] {
  const base = manifest.providers[provider] || [];
  if (dynamicModels.length === 0) return base;
  const seen = new Set(base.map((m) => m.value));
  const extra: ModelOption[] = dynamicModels
    .map((id) => {
      const value = id.includes("/") ? id : `${provider}/${id}`;
      return { value, label: id, description: "Detected locally" };
    })
    .filter((opt) => !seen.has(opt.value));
  return [...extra, ...base];
}

export function getDefaultModelForProvider(manifest: ModelManifest, provider: string): string {
  return (
    manifest.defaultModels[provider] ||
    manifest.providers[provider]?.[0]?.value ||
    `${provider}/default`
  );
}
