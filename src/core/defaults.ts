import { getDefaultModelForProvider, getProvidersForPlatform } from "./modelManifest";
import { getPlatform } from "./platforms";
import type { AgentPlatform, ModelManifest, SetupDraft, TargetEnvironment } from "./types";

export function createSetupDraft(
  platform: AgentPlatform,
  target: TargetEnvironment,
  manifest: ModelManifest,
  existing?: Record<string, any> | null,
  remote?: { ip?: string; user?: string; privateKeyPath?: string },
): SetupDraft {
  const info = getPlatform(platform);
  const allowedProviders = getProvidersForPlatform(manifest, platform);
  const rawProvider = existing?.provider && allowedProviders.includes(existing.provider)
    ? existing.provider
    : allowedProviders[0] || "anthropic";
  const defaultModel = getDefaultModelForProvider(manifest, rawProvider);
  const model = existing?.model && typeof existing.model === "string" && existing.model.trim()
    ? existing.model
    : defaultModel;

  const existingPort = typeof existing?.gateway_port === "number" && existing.gateway_port > 0
    ? existing.gateway_port
    : info.defaultPort;
  // Never leak another platform's default port across switches.
  const leakedPorts = [18789, 8642, 4310].filter((p) => p !== info.defaultPort);
  const gatewayPort = leakedPorts.includes(existingPort) ? info.defaultPort : existingPort;

  const messagingChannel: SetupDraft["messagingChannel"] = existing?.whatsapp_enabled
    ? "whatsapp"
    : existing?.telegram_token
      ? "telegram"
      : "none";

  return {
    platform,
    target,
    remoteIp: remote?.ip || "",
    remoteUser: remote?.user || "ubuntu",
    remotePassword: "",
    remotePrivateKeyPath: remote?.privateKeyPath || "",
    sshStatus: remote?.ip ? "idle" : "idle",
    sshError: "",
    provider: rawProvider,
    apiKey: existing?.api_key || "",
    authMethod: existing?.auth_method || "token",
    model,
    gatewayPort,
    gatewayBind: existing?.gateway_bind || info.defaultBind,
    messagingChannel,
    telegramToken: existing?.telegram_token || "",
    whatsappDmPolicy: existing?.whatsapp_dm_policy === "open" ? "open" : "allowlist",
    whatsappPhoneNumber: existing?.whatsapp_phone_number || "",
    // OpenClaw
    userName: existing?.user_name || "Operator",
    agentName: existing?.agent_name || info.name,
    sandboxMode: existing?.sandbox_mode === "all" || existing?.sandbox_mode === "full"
      ? "full"
      : existing?.sandbox_mode === "non-main" || existing?.sandbox_mode === "partial"
        ? "partial"
        : "none",
    heartbeatMode: existing?.heartbeat_mode || "1h",
    selectedSkills: Array.isArray(existing?.skills) ? existing.skills : [],
    enableMultiAgent: Boolean(existing?.enable_multi_agent),
    identityMd: existing?.identity_md || "",
    userMd: existing?.user_md || "",
    soulMd: existing?.soul_md || "",
    // Hermes
    hermesMaxTurns: typeof existing?.hermes_max_turns === "number" ? existing.hermes_max_turns : 60,
    hermesReasoningEffort: existing?.hermes_reasoning_effort || "medium",
    hermesPersonality: existing?.hermes_personality || "default",
    hermesTerminalBackend: existing?.hermes_terminal_backend || "local",
    hermesMemoryEnabled: existing?.hermes_memory_enabled ?? true,
    hermesModelBaseUrl: existing?.hermes_model_base_url || "",
    hermesApiServerKey: existing?.hermes_api_server_key || "",
    hermesApiServerCorsOrigins: existing?.hermes_api_server_cors_origins || "http://localhost:1420,http://127.0.0.1:1420,tauri://localhost",
    hermesRawConfigYaml: existing?.hermes_raw_config_yaml || "",
    hermesRawEnv: existing?.hermes_raw_env || "",
    // n8n Nod
    nodPublicUrl: existing?.nod_public_url || (target === "cloud" ? "http://127.0.0.1:28789" : `http://localhost:${gatewayPort}`),
    nodServerMemory: existing?.nod_server_memory || "2g",
    nodBrowserMemory: existing?.nod_browser_memory || "3g",
    nodWorkspaceMemory: existing?.nod_workspace_memory || "2g",
    nodModelBaseUrl: existing?.nod_model_base_url || "",
    nodTelegramAllowedUserId: existing?.nod_telegram_allowed_user_id || "",
    nodRawEnv: existing?.nod_raw_env || "",
    // Local providers
    localBaseUrl: existing?.local_base_url || "http://localhost:11434/v1",
    lmstudioBaseUrl: existing?.local_base_url || "http://localhost:1234/v1",
  };
}
