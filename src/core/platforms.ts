import type { AgentPlatform, ServiceStatus } from "./types";

export interface MaintenanceActionDescriptor {
  id: "repair" | "audit" | "update" | "uninstall";
  label: string;
  description: string;
  danger?: boolean;
}

export interface PlatformDescriptor {
  id: AgentPlatform;
  name: string;
  shortName: string;
  tagline: string;
  description: string;
  logo: string;
  lightLogo?: string;
  defaultPort: number;
  defaultBind: string;
  transportKind: "openclaw-ws" | "hermes-api" | "nod-api";
  cliHint: string;
  starterPrompts: string[];
  capabilities: {
    multiAgent: boolean;
    skills: boolean;
    toolPolicy: boolean;
    workspaceFiles: boolean;
    oauth: boolean;
    webDashboard: boolean;
    rawConfig: boolean;
    memoryLimits: boolean;
    messagingChannels: boolean;
    runsApi: boolean;
  };
  maintenanceActions: MaintenanceActionDescriptor[];
}

export const PLATFORM_REGISTRY: Record<AgentPlatform, PlatformDescriptor> = {
  openclaw: {
    id: "openclaw",
    name: "OpenClaw",
    shortName: "OpenClaw",
    tagline: "Multi-agent autonomous gateway",
    description: "Always-on personal & team agents with skills, sandboxing, cron jobs, Telegram, and WhatsApp.",
    logo: "/images/openclaw-mark.svg",
    defaultPort: 18789,
    defaultBind: "loopback",
    transportKind: "openclaw-ws",
    cliHint: "openclaw tui",
    starterPrompts: [
      "Summarize my workspace configuration and active skills",
      "Create a daily morning briefing checklist",
      "Help me plan a research workflow with sub-agents",
    ],
    capabilities: {
      multiAgent: true,
      skills: true,
      toolPolicy: true,
      workspaceFiles: true,
      oauth: true,
      webDashboard: true,
      rawConfig: false,
      memoryLimits: false,
      messagingChannels: true,
      runsApi: false,
    },
    maintenanceActions: [
      { id: "repair", label: "Repair System", description: "Run openclaw doctor --repair" },
      { id: "audit", label: "Security Audit", description: "Run openclaw security audit --fix" },
      { id: "update", label: "Upgrade OpenClaw", description: "Install latest openclaw@latest and restart gateway" },
      { id: "uninstall", label: "Uninstall OpenClaw", description: "Remove OpenClaw CLI, service, and ~/.openclaw", danger: true },
    ],
  },
  hermes: {
    id: "hermes",
    name: "Hermes Agent",
    shortName: "Hermes",
    tagline: "Nous Research autonomous runtime",
    description: "Fast single-runtime agent with OpenAI-compatible API server, YAML config, and reasoning profiles.",
    logo: "/images/hermes.svg",
    defaultPort: 8642,
    defaultBind: "127.0.0.1",
    transportKind: "hermes-api",
    cliHint: "hermes",
    starterPrompts: [
      "Check your active model, memory, and tool environment",
      "Draft a concise architecture review checklist",
      "Summarize key action items from my notes",
    ],
    capabilities: {
      multiAgent: false,
      skills: false,
      toolPolicy: false,
      workspaceFiles: false,
      oauth: true,
      webDashboard: false,
      rawConfig: true,
      memoryLimits: false,
      messagingChannels: true,
      runsApi: true,
    },
    maintenanceActions: [
      { id: "repair", label: "Run Diagnostics", description: "Run hermes doctor against ~/.hermes" },
      { id: "update", label: "Upgrade Hermes Agent", description: "Run hermes update and restart API server" },
      { id: "uninstall", label: "Uninstall Hermes Agent", description: "Stop gateway and remove ~/.hermes", danger: true },
    ],
  },
  nod: {
    id: "nod",
    name: "n8n Nod",
    shortName: "n8n Nod",
    tagline: "Self-hosted workflow & browser agent",
    description: "Containerized n8n Nod stack with isolated workspace, browser automation, Postgres, and messaging channels.",
    logo: "/images/nod.svg",
    defaultPort: 4310,
    defaultBind: "127.0.0.1",
    transportKind: "nod-api",
    cliHint: "docker compose -f ~/.nod/nod/deployment/self-host/compose.yaml ps",
    starterPrompts: [
      "List available bots and connected channels",
      "Design an automated browser + webhook workflow",
      "Help me organize recurring daily operational tasks",
    ],
    capabilities: {
      multiAgent: false,
      skills: false,
      toolPolicy: false,
      workspaceFiles: false,
      oauth: false,
      webDashboard: true,
      rawConfig: true,
      memoryLimits: true,
      messagingChannels: true,
      runsApi: false,
    },
    maintenanceActions: [
      { id: "repair", label: "Reconcile Stack", description: "Run docker compose up -d --wait and verify containers" },
      { id: "audit", label: "Validate Config", description: "Check .env permissions (600) and compose.yaml schema" },
      { id: "update", label: "Upgrade n8n Nod", description: "Pull latest n8n-io/nod and rebuild Docker stack" },
      { id: "uninstall", label: "Uninstall n8n Nod", description: "Tear down Docker volumes and remove ~/.nod", danger: true },
    ],
  },
};

export const PLATFORM_LIST: PlatformDescriptor[] = [
  PLATFORM_REGISTRY.openclaw,
  PLATFORM_REGISTRY.hermes,
  PLATFORM_REGISTRY.nod,
];

export function getPlatform(platform: AgentPlatform): PlatformDescriptor {
  return PLATFORM_REGISTRY[platform] ?? PLATFORM_REGISTRY.openclaw;
}

export function getPlatformStatusCopy(
  platform: AgentPlatform,
  status: ServiceStatus,
  port?: number,
): { title: string; subtitle: string; primaryAction: string | null } {
  const info = getPlatform(platform);
  const p = port || info.defaultPort;

  switch (status) {
    case "not_installed":
      return {
        title: `${info.name} is not set up`,
        subtitle: `Run the 4-step setup to install, configure, and start ${info.name} on this environment.`,
        primaryAction: `Set up ${info.name}`,
      };
    case "stopped":
      return {
        title: `${info.name} is stopped`,
        subtitle:
          platform === "nod"
            ? `Configuration files exist, but the Docker Compose stack is not listening on port ${p}.`
            : `${info.name} is installed, but its service is not listening on port ${p}.`,
        primaryAction: `Start ${info.name}`,
      };
    case "starting":
      return {
        title: `Starting ${info.name}...`,
        subtitle:
          platform === "nod"
            ? "Building or starting the Docker Compose containers. First build can take a few minutes."
            : `Launching ${info.name} and waiting for port ${p} to respond.`,
        primaryAction: null,
      };
    case "error":
      return {
        title: `${info.name} connection failed`,
        subtitle: `Could not reach ${info.name} on port ${p}. Start the service or inspect logs below.`,
        primaryAction: `Start ${info.name}`,
      };
    case "running":
      return {
        title: `${info.name} is ready`,
        subtitle: `Connected on port ${p}.`,
        primaryAction: null,
      };
  }
}
