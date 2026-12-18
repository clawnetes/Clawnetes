import { GatewayChatClient, type GatewayConnectState, type GatewayChatAgent } from "../../lib/gatewayChat";
import { HermesChatTransport } from "../../lib/hermesChatTransport";
import { NodChatTransport } from "../../lib/nodChatTransport";
import type { GatewayChatBootstrap } from "../../types";
import type { AgentPlatform, ChatMessage, ChatThread } from "../types";

export interface UnifiedTransportClient {
  onStateChange?: (state: GatewayConnectState) => void;
  onHealth?: (ok: boolean) => void;
  onChatEvent?: (payload: any) => void;
  onAgentEvent?: (payload: any) => void;
  onHistoryUpdated?: (sessionKey: string, messages: Array<Record<string, unknown>>) => void;
  onSessionsChanged?: (payload: any) => void;
  connect(): Promise<void>;
  disconnect(): void;
  listAgents(): Promise<{ defaultId?: string; agents: GatewayChatAgent[] }>;
  listSessions(): Promise<{ sessions: any[] }>;
  loadHistory(sessionKey: string): Promise<{ messages?: unknown[] }>;
  sendChat(sessionKey: string, message: string): Promise<{ runId: string }>;
  abortChat(sessionKey: string, runId: string): Promise<unknown>;
  resetSession(sessionKey: string): Promise<unknown>;
}

export function createTransportForBootstrap(bootstrap: GatewayChatBootstrap): UnifiedTransportClient {
  if (bootstrap.chatTransport === "hermes-api" || bootstrap.platform === "hermes") {
    return new HermesChatTransport(bootstrap);
  }
  if (bootstrap.chatTransport === "nod-api" || bootstrap.platform === "nod") {
    return new NodChatTransport(bootstrap);
  }
  return new GatewayChatClient(bootstrap);
}

export function extractMessageText(record: Record<string, unknown>): string {
  if (typeof record.text === "string") return record.text;
  if (typeof record.content === "string") return record.content;
  if (Array.isArray(record.content)) {
    return record.content
      .map((part) => {
        if (typeof part === "string") return part;
        if (part && typeof part === "object" && "text" in part && typeof (part as any).text === "string") {
          return (part as any).text;
        }
        return "";
      })
      .filter(Boolean)
      .join("\n");
  }
  return "";
}

export function normalizeHistoryMessages(raw: unknown[] = []): ChatMessage[] {
  return raw
    .map((entry, index): ChatMessage | null => {
      if (!entry || typeof entry !== "object") return null;
      const rec = entry as Record<string, unknown>;
      const role = rec.role === "user" || rec.role === "assistant" ? rec.role : null;
      if (!role) return null;
      const text = extractMessageText(rec).trim();
      if (!text) return null;
      return {
        id: typeof rec.id === "string" && rec.id ? rec.id : `msg-${index}-${Date.now()}`,
        role,
        text,
        timestamp: typeof rec.timestamp === "number" ? rec.timestamp : Date.now(),
      };
    })
    .filter((m): m is ChatMessage => m !== null);
}

export interface SupervisorCallbacks {
  onStatus: (status: "disconnected" | "connecting" | "connected" | "error", error?: string) => void;
  onAgents: (agents: GatewayChatAgent[], defaultId: string) => void;
  onThreads: (threads: ChatThread[]) => void;
  onMessages: (sessionKey: string, messages: ChatMessage[]) => void;
  onStreamDelta: (sessionKey: string, runId: string, text: string) => void;
  onTurnComplete: (sessionKey: string, runId: string, error?: string) => void;
}

/**
 * Single connection owner per active environment.
 * Uses a monotonic generation counter so late events from a previous platform/environment
 * can never contaminate the newly selected environment.
 */
export class ConnectionSupervisor {
  private generation = 0;
  private client: UnifiedTransportClient | null = null;
  private activePlatform: AgentPlatform | null = null;
  private activeRunId: string | null = null;
  private activeSessionKey = "main";

  constructor(private readonly callbacks: SupervisorCallbacks) {}

