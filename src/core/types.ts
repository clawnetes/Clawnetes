export type AgentPlatform = "openclaw" | "hermes" | "nod";
export type TargetEnvironment = "local" | "cloud";
export type ServiceStatus = "not_installed" | "stopped" | "starting" | "running" | "error";
export type ThemePreference = "light" | "dark" | "system";
export type AppView = "workspace" | "setup";
export type SetupStage = "target" | "preflight" | "configure" | "deploy";
export type InspectorTab = "overview" | "settings" | "agents" | "maintenance";

export interface RemoteConfig {
  ip: string;
  user: string;
  password: string | null;
  privateKeyPath: string | null;
}

export interface SavedEnvironment {
  id: string;
  name: string;
  platform: AgentPlatform;
  type: TargetEnvironment;
  remoteIp?: string;
  remoteUser?: string;
  remotePrivateKeyPath?: string;
  addedAt: number;
  lastUsedAt: number;
}

export interface PrereqItem {
  id: string;
  label: string;
  ok: boolean;
  severity: "required" | "recommended";
  detail: string;
  fixAction: string | null;
}

export interface EnvironmentInspection {
  platform: AgentPlatform;
  target: TargetEnvironment;
  serviceStatus: ServiceStatus;
  installed: boolean;
  version: string;
  prereqs: PrereqItem[];
  readyToInstall: boolean;
  config: Record<string, any> | null;
  dashboardUrl: string | null;
  tunnelActive: boolean;
  statusDetail: string | null;
  inspectDurationMs: number;
}

export interface TaskLogEvent {
  taskId: string;
  platform: AgentPlatform;
  stage: string;
  line: string;
  done: boolean;
  error: string | null;
}

export interface ModelOption {
  value: string;
  label: string;
  description?: string;
}

export interface ModelManifest {
  schemaVersion: number;
  updatedAt: string;
  defaultModels: Record<string, string>;
  platformProviders: Record<string, string[]>;
  providers: Record<string, ModelOption[]>;
}

export interface ModelManifestResponse {
  manifest: ModelManifest;
  source: "bundled" | "cached" | "remote";
  refreshed: boolean;
  remoteUrl: string;
}

export interface SavedProviderKey {
  provider: string;
  apiKey: string;
  masked: string;
  source: string;
  updatedAt: string;
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant" | "system";
  text: string;
  timestamp: number;
  streaming?: boolean;
}

export interface ChatThread {
  key: string;
  title: string;
  updatedAt: number;
  preview?: string;
  agentId: string;
}

export interface SetupDraft {
  platform: AgentPlatform;
  target: TargetEnvironment;
  remoteIp: string;
  remoteUser: string;
  remotePassword: string;
  remotePrivateKeyPath: string;
  sshStatus: "idle" | "checking" | "connected" | "error";
  sshError: string;
  provider: string;
  apiKey: string;
  authMethod: string;
  model: string;
  gatewayPort: number;
  gatewayBind: string;
  messagingChannel: "none" | "telegram" | "whatsapp";
  telegramToken: string;
  whatsappDmPolicy: "allowlist" | "open";
  whatsappPhoneNumber: string;
  // OpenClaw specifics
  userName: string;
  agentName: string;
  sandboxMode: "none" | "partial" | "full";
  heartbeatMode: string;
  selectedSkills: string[];
  enableMultiAgent: boolean;
  identityMd: string;
  userMd: string;
  soulMd: string;
  // Hermes specifics
  hermesMaxTurns: number;
  hermesReasoningEffort: string;
  hermesPersonality: string;
  hermesTerminalBackend: string;
  hermesMemoryEnabled: boolean;
  hermesModelBaseUrl: string;
  hermesApiServerKey: string;
  hermesApiServerCorsOrigins: string;
  hermesRawConfigYaml: string;
  hermesRawEnv: string;
  // n8n Nod specifics
  nodPublicUrl: string;
  nodServerMemory: string;
  nodBrowserMemory: string;
  nodWorkspaceMemory: string;
  nodModelBaseUrl: string;
  nodTelegramAllowedUserId: string;
  nodRawEnv: string;
  // Local model endpoints
  localBaseUrl: string;
  lmstudioBaseUrl: string;
}
