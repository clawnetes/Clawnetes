import type { GatewayChatBootstrap } from "../types";
import { invoke } from "./tauri";
import type {
  GatewayAgentEventPayload,
  GatewayChatAgent,
  GatewayChatEventPayload,
  GatewayChatHistoryPayload,
  GatewayChatSession,
  GatewayConnectState,
  GatewaySessionsChangedPayload,
} from "./gatewayChat";

interface NodMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  createdAt?: string;
  turnId?: string | null;
  botId?: string | null;
}

interface NodMessagesResponse {
  messages?: NodMessage[];
  hasMore?: boolean;
}

interface NodStateResponse {
  bots?: Array<{ id?: string; name?: string }>;
  activeTurn?: { id?: string; status?: string } | null;
  turns?: Array<{ id?: string; status?: string }>;
}

interface NodSubmitResponse {
  message?: NodMessage;
  turn?: { id?: string; status?: string };
  turnId?: string;
}

const DEFAULT_NOD_AGENT_ID = "nod";
const DEFAULT_NOD_AGENT_NAME = "n8n Nod";
const POLL_INTERVAL_MS = 450;
const LIVE_SYNC_INTERVAL_MS = 1500;
const MAX_POLL_ATTEMPTS = 160;

function hasTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean((window as unknown as Record<string, unknown>).__TAURI_INTERNALS__);
}

function mapNodMessageToGatewayRecord(message: NodMessage): Record<string, unknown> {
  return {
    id: message.id,
    role: message.role,
    text: message.text || "",
    timestamp: message.createdAt ? Date.parse(message.createdAt) || Date.now() : Date.now(),
  };
}

export class NodChatTransport {
  private readonly apiBaseUrl: string;
  private readonly hostPort: number;
  private readonly authToken: string;
  private readonly activeRuns = new Map<string, { cancelled: boolean; sessionKey: string }>();
  private lastMessages: Array<Record<string, unknown>> = [];
  private lastFingerprint = "";
  private activeSessionKey = DEFAULT_NOD_AGENT_ID;
  private connected = false;
  private syncInFlight = false;
  private syncTimer: ReturnType<typeof globalThis.setInterval> | null = null;
  private focusHandler: (() => void) | null = null;
  private visibilityHandler: (() => void) | null = null;

  onStateChange?: (state: GatewayConnectState) => void;
  onHealth?: (ok: boolean) => void;
  onChatEvent?: (payload: GatewayChatEventPayload) => void;
  onAgentEvent?: (payload: GatewayAgentEventPayload) => void;
  onHistoryUpdated?: (sessionKey: string, messages: Array<Record<string, unknown>>) => void;
  onSessionsChanged?: (payload: GatewaySessionsChangedPayload) => void;
  onSeqGap?: () => void;
  onReady?: (payload?: unknown) => void;

  constructor(private readonly bootstrap: GatewayChatBootstrap) {
    this.apiBaseUrl = (bootstrap.apiBaseUrl || `http://127.0.0.1:${bootstrap.gatewayPort || 4310}`).replace(/\/+$/, "");
    this.hostPort = bootstrap.gatewayPort || 4310;
    this.authToken = bootstrap.apiKey || bootstrap.authToken || "";
  }

  private messagesEndpoint(sessionKey: string): string {
    if (sessionKey && sessionKey !== DEFAULT_NOD_AGENT_ID && sessionKey !== "main") {
      return `/api/bots/${encodeURIComponent(sessionKey)}/messages`;
    }
    return "/api/messages";
  }

  private computeFingerprint(messages: Array<Record<string, unknown>>): string {
    return messages
      .map((m) => {
        const id = typeof m.id === "string" ? m.id : "";
        const text = typeof m.text === "string" ? m.text : "";
        return `${id}:${text.length}:${text.slice(-16)}`;
      })
      .join("|");
  }

