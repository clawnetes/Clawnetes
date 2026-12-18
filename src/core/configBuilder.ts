import { REMOTE_TUNNEL_ACCESS_PORT } from "../lib/gatewayPorts";
import { getPlatform } from "./platforms";
import type { SetupDraft } from "./types";

export function buildAgentConfigPayload(
  draft: SetupDraft,
  options: { applyRawConfig?: boolean } = {},
): Record<string, unknown> {
  const info = getPlatform(draft.platform);
  const leakedPorts = [18789, 8642, 4310].filter((p) => p !== info.defaultPort);
  const gatewayPort = leakedPorts.includes(draft.gatewayPort) ? info.defaultPort : draft.gatewayPort || info.defaultPort;

  const sandboxMode =
    draft.sandboxMode === "full" ? "all" : draft.sandboxMode === "partial" ? "non-main" : "off";

  const defaultLocalNodUrl = `http://localhost:${gatewayPort}`;
  const effectiveNodPublicUrl =
    draft.platform === "nod" && draft.target === "cloud" && (!draft.nodPublicUrl || draft.nodPublicUrl === defaultLocalNodUrl)
      ? `http://127.0.0.1:${REMOTE_TUNNEL_ACCESS_PORT}`
      : draft.nodPublicUrl || defaultLocalNodUrl;

  const localBaseUrl =
    draft.provider === "lmstudio"
      ? draft.lmstudioBaseUrl
      : draft.provider === "local" || draft.provider === "ollama"
        ? draft.nodModelBaseUrl || draft.localBaseUrl
        : null;

  const providerAuths: Record<string, unknown> = {
    [draft.provider]: {
      auth_method: draft.authMethod || "token",
      token: draft.apiKey || "",
      profile_key: null,
      profile: null,
      oauth_provider_id: null,
    },
  };

  return {
    provider: draft.provider,
    api_key: draft.apiKey || "",
    auth_method: draft.authMethod || "token",
    model: draft.model,
    user_name: draft.userName || "Operator",
    agent_name: draft.agentName || info.name,
    agent_vibe: "",
    agent_type: "custom",
    telegram_token: draft.messagingChannel === "telegram" ? draft.telegramToken : "",
    gateway_port: gatewayPort,
    gateway_bind: draft.gatewayBind || info.defaultBind,
    gateway_auth_mode: "token",
    tailscale_mode: "off",
    node_manager: draft.platform === "nod" ? "docker" : "npm",
    skills: draft.selectedSkills,
    service_keys: {},
    provider_auths: providerAuths,
    sandbox_mode: sandboxMode,
    tools_mode: "all",
    tools_profile: null,
    allowed_tools: null,
    denied_tools: null,
    fallback_models: null,
    heartbeat_mode: draft.platform === "openclaw" ? draft.heartbeatMode : "never",
    idle_timeout_ms: null,
    identity_md: draft.identityMd || `# IDENTITY.md\n- **Name:** ${draft.agentName || info.name}\nManaged by Clawnetes.`,
    user_md: draft.userMd || null,
    soul_md: draft.soulMd || null,
    tools_md: null,
    agents_md: null,
    heartbeat_md: null,
    memory_md: null,
    memory_enabled: draft.platform === "hermes" ? draft.hermesMemoryEnabled : true,
    enable_multi_agent: draft.platform === "openclaw" ? draft.enableMultiAgent : false,
    agents: null,
    preserve_state: true,
    cron_jobs: null,
    local_base_url: localBaseUrl,
    thinking_level: null,
    whatsapp_enabled: draft.messagingChannel === "whatsapp",
    whatsapp_dm_policy: draft.messagingChannel === "whatsapp" ? draft.whatsappDmPolicy : null,
    whatsapp_phone_number: draft.messagingChannel === "whatsapp" ? draft.whatsappPhoneNumber : null,
    // Hermes
    hermes_max_turns: draft.hermesMaxTurns,
    hermes_reasoning_effort: draft.hermesReasoningEffort,
    hermes_personality: draft.hermesPersonality,
    hermes_terminal_backend: draft.hermesTerminalBackend,
    hermes_memory_enabled: draft.hermesMemoryEnabled,
    hermes_verbose: false,
    hermes_smart_routing: false,
    hermes_model_base_url: draft.hermesModelBaseUrl || null,
    hermes_api_server_enabled: true,
    hermes_api_server_key: draft.hermesApiServerKey || null,
    hermes_api_server_cors_origins: draft.hermesApiServerCorsOrigins || null,
    hermes_raw_config_yaml: draft.hermesRawConfigYaml || null,
    hermes_raw_env: draft.hermesRawEnv || null,
    hermes_apply_raw_files: Boolean(options.applyRawConfig && draft.platform === "hermes"),
    // n8n Nod
    nod_public_url: effectiveNodPublicUrl,
    nod_auth_token: null,
    nod_server_memory: draft.nodServerMemory || "2g",
    nod_browser_memory: draft.nodBrowserMemory || "3g",
    nod_workspace_memory: draft.nodWorkspaceMemory || "2g",
    nod_model_base_url: draft.nodModelBaseUrl || null,
    nod_telegram_allowed_user_id:
      draft.messagingChannel === "telegram" ? draft.nodTelegramAllowedUserId || null : null,
    nod_raw_env: draft.nodRawEnv || null,
    nod_apply_raw_env: Boolean(options.applyRawConfig && draft.platform === "nod"),
  };
}
