import type { AgentPlatform, SavedEnvironment, TargetEnvironment, ThemePreference } from "./types";

const ENV_KEY = "clawnetes.v2.environments";
const ACTIVE_ENV_KEY = "clawnetes.v2.activeEnvironment";
const THEME_KEY = "clawnetes.v2.theme";

export function loadEnvironments(): SavedEnvironment[] {
  try {
    const raw = localStorage.getItem(ENV_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is SavedEnvironment =>
        Boolean(item?.id && item?.platform && (item.type === "local" || item.type === "cloud")),
    );
  } catch {
    return [];
  }
}

export function saveEnvironments(envs: SavedEnvironment[]) {
  try {
    localStorage.setItem(ENV_KEY, JSON.stringify(envs));
  } catch {
    // ignore
  }
}

export function ensureDefaultEnvironments(): SavedEnvironment[] {
  const existing = loadEnvironments();
  if (existing.length > 0) return existing;
  const now = Date.now();
  const seeded: SavedEnvironment[] = [
    { id: "local-openclaw", name: "Local", platform: "openclaw", type: "local", addedAt: now, lastUsedAt: now },
    { id: "local-hermes", name: "Local", platform: "hermes", type: "local", addedAt: now, lastUsedAt: now - 1 },
    { id: "local-nod", name: "Local", platform: "nod", type: "local", addedAt: now, lastUsedAt: now - 2 },
  ];
  saveEnvironments(seeded);
  return seeded;
}

export function upsertEnvironment(input: {
  platform: AgentPlatform;
  type: TargetEnvironment;
  remoteIp?: string;
  remoteUser?: string;
  remotePrivateKeyPath?: string;
}): SavedEnvironment {
  const envs = loadEnvironments();
  const now = Date.now();
  const existingIdx = envs.findIndex((e) => {
    if (e.platform !== input.platform || e.type !== input.type) return false;
    if (input.type === "local") return true;
    return e.remoteIp === input.remoteIp && e.remoteUser === input.remoteUser;
  });

  if (existingIdx >= 0) {
    const updated: SavedEnvironment = {
      ...envs[existingIdx],
      remotePrivateKeyPath: input.remotePrivateKeyPath ?? envs[existingIdx].remotePrivateKeyPath,
      lastUsedAt: now,
    };
    envs[existingIdx] = updated;
    saveEnvironments(envs);
    return updated;
  }

  const created: SavedEnvironment = {
    id:
      input.type === "local"
        ? `local-${input.platform}`
        : `cloud-${input.platform}-${input.remoteUser || "user"}@${input.remoteIp || "host"}`,
    name: input.type === "local" ? "Local" : `${input.remoteUser || "ubuntu"}@${input.remoteIp || "remote"}`,
    platform: input.platform,
    type: input.type,
    remoteIp: input.remoteIp,
    remoteUser: input.remoteUser,
    remotePrivateKeyPath: input.remotePrivateKeyPath,
    addedAt: now,
    lastUsedAt: now,
  };
  saveEnvironments([...envs, created]);
  return created;
}

export function removeEnvironmentById(id: string): SavedEnvironment[] {
  const next = loadEnvironments().filter((e) => e.id !== id);
  saveEnvironments(next);
  if (getActiveEnvironmentId() === id) {
    setActiveEnvironmentId(next[0]?.id || "");
  }
  return next;
}

export function getActiveEnvironmentId(): string | null {
  try {
    return localStorage.getItem(ACTIVE_ENV_KEY) || null;
  } catch {
    return null;
  }
}

export function setActiveEnvironmentId(id: string) {
  try {
    if (!id) localStorage.removeItem(ACTIVE_ENV_KEY);
    else localStorage.setItem(ACTIVE_ENV_KEY, id);
  } catch {
    // ignore
  }
}

export function loadThemePreference(): ThemePreference {
  try {
    const raw = localStorage.getItem(THEME_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") return raw;
  } catch {
    // ignore
  }
  return "system";
}

export function saveThemePreference(theme: ThemePreference) {
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch {
    // ignore
  }
}