  private startLiveSync() {
    this.stopLiveSync();
    this.syncTimer = globalThis.setInterval(() => {
      void this.syncExternalMessages();
    }, LIVE_SYNC_INTERVAL_MS);

    if (typeof window !== "undefined") {
      this.focusHandler = () => {
        void this.syncExternalMessages();
      };
      window.addEventListener("focus", this.focusHandler);
    }
    if (typeof document !== "undefined") {
      this.visibilityHandler = () => {
        if (document.visibilityState === "visible") {
          void this.syncExternalMessages();
        }
      };
      document.addEventListener("visibilitychange", this.visibilityHandler);
    }
  }

  private stopLiveSync() {
    if (this.syncTimer !== null) {
      globalThis.clearInterval(this.syncTimer);
      this.syncTimer = null;
    }
    if (typeof window !== "undefined" && this.focusHandler) {
      window.removeEventListener("focus", this.focusHandler);
      this.focusHandler = null;
    }
    if (typeof document !== "undefined" && this.visibilityHandler) {
      document.removeEventListener("visibilitychange", this.visibilityHandler);
      this.visibilityHandler = null;
    }
  }

  async syncExternalMessages(): Promise<boolean> {
    if (!this.connected || this.syncInFlight || this.activeRuns.size > 0) {
      return false;
    }
    this.syncInFlight = true;
    try {
      const sessionKey = this.activeSessionKey;
      const response = await this.requestJson<NodMessagesResponse>("GET", this.messagesEndpoint(sessionKey));
      if (!this.connected) return false;
      const mapped = (response.messages || []).map(mapNodMessageToGatewayRecord);
      const fingerprint = this.computeFingerprint(mapped);
      if (fingerprint === this.lastFingerprint) {
        return false;
      }
      this.lastMessages = mapped;
      this.lastFingerprint = fingerprint;
      this.onHistoryUpdated?.(sessionKey, mapped);

      const firstUser = mapped.find((msg) => msg.role === "user");
      const lastVisible = [...mapped]
        .reverse()
        .find((msg) => typeof msg.text === "string" && msg.text.trim());
      this.onSessionsChanged?.({
        sessionKey,
        updatedAt: Date.now(),
        session: {
          key: sessionKey,
          sessionId: sessionKey,
          displayName: DEFAULT_NOD_AGENT_NAME,
          derivedTitle:
            typeof firstUser?.text === "string" && firstUser.text.trim()
              ? firstUser.text.trim().slice(0, 48)
              : DEFAULT_NOD_AGENT_NAME,
          updatedAt: Date.now(),
          lastMessagePreview: typeof lastVisible?.text === "string" ? lastVisible.text : undefined,
        },
      });
      return true;
    } catch {
      // Transient polling errors should not disrupt an active workspace.
      return false;
    } finally {
      this.syncInFlight = false;
    }
  }

  async connect() {
    this.emitState("connecting");
    await this.requestJson<{ ok?: boolean }>("GET", "/api/health");
    this.connected = true;
    this.onHealth?.(true);
    this.emitState("connected");
    this.onReady?.({ platform: "nod" });
    this.startLiveSync();
  }

  disconnect() {
    this.connected = false;
    this.stopLiveSync();
    for (const run of this.activeRuns.values()) {
      run.cancelled = true;
    }
    this.activeRuns.clear();
    this.emitState("disconnected");
  }

  async listAgents(): Promise<{ defaultId?: string; agents: GatewayChatAgent[] }> {
    try {
      const state = await this.requestJson<NodStateResponse>("GET", "/api/state");
      const discovered = (state.bots || [])
        .map((bot) => ({
          id: bot.id?.trim() || "",
          name: bot.name?.trim() || "",
        }))
        .filter((bot) => Boolean(bot.id && bot.name));

      const agents: GatewayChatAgent[] = [
        { id: DEFAULT_NOD_AGENT_ID, name: DEFAULT_NOD_AGENT_NAME },
        ...discovered,
      ];
      return { defaultId: DEFAULT_NOD_AGENT_ID, agents };
    } catch {
      return {
        defaultId: DEFAULT_NOD_AGENT_ID,
        agents: [{ id: DEFAULT_NOD_AGENT_ID, name: DEFAULT_NOD_AGENT_NAME }],
      };
    }
  }

