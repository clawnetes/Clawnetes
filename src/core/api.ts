import { invoke, openExternal } from "../lib/tauri";
import type { GatewayChatBootstrap } from "../types";
import type {
  AgentPlatform,
  EnvironmentInspection,
  ModelManifestResponse,
  RemoteConfig,
  SavedProviderKey,
  TaskLogEvent,
} from "./types";

export { openExternal };

export async function inspectEnvironment(
  platform: AgentPlatform,
  remote: RemoteConfig | null,
): Promise<EnvironmentInspection> {
  return invoke<EnvironmentInspection>("env_inspect", { platform, remote });
}

export async function installEnvironment(
  platform: AgentPlatform,
  remote: RemoteConfig | null,
  taskId: string,
): Promise<string> {
  return invoke<string>("env_install", { platform, remote, taskId });
}

export async function configureEnvironment(
  platform: AgentPlatform,
  config: Record<string, unknown>,
  remote: RemoteConfig | null,
): Promise<string> {
  return invoke<string>("env_configure", { platform, config, remote });
}

export async function controlService(
  platform: AgentPlatform,
  action: "start" | "stop" | "restart",
  remote: RemoteConfig | null,
  taskId: string,
): Promise<string> {
  return invoke<string>("env_service", { platform, action, remote, taskId });
}

export async function runMaintenance(
  platform: AgentPlatform,
  action: "repair" | "audit" | "update" | "uninstall",
  remote: RemoteConfig | null,
  taskId: string,
): Promise<string> {
  return invoke<string>("env_maintenance", { platform, action, remote, taskId });
}

export async function installPrereqFix(action: string, taskId: string): Promise<string> {
  return invoke<string>("env_install_prereq", { action, taskId });
}

export async function resolveDashboardLaunchUrl(
  platform: AgentPlatform,
  remote: RemoteConfig | null,
): Promise<string> {
  return invoke<string>("resolve_dashboard_launch_url", { platform, remote });
}

export async function prepareChatBootstrap(
  platform: AgentPlatform,
  gatewayPort: number | null,
  remote: RemoteConfig | null,
): Promise<GatewayChatBootstrap> {
  return invoke<GatewayChatBootstrap>("prepare_platform_chat_bootstrap", {
    platform,
    gatewayPort,
    remote,
  });
}

export async function testSshConnection(remote: RemoteConfig): Promise<string> {
  return invoke<string>("test_ssh_connection", { remote });
}

export async function startSshTunnel(remote: RemoteConfig, gatewayPort: number): Promise<string> {
  return invoke<string>("start_ssh_tunnel", { remote, gatewayPort });
}

export async function stopSshTunnel(): Promise<string> {
  return invoke<string>("stop_ssh_tunnel");
}

export async function verifyTunnelConnectivity(
  platform: AgentPlatform,
  remote: RemoteConfig,
  gatewayPort: number,
): Promise<boolean> {
  return invoke<boolean>("verify_tunnel_connectivity", { platform, remote, gatewayPort });
}

export async function getModelManifestIpc(): Promise<ModelManifestResponse> {
  return invoke<ModelManifestResponse>("get_model_manifest");
}

export async function refreshModelManifestIpc(url?: string): Promise<ModelManifestResponse> {
  return invoke<ModelManifestResponse>("refresh_model_manifest", { url: url ?? null });
}

export async function listSavedProviderKeysIpc(): Promise<SavedProviderKey[]> {
  return invoke<SavedProviderKey[]>("list_saved_provider_keys");
}

export async function saveProviderKeyIpc(
  provider: string,
  apiKey: string,
  source?: string,
): Promise<SavedProviderKey[]> {
  return invoke<SavedProviderKey[]>("save_provider_key", {
    provider,
    apiKey,
    source: source ?? null,
  });
}

export async function getOllamaModels(remote: RemoteConfig | null): Promise<string[]> {
  return invoke<string[]>("get_ollama_models", { remote }).catch(() => []);
}

export async function getLmStudioModels(
  baseUrl: string,
  remote: RemoteConfig | null,
): Promise<string[]> {
  return invoke<string[]>("get_lmstudio_models", { baseUrl, remote }).catch(() => []);
}

export async function readWorkspaceFiles(
  remote: RemoteConfig | null,
): Promise<{ identity?: string; user?: string; soul?: string }> {
  return invoke<{ identity?: string; user?: string; soul?: string }>("read_workspace_files", { remote }).catch(
    () => ({}),
  );
}

export async function saveWorkspaceFiles(
  remote: RemoteConfig | null,
  files: { identity: string; user: string; soul: string; agentId?: string },
): Promise<void> {
  await invoke("save_workspace_files", {
    remote,
    agentId: files.agentId ?? null,
    identity: files.identity,
    user: files.user,
    soul: files.soul,
  });
}

export async function startProviderOAuth(
  platform: AgentPlatform,
  provider: string,
  method: string,
  oauthProviderId: string,
  remote: RemoteConfig | null,
) {
  return invoke("start_platform_provider_auth", {
    platform,
    provider,
    method,
    oauthProviderId,
    remote,
  });
}

export async function listenTaskLogs(
  onEvent: (event: TaskLogEvent) => void,
): Promise<() => void> {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
    return () => {};
  }
  try {
    const { listen } = await import("@tauri-apps/api/event");
    const unlisten = await listen<TaskLogEvent>("clawnetes://task-log", (ev) => {
      if (ev.payload) onEvent(ev.payload);
    });
    return unlisten;
  } catch {
    return () => {};
  }
}