  async attach(bootstrap: GatewayChatBootstrap): Promise<void> {
    const gen = ++this.generation;
    this.teardownClient();

    const platform = (bootstrap.platform || "openclaw") as AgentPlatform;
    this.activePlatform = platform;
    this.callbacks.onStatus("connecting");

    const client = createTransportForBootstrap(bootstrap);
    this.client = client;

    client.onStateChange = (state) => {
      if (gen !== this.generation) return;
      if (state.status === "connected") {
        this.callbacks.onStatus("connected");
      } else if (state.status === "connecting" || state.status === "reconnecting") {
        this.callbacks.onStatus("connecting");
      } else if (state.error) {
        this.callbacks.onStatus("error", state.error);
      } else {
        this.callbacks.onStatus("disconnected");
      }
    };

    client.onAgentEvent = (event) => {
      if (gen !== this.generation) return;
      const text = typeof event?.data?.text === "string" ? event.data.text : "";
      if (text) {
        this.callbacks.onStreamDelta(this.activeSessionKey, event.runId || this.activeRunId || "stream", text);
      }
    };

    client.onHistoryUpdated = (sessionKey, rawMessages) => {
      if (gen !== this.generation) return;
      this.callbacks.onMessages(sessionKey || this.activeSessionKey, normalizeHistoryMessages(rawMessages));
    };

    client.onSessionsChanged = (payload) => {
      if (gen !== this.generation) return;
      const session = payload?.session;
      if (session && typeof session === "object") {
        const key = session.key || session.sessionId || payload?.sessionKey || this.activeSessionKey;
        const thread: ChatThread = {
          key,
          title: session.derivedTitle || session.displayName || key || "Conversation",
          updatedAt: typeof session.updatedAt === "number" ? session.updatedAt : Date.now(),
          preview: session.lastMessagePreview,
          agentId: this.activeSessionKey,
        };
        this.callbacks.onThreads([thread]);
      }
    };

    client.onChatEvent = (event) => {
      if (gen !== this.generation) return;
      const sessionKey = event?.sessionKey || this.activeSessionKey;
      const runId = event?.runId || this.activeRunId || "";
      if (event?.errorMessage) {
        this.activeRunId = null;
        this.callbacks.onTurnComplete(sessionKey, runId, event.errorMessage);
        return;
      }
      if (event?.message && typeof event.message === "object") {
        const text = extractMessageText(event.message as Record<string, unknown>).trim();
        if (text) {
          this.callbacks.onStreamDelta(sessionKey, runId || "stream", text);
        }
      }
      if (event?.state === "final" || event?.state === "aborted") {
        this.activeRunId = null;
        this.callbacks.onTurnComplete(sessionKey, runId);
        void this.refreshHistory(sessionKey, gen);
      }
    };

    try {
      await client.connect();
      if (gen !== this.generation) {
        client.disconnect();
        return;
      }
      this.callbacks.onStatus("connected");

      const [agentsRes, sessionsRes] = await Promise.all([
        client.listAgents().catch(() => ({ defaultId: platform === "nod" ? "nod" : "main", agents: [] })),
        client.listSessions().catch(() => ({ sessions: [] })),
      ]);
      if (gen !== this.generation) return;

      const defaultId = agentsRes.defaultId || agentsRes.agents[0]?.id || (platform === "nod" ? "nod" : "main");
      this.callbacks.onAgents(agentsRes.agents, defaultId);

      const threads: ChatThread[] = (sessionsRes.sessions || []).map((s: any) => ({
        key: s.key || s.sessionId || defaultId,
        title: s.derivedTitle || s.displayName || s.key || "New conversation",
        updatedAt: typeof s.updatedAt === "number" ? s.updatedAt : Date.now(),
        preview: s.lastMessagePreview,
        agentId: defaultId,
      }));
      this.callbacks.onThreads(threads);

      const initialKey = threads[0]?.key || (platform === "nod" ? "nod" : "main");
      this.activeSessionKey = initialKey;
      await this.refreshHistory(initialKey, gen);
    } catch (error) {
      if (gen !== this.generation) return;
      const msg = error instanceof Error ? error.message : String(error);
      this.callbacks.onStatus("error", msg);
    }
  }

  async refreshHistory(sessionKey: string, expectedGen = this.generation) {
    if (!this.client || expectedGen !== this.generation) return;
    try {
      const history = await this.client.loadHistory(sessionKey);
      if (expectedGen !== this.generation) return;
      this.callbacks.onMessages(sessionKey, normalizeHistoryMessages(history.messages));
    } catch {
      // Keep current messages intact on transient history fetch errors.
    }
  }

  setSessionKey(sessionKey: string) {
    this.activeSessionKey = sessionKey;
    void this.refreshHistory(sessionKey, this.generation);
  }

  async sendMessage(sessionKey: string, text: string): Promise<string> {
    if (!this.client) throw new Error("Not connected to agent runtime.");
    this.activeSessionKey = sessionKey;
    const { runId } = await this.client.sendChat(sessionKey, text);
    this.activeRunId = runId;
    return runId;
  }

  async abort(sessionKey: string) {
    if (!this.client || !this.activeRunId) return;
    const runId = this.activeRunId;
    this.activeRunId = null;
    await this.client.abortChat(sessionKey, runId).catch(() => {});
  }

  async reset(sessionKey: string) {
    if (!this.client) return;
    this.activeRunId = null;
    await this.client.resetSession(sessionKey);
    this.callbacks.onMessages(sessionKey, []);
  }

  getPlatform(): AgentPlatform | null {
    return this.activePlatform;
  }

  disconnect() {
    this.generation += 1;
    this.teardownClient();
    this.callbacks.onStatus("disconnected");
  }

  private teardownClient() {
    if (this.client) {
      try {
        this.client.disconnect();
      } catch {
        // ignore
      }
      this.client = null;
    }
    this.activeRunId = null;
  }
}