  async listSessions(): Promise<{ sessions: GatewayChatSession[] }> {
    const firstUser = this.lastMessages.find((msg) => msg.role === "user");
    const lastVisible = [...this.lastMessages]
      .reverse()
      .find((msg) => typeof msg.text === "string" && msg.text.trim());
    return {
      sessions: [
        {
          key: DEFAULT_NOD_AGENT_ID,
          sessionId: DEFAULT_NOD_AGENT_ID,
          displayName: DEFAULT_NOD_AGENT_NAME,
          derivedTitle: typeof firstUser?.text === "string" && firstUser.text.trim()
            ? firstUser.text.trim().slice(0, 48)
            : "n8n Nod",
          updatedAt: Date.now(),
          lastMessagePreview: typeof lastVisible?.text === "string" ? lastVisible.text : undefined,
        },
      ],
    };
  }

  async loadHistory(sessionKey: string): Promise<GatewayChatHistoryPayload> {
    this.activeSessionKey = sessionKey || DEFAULT_NOD_AGENT_ID;
    const response = await this.requestJson<NodMessagesResponse>("GET", this.messagesEndpoint(this.activeSessionKey));
    const mapped = (response.messages || []).map(mapNodMessageToGatewayRecord);
    this.lastMessages = mapped;
    this.lastFingerprint = this.computeFingerprint(mapped);
    return {
      sessionKey: this.activeSessionKey,
      sessionId: this.activeSessionKey,
      messages: mapped,
    };
  }

  async sendChat(sessionKey: string, message: string): Promise<{ runId: string }> {
    this.activeSessionKey = sessionKey || DEFAULT_NOD_AGENT_ID;
    const normalized = message.trim();
    if (normalized === "/new" || normalized === "/reset") {
      await this.resetSession(sessionKey);
      const runId = `nod-reset-${Date.now()}`;
      queueMicrotask(() => {
        this.onAgentEvent?.({
          runId,
          stream: "assistant",
          data: { text: "Started a fresh n8n Nod context." },
        });
        this.onChatEvent?.({
          runId,
          sessionKey,
          state: "final",
        });
      });
      return { runId };
    }

    const beforeIds = new Set(
      this.lastMessages
        .map((entry) => (typeof entry.id === "string" ? entry.id : ""))
        .filter(Boolean),
    );
    const beforeCount = this.lastMessages.length;

    const submitted = await this.requestJson<NodSubmitResponse>("POST", this.messagesEndpoint(this.activeSessionKey), {
      text: normalized,
    });
    const runId = submitted.turn?.id || submitted.turnId || `nod-turn-${Date.now()}`;
    const runState = { cancelled: false, sessionKey };
    this.activeRuns.set(runId, runState);

    void this.pollForAssistantReply(runId, runState, beforeIds, beforeCount);
    return { runId };
  }

  async abortChat(sessionKey: string, runId: string) {
    const active = this.activeRuns.get(runId);
    if (active) {
      active.cancelled = true;
      this.activeRuns.delete(runId);
    }
    try {
      await this.requestJson("POST", "/api/thread/stop", { all: true });
    } catch {
      // Best-effort stop signal.
    }
    this.onChatEvent?.({
      runId,
      sessionKey,
      state: "aborted",
    });
    this.onSessionsChanged?.({
      sessionKey,
      status: "aborted",
      abortedLastRun: true,
      updatedAt: Date.now(),
    });
    return {};
  }

