import { listSavedProviderKeysIpc, saveProviderKeyIpc } from "./api";
import type { SavedProviderKey } from "./types";

const STORAGE_KEY = "clawnetes.v2.savedProviderKeys";

export function normalizeProviderForVault(provider: string): string {
  const lower = (provider || "").trim().toLowerCase();
  if (lower === "gemini" || lower === "google-gemini" || lower === "google-vertex") return "google";
  if (lower === "openai-codex") return "openai";
  if (lower === "x-ai") return "xai";
  return lower;
}

export function maskSecretKey(key: string): string {
  const trimmed = key.trim();
  if (trimmed.length <= 8) return "••••••••";
  return `${trimmed.slice(0, 4)}••••${trimmed.slice(-4)}`;
}

function readLocalFallback(): SavedProviderKey[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function writeLocalFallback(keys: SavedProviderKey[]) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(keys));
  } catch {
    // Ignore storage errors
  }
}

function dedupKeys(keys: SavedProviderKey[]): SavedProviderKey[] {
  const seen = new Set<string>();
  const out: SavedProviderKey[] = [];
  for (const item of keys) {
    const prov = normalizeProviderForVault(item.provider);
    const secret = (item.apiKey || "").trim();
    if (!prov || secret.length < 8) continue;
    const composite = `${prov}::${secret}`;
    if (seen.has(composite)) continue;
    seen.add(composite);
    out.push({
      provider: prov,
      apiKey: secret,
      masked: item.masked || maskSecretKey(secret),
      source: item.source || "Clawnetes",
      updatedAt: item.updatedAt || "",
    });
  }
  return out;
}

export function getSavedKeysForProvider(
  allKeys: SavedProviderKey[],
  provider: string,
): SavedProviderKey[] {
  const target = normalizeProviderForVault(provider);
  return allKeys.filter((k) => normalizeProviderForVault(k.provider) === target);
}

export async function loadSavedProviderKeys(): Promise<SavedProviderKey[]> {
  try {
    const fromBackend = await listSavedProviderKeysIpc();
    if (Array.isArray(fromBackend)) {
      return dedupKeys(fromBackend);
    }
  } catch {
    // Non-Tauri browser fallback
  }
  return dedupKeys(readLocalFallback());
}

export async function rememberProviderKey(
  provider: string,
  apiKey: string,
  source: string,
): Promise<SavedProviderKey[]> {
  const prov = normalizeProviderForVault(provider);
  const secret = apiKey.trim();
  if (!prov || secret.length < 8) {
    return loadSavedProviderKeys();
  }

  try {
    const fromBackend = await saveProviderKeyIpc(prov, secret, source);
    if (Array.isArray(fromBackend)) {
      return dedupKeys(fromBackend);
    }
  } catch {
    // Non-Tauri fallback
  }

  const next = dedupKeys([
    {
      provider: prov,
      apiKey: secret,
      masked: maskSecretKey(secret),
      source,
      updatedAt: new Date().toISOString(),
    },
    ...readLocalFallback(),
  ]);
  writeLocalFallback(next);
  return next;
}
