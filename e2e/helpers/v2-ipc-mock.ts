import { Page } from "@playwright/test";

export interface V2MockScenario {
  initialStatus?: Record<string, "not_installed" | "stopped" | "running">;
  remoteUpdatedAt?: string;
}

/**
 * Injects stateful V2 Tauri IPC + HTTP/WS transport mocks for Playwright E2E testing
 * across all 3 platforms (OpenClaw, Hermes Agent, n8n Nod) in both Local and Remote SSH modes.
 */
export async function injectV2IpcMocks(page: Page, scenario: V2MockScenario = {}): Promise<void> {
  await page.addInitScript((opts: V2MockScenario) => {
    const statusMap: Record<string, "not_installed" | "stopped" | "running"> = {
      "openclaw:local": opts.initialStatus?.["openclaw:local"] ?? "not_installed",
      "hermes:local": opts.initialStatus?.["hermes:local"] ?? "not_installed",
      "nod:local": opts.initialStatus?.["nod:local"] ?? "not_installed",
    };
    const configMap: Record<string, Record<string, unknown>> = {};
    const nodMessages: Array<{ id: string; role: string; text: string; createdAt: string }> = [];
    const savedKeys: Array<{ provider: string; apiKey: string; masked: string; source: string; updatedAt: string }> = [];
    const invoked: Array<{ cmd: string; args: unknown }> = [];
    (window as unknown as Record<string, unknown>).__V2_INVOKED__ = invoked;

    const maskKey = (k: string) =>
      k.length <= 8 ? "••••••••" : `${k.slice(0, 4)}••••${k.slice(-4)}`;

    const defaultPort = (platform: string) =>
      platform === "nod" ? 4310 : platform === "hermes" ? 8642 : 18789;
    const keyFor = (platform: string, remote: any) =>
      `${platform}:${remote?.ip ? remote.ip : "local"}`;

    // Stateful mock WebSocket for OpenClaw gateway chat (supports both on* and addEventListener)
    class MockWebSocket {
      static CONNECTING = 0;
      static OPEN = 1;
      static CLOSING = 2;
      static CLOSED = 3;
      readyState = 1;
      onopen: ((ev: unknown) => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      onclose: ((ev: unknown) => void) | null = null;
      onerror: ((ev: unknown) => void) | null = null;
      private listeners: Record<string, Array<(ev: any) => void>> = {};
      private messages: Array<{ id: string; role: string; text: string }> = [];

      constructor(public url: string) {
        setTimeout(() => {
          this.dispatch("open", {});
          this.emit({
            type: "event",
            event: "connect.challenge",
            payload: { nonce: "mock-nonce" },
          });
        }, 5);
      }

      addEventListener(type: string, fn: (ev: any) => void) {
        this.listeners[type] = this.listeners[type] || [];
        this.listeners[type].push(fn);
      }

      removeEventListener(type: string, fn: (ev: any) => void) {
        this.listeners[type] = (this.listeners[type] || []).filter((f) => f !== fn);
      }

      private dispatch(type: string, ev: any) {
        if (type === "open") this.onopen?.(ev);
        if (type === "message") this.onmessage?.(ev);
        if (type === "close") this.onclose?.(ev);
        if (type === "error") this.onerror?.(ev);
        for (const fn of this.listeners[type] || []) {
          fn(ev);
        }
      }

      emit(payload: unknown) {
        this.dispatch("message", { data: JSON.stringify(payload) });
      }

      send(raw: string) {
        const msg = JSON.parse(raw);
        const { id, method, params } = msg;
        if (method === "connect") {
          this.emit({ type: "res", id, ok: true, payload: { protocol: 3 } });
          return;
        }
        if (method === "agents.list") {
          this.emit({
            type: "res",
            id,
            ok: true,
            payload: { defaultId: "main", agents: [{ id: "main", name: "OpenClaw Agent" }] },
          });
          return;
        }
        if (method === "sessions.list") {
          this.emit({
            type: "res",
            id,
            ok: true,
            payload: { sessions: [{ key: "main", displayName: "OpenClaw Main", updatedAt: Date.now() }] },
          });
          return;
        }
        if (method === "chat.history") {
          this.emit({
            type: "res",
            id,
            ok: true,
            payload: { sessionKey: params?.sessionKey || "main", messages: this.messages },
          });
          return;
        }
        if (method === "chat.send") {
          const runId = `oc-run-${Date.now()}`;
          const text = params?.message || "";
          this.messages.push({ id: `u-${Date.now()}`, role: "user", text });
          this.emit({ type: "res", id, ok: true, payload: { runId } });
          setTimeout(() => {
            const reply = `OpenClaw reply to: ${text}`;
            this.messages.push({ id: `a-${Date.now()}`, role: "assistant", text: reply });
            this.emit({
              type: "event",
              event: "agent",
              payload: { runId, stream: "assistant", data: { text: reply } },
            });
            this.emit({
              type: "event",
              event: "chat",
              payload: { runId, sessionKey: params?.sessionKey || "main", state: "final" },
            });
          }, 25);
          return;
        }
        if (method === "sessions.reset") {
          this.messages = [];
          this.emit({ type: "res", id, ok: true, payload: {} });
          return;
        }
        this.emit({ type: "res", id, ok: true, payload: {} });
      }

      close() {
        this.readyState = 3;
        this.dispatch("close", { code: 1000, reason: "" });
      }
    }

    (window as unknown as Record<string, unknown>).WebSocket = MockWebSocket;

    // Mock HTTP fetch for Hermes API server (/health, /v1/models, /v1/runs, /v1/runs/:id/events)
    const originalFetch = window.fetch.bind(window);
    window.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.includes(":8642") || url.includes(":28789/v1") || url.includes(":28789/health")) {
        if (url.endsWith("/health")) {
          return new Response(JSON.stringify({ status: "ok", platform: "hermes-agent" }), { status: 200 });
        }
        if (url.endsWith("/models")) {
          return new Response(JSON.stringify({ data: [{ id: "hermes-agent", owned_by: "hermes" }] }), { status: 200 });
        }
        if (url.endsWith("/runs") && init?.method === "POST") {
          const parsed = init.body ? JSON.parse(String(init.body)) : {};
          (window as unknown as Record<string, unknown>).__LAST_HERMES_INPUT__ = parsed.input || "";
          return new Response(JSON.stringify({ run_id: "hermes-run-1", status: "started" }), { status: 202 });
        }
        if (url.includes("/runs/") && url.endsWith("/events")) {
          const lastInput = String((window as unknown as Record<string, unknown>).__LAST_HERMES_INPUT__ || "");
          const reply = `Hermes reply to: ${lastInput}`;
          const enc = new TextEncoder();
          const stream = new ReadableStream({
            start(controller) {
              controller.enqueue(enc.encode(`data: ${JSON.stringify({ event: "message.delta", run_id: "hermes-run-1", delta: reply })}\n\n`));
              controller.enqueue(enc.encode(`data: ${JSON.stringify({ event: "run.completed", run_id: "hermes-run-1", output: reply })}\n\n`));
              controller.close();
            },
          });
          return new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } });
        }
        if (url.endsWith("/stop")) {
          return new Response(JSON.stringify({ ok: true }), { status: 200 });
        }
      }
      return originalFetch(input, init);
    };

    const invoke = async (cmd: string, args: any = {}) => {
      invoked.push({ cmd, args });

      if (cmd === "test_ssh_connection") {
        return "connected";
      }
      if (cmd === "start_ssh_tunnel" || cmd === "stop_ssh_tunnel") {
        return "ok";
      }
      if (cmd === "verify_tunnel_connectivity") {
        return true;
      }
      if (cmd === "list_saved_provider_keys") {
        return [...savedKeys];
      }
      if (cmd === "save_provider_key") {
        const prov = String(args?.provider || "").toLowerCase();
        const secret = String(args?.apiKey || "").trim();
        const src = String(args?.source || "Clawnetes");
        if (prov && secret.length >= 8) {
          const idx = savedKeys.findIndex((k) => k.provider === prov && k.apiKey === secret);
          if (idx >= 0) savedKeys.splice(idx, 1);
          savedKeys.unshift({
            provider: prov,
            apiKey: secret,
            masked: maskKey(secret),
            source: src,
            updatedAt: new Date().toISOString(),
          });
        }
        return [...savedKeys];
      }
      if (cmd === "get_model_manifest") {
        return null;
      }
      if (cmd === "refresh_model_manifest") {
        return {
          manifest: {
            schemaVersion: 1,
            updatedAt: opts.remoteUpdatedAt || "2029-10-01T00:00:00Z",
            defaultModels: {
              anthropic: "anthropic/claude-sonnet-5-5",
              openai: "openai/gpt-6.3-astra",
              google: "google/gemini-4-neon",
              openrouter: "openrouter/anthropic/claude-sonnet-5.5",
              xai: "xai/grok-4.7",
              ollama: "ollama/llama3.2",
              lmstudio: "lmstudio/llama-3.2-3b-instruct",
              local: "local/custom",
            },
            platformProviders: {
              openclaw: ["anthropic", "openai", "google", "openrouter", "xai", "ollama", "lmstudio", "local"],
              hermes: ["anthropic", "openai", "google", "openrouter", "xai", "ollama", "lmstudio", "local"],
              nod: ["anthropic", "openai", "google", "openrouter", "xai", "ollama", "lmstudio", "local"],
            },
            providers: {
              anthropic: [
                { value: "anthropic/claude-fable-5-2", label: "Claude Fable 5.2", description: "2026-11 · 1M ctx · reasoning · tools" },
                { value: "anthropic/claude-haiku-5-5", label: "Claude Haiku 5.5", description: "2026-10 · 1M ctx · reasoning · tools" },
                { value: "anthropic/claude-sonnet-5-5", label: "Claude Sonnet 5.5", description: "2026-09 · 1M ctx · reasoning · tools" },
                { value: "anthropic/claude-opus-5-5", label: "Claude Opus 5.5", description: "2026-09 · 1M ctx · reasoning · tools" },
                { value: "anthropic/claude-opus-5", label: "Claude Opus 5", description: "2026-07 · 1M ctx · reasoning · tools" },
                { value: "anthropic/claude-sonnet-5", label: "Claude Sonnet 5", description: "2026-06 · 1M ctx · reasoning · tools" },
                { value: "anthropic/claude-opus-4-6", label: "Claude Opus 4.6", description: "2026-02 · 1M ctx · reasoning · tools" },
              ],
              openai: [
                { value: "openai/gpt-6.3-astra", label: "GPT-6.3 Astra", description: "2026-12 · 1M ctx · reasoning · tools" },
                { value: "openai/gpt-6.2-sol", label: "GPT-6.2 Sol", description: "2026-11 · 1M ctx · reasoning · tools" },
                { value: "openai/gpt-6.2-astra", label: "GPT-6.2 Astra", description: "2026-11 · 1M ctx · reasoning · tools" },
                { value: "openai/gpt-6.1-terra", label: "GPT-6.1 Terra", description: "2026-10 · 1M ctx · reasoning · tools" },
                { value: "openai/gpt-5.4", label: "GPT-5.4", description: "2026-03 · 1M ctx · reasoning · tools" },
              ],
              google: [
                { value: "google/gemini-4-neon", label: "Gemini 4 Neon", description: "2026-11 · 1M ctx · reasoning · tools" },
                { value: "google/gemini-4-hydrogen", label: "Gemini 4 Hydrogen", description: "2026-11 · 1M ctx · reasoning · tools" },
                { value: "google/gemini-4-carbon", label: "Gemini 4 Carbon", description: "2026-11 · 1M ctx · reasoning · tools" },
                { value: "google/gemini-flash-latest", label: "Gemini Flash Latest", description: "2026-09 · 1M ctx · reasoning · tools" },
                { value: "google/gemini-3.8-flash", label: "Gemini 3.8 Flash", description: "2026-09 · 1M ctx · reasoning · tools" },
                { value: "google/gemini-3.6-flash", label: "Gemini 3.6 Flash", description: "2026-07 · 1M ctx · reasoning · tools" },
                { value: "google/gemini-3.1-pro-preview", label: "Gemini 3.1 Pro Preview", description: "2026-02 · 1M ctx · reasoning · tools" },
              ],
              openrouter: [
                { value: "openrouter/anthropic/claude-sonnet-5.5", label: "Claude Sonnet 5.5", description: "2026-09 · 1M ctx · reasoning · tools" },
                { value: "openrouter/openai/gpt-6.3-astra", label: "GPT-6.3 Astra", description: "2026-12 · 1M ctx · reasoning · tools" },
                { value: "openrouter/google/gemini-4-neon", label: "Gemini 4 Neon", description: "2026-11 · 1M ctx · reasoning · tools" },
              ],
              xai: [
                { value: "xai/grok-4.7", label: "Grok 4.7", description: "2026-09 · 500k ctx · reasoning · tools" },
                { value: "xai/grok-4.6", label: "Grok 4.6", description: "2026-08 · 500k ctx · reasoning · tools" },
              ],
              ollama: [{ value: "ollama/llama3.2", label: "Llama 3.2", description: "Local" }],
              lmstudio: [{ value: "lmstudio/llama-3.2-3b-instruct", label: "Llama 3.2", description: "Local" }],
              local: [{ value: "local/custom", label: "Custom", description: "Local" }],
            },
          },
          source: "remote",
          refreshed: true,
          remoteUrl: "https://models.dev/api.json",
        };
      }

      if (cmd === "env_inspect") {
        const platform = args?.platform || "openclaw";
        const k = keyFor(platform, args?.remote);
        const st = statusMap[k] || "not_installed";
        const port = defaultPort(platform);
        const isRemote = Boolean(args?.remote?.ip);
        return {
          platform,
          target: isRemote ? "cloud" : "local",
          serviceStatus: st,
          installed: st !== "not_installed",
          version: st === "not_installed" ? "Not installed" : platform === "nod" ? "v0.11.1" : platform === "hermes" ? "v1.0.7" : "2026.12.15",
          prereqs:
            platform === "nod"
              ? [
                  { id: "docker", label: "Docker Engine", ok: true, severity: "required", detail: "Engine 29.5.2 running", fixAction: null },
                  { id: "compose", label: "Docker Compose v2", ok: true, severity: "required", detail: "v2.40.0", fixAction: null },
                  { id: "docker_ram", label: "Docker VM Memory (6+ GiB recommended)", ok: true, severity: "recommended", detail: "8.0 GiB allocated", fixAction: null },
                ]
              : [
                  { id: "node", label: "Node.js 24.16+ / 26.1+", ok: true, severity: "required", detail: "v24.16.0 (supported)", fixAction: null },
                  { id: "git", label: "Git", ok: true, severity: "recommended", detail: "git version 2.45", fixAction: null },
                ],
          readyToInstall: true,
          config: configMap[k] || (st !== "not_installed" ? { provider: "anthropic", model: "anthropic/claude-opus-4-6", gateway_port: port } : null),
          dashboardUrl: st !== "not_installed" ? (isRemote ? (platform === "hermes" ? "http://127.0.0.1:28789/v1" : "http://127.0.0.1:28789") : (platform === "hermes" ? `http://127.0.0.1:${port}/v1` : `http://127.0.0.1:${port}`)) : null,
          tunnelActive: isRemote && st === "running",
          statusDetail:
            st === "stopped"
              ? `${platform === "nod" ? "n8n Nod" : platform === "hermes" ? "Hermes Agent" : "OpenClaw"} is stopped on port ${port}.`
              : null,
          inspectDurationMs: 12,
        };
      }

      if (cmd === "env_install") {
        const k = keyFor(args?.platform, args?.remote);
        statusMap[k] = "stopped";
        return "installed";
      }

      if (cmd === "env_configure") {
        const k = keyFor(args?.platform, args?.remote);
        configMap[k] = args?.config || {};
        return "configured";
      }

      if (cmd === "env_service") {
        const k = keyFor(args?.platform, args?.remote);
        statusMap[k] = args?.action === "stop" ? "stopped" : "running";
        return `${args?.action} ok`;
      }

      if (cmd === "env_maintenance") {
        const k = keyFor(args?.platform, args?.remote);
        if (args?.action === "uninstall") statusMap[k] = "not_installed";
        return `${args?.action} completed`;
      }

      if (cmd === "prepare_platform_chat_bootstrap") {
        const platform = args?.platform || "openclaw";
        const isRemote = Boolean(args?.remote?.ip);
        const port = defaultPort(platform);
        const accessPort = isRemote ? 28789 : port;
        if (platform === "hermes") {
          return {
            wsUrl: "",
            authToken: "hermes-secret-key",
            targetEnvironment: isRemote ? "cloud" : "local",
            gatewayPort: port,
            tunnelActive: isRemote,
            openClawVersion: "Hermes Agent v1.0.7",
            platform: "hermes",
            chatTransport: "hermes-api",
            apiBaseUrl: `http://127.0.0.1:${accessPort}/v1`,
            apiKey: "hermes-secret-key",
            supportsRuns: true,
            supportsAgentDiscovery: false,
          };
        }
        if (platform === "nod") {
          return {
            wsUrl: "",
            authToken: "nod-secret-token",
            targetEnvironment: isRemote ? "cloud" : "local",
            gatewayPort: port,
            tunnelActive: isRemote,
            openClawVersion: "v0.11.1",
            platform: "nod",
            chatTransport: "nod-api",
            apiBaseUrl: `http://127.0.0.1:${accessPort}`,
            apiKey: "nod-secret-token",
            supportsRuns: false,
            supportsAgentDiscovery: true,
          };
        }
        return {
          wsUrl: `ws://127.0.0.1:${accessPort}`,
          authToken: "openclaw-token",
          targetEnvironment: isRemote ? "cloud" : "local",
          gatewayPort: port,
          tunnelActive: isRemote,
          openClawVersion: "2026.12.15",
          platform: "openclaw",
          chatTransport: "openclaw-gateway",
          supportsRuns: false,
          supportsAgentDiscovery: true,
        };
      }

      if (cmd === "nod_api_request") {
        const path = args?.path || "";
        const method = args?.method || "GET";
        if (path === "/api/health") return { ok: true };
        if (path === "/api/state") return { bots: [{ id: "ops-bot", name: "Ops Bot" }] };
        if (path === "/api/messages" && method === "GET") {
          return { messages: nodMessages };
        }
        if (path === "/api/messages" && method === "POST") {
          const txt = args?.body?.text || "";
          if (txt === "/clear") {
            nodMessages.length = 0;
            return { ok: true };
          }
          nodMessages.push({ id: `nu-${Date.now()}`, role: "user", text: txt, createdAt: new Date().toISOString() });
          nodMessages.push({
            id: `na-${Date.now() + 1}`,
            role: "assistant",
            text: `n8n Nod reply to: ${txt}`,
            createdAt: new Date().toISOString(),
          });
          return { turn: { id: `nod-turn-${Date.now()}`, status: "completed" } };
        }
        if (path === "/api/thread/stop") return { ok: true };
        return { ok: true };
      }

      if (cmd === "read_workspace_files") {
        return { identity: "# Identity", user: "# User", soul: "# Soul" };
      }
      return null;
    };

    let nextCb = 1;
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      value: {
        invoke,
        transformCallback(cb: unknown) {
          const id = nextCb++;
          (window as unknown as Record<string, unknown>)[`__cb_${id}`] = cb;
          return id;
        },
        unregisterCallback(id: number) {
          delete (window as unknown as Record<string, unknown>)[`__cb_${id}`];
        },
        convertFileSrc: (p: string) => p,
      },
      writable: true,
      configurable: true,
    });
  }, scenario);
}