  async resetSession(sessionKey: string) {
    try {
      await this.requestJson("POST", "/api/messages", { text: "/clear" });
    } catch {
      try {
        await this.requestJson("POST", "/api/conversation/reset", {});
      } catch {
        // Fallback when reset endpoint is disabled in production mode.
      }
    }
    this.lastMessages = [];
    this.lastFingerprint = "";
    this.onSessionsChanged?.({
      sessionKey,
      updatedAt: Date.now(),
      session: {
        key: sessionKey,
        sessionId: sessionKey,
        displayName: DEFAULT_NOD_AGENT_NAME,
        derivedTitle: "n8n Nod",
        updatedAt: Date.now(),
      },
    });
    return {};
  }

  private async pollForAssistantReply(
    runId: string,
    runState: { cancelled: boolean; sessionKey: string },
    beforeIds: Set<string>,
    beforeCount: number,
  ) {
    try {
      for (let attempt = 0; attempt < MAX_POLL_ATTEMPTS; attempt += 1) {
        if (runState.cancelled) {
          return;
        }
        const history = await this.requestJson<NodMessagesResponse>("GET", this.messagesEndpoint(runState.sessionKey));
        const messages = history.messages || [];
        const mapped = messages.map(mapNodMessageToGatewayRecord);
        this.lastMessages = mapped;
        this.lastFingerprint = this.computeFingerprint(mapped);

        const freshAssistant = [...messages]
          .reverse()
          .find((msg, idx) => (
            msg.role === "assistant"
            && msg.text?.trim()
            && (
              (msg.id && !beforeIds.has(msg.id))
              || (messages.length > beforeCount && idx === 0)
            )
          ));

        if (freshAssistant) {
          this.onAgentEvent?.({
            runId,
            stream: "assistant",
            data: { text: freshAssistant.text },
          });
          this.onChatEvent?.({
            runId,
            sessionKey: runState.sessionKey,
            state: "final",
          });
          this.onSessionsChanged?.({
            sessionKey: runState.sessionKey,
            updatedAt: Date.now(),
            session: {
              key: runState.sessionKey,
              sessionId: runState.sessionKey,
              displayName: DEFAULT_NOD_AGENT_NAME,
              derivedTitle: "n8n Nod",
              updatedAt: Date.now(),
              lastMessagePreview: freshAssistant.text,
            },
          });
          return;
        }

        await new Promise((resolve) => globalThis.setTimeout(resolve, POLL_INTERVAL_MS));
      }

      if (!runState.cancelled) {
        this.onChatEvent?.({
          runId,
          sessionKey: runState.sessionKey,
          errorMessage: "Timed out waiting for n8n Nod to finish replying.",
        });
      }
    } catch (error) {
      if (!runState.cancelled) {
        this.onChatEvent?.({
          runId,
          sessionKey: runState.sessionKey,
          errorMessage: error instanceof Error ? error.message : String(error),
        });
      }
    } finally {
      this.activeRuns.delete(runId);
    }
  }

  private async requestJson<T>(
    method: "GET" | "POST",
    path: string,
    body?: Record<string, unknown>,
  ): Promise<T> {
    if (hasTauriRuntime()) {
      return invoke<T>("nod_api_request", {
        baseUrl: this.apiBaseUrl,
        hostPort: this.hostPort,
        authToken: this.authToken,
        method,
        path,
        body: body ?? null,
      });
    }

    const headers: Record<string, string> = {
      "Content-Type": "application/json",
    };
    if (this.authToken) {
      headers.Authorization = `Bearer ${this.authToken}`;
    }

    const response = await fetch(`${this.apiBaseUrl}${path}`, {
      method,
      headers,
      body: body ? JSON.stringify(body) : undefined,
    });
    if (!response.ok) {
      throw new Error(`n8n Nod API request failed: ${response.status} at ${this.apiBaseUrl}${path}`);
    }
    const text = await response.text();
    if (!text.trim()) {
      return { ok: true } as T;
    }
    return JSON.parse(text) as T;
  }

  private emitState(status: GatewayConnectState["status"], error?: string) {
    this.onStateChange?.({ status, error });
  }
}
