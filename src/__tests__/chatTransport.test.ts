import { beforeEach, describe, expect, it, vi } from "vitest";
import { createChatTransportClient } from "../lib/chatTransport";
import { HermesChatTransport } from "../lib/hermesChatTransport";
import { NodChatTransport } from "../lib/nodChatTransport";

describe("createChatTransportClient", () => {
  it("creates a Hermes transport when the bootstrap uses hermes-api", () => {
    const client = createChatTransportClient({
      wsUrl: "",
      authToken: "hermes-key",
      targetEnvironment: "local",
      gatewayPort: 8642,
      tunnelActive: false,
      openClawVersion: "Hermes Agent",
      platform: "hermes",
      chatTransport: "hermes-api",
      apiBaseUrl: "http://127.0.0.1:8642/v1",
      apiKey: "hermes-key",
      supportsRuns: true,
      supportsAgentDiscovery: false,
    });

    expect(client).toBeInstanceOf(HermesChatTransport);
  });
});

describe("HermesChatTransport", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("connects over the Hermes health endpoint, discovers a default agent, and streams run events", async () => {
    const fetchMock = vi.fn();
    const encoder = new TextEncoder();

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ status: "ok", platform: "hermes-agent" }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({
        object: "list",
        data: [{ id: "hermes-agent", owned_by: "hermes" }],
      }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ run_id: "run-123", status: "started" }), {
        status: 202,
        headers: { "Content-Type": "application/json" },
      }),
    );

    fetchMock.mockResolvedValueOnce(
      new Response(
        new ReadableStream({
          start(controller) {
            controller.enqueue(encoder.encode("data: {\"event\":\"message.delta\",\"run_id\":\"run-123\",\"delta\":\"Hello\"}\n\n"));
            controller.enqueue(encoder.encode("data: {\"event\":\"run.completed\",\"run_id\":\"run-123\",\"output\":\"Hello from Hermes\"}\n\n"));
            controller.close();
          },
        }),
        {
          status: 200,
          headers: { "Content-Type": "text/event-stream" },
        },
      ),
    );

    vi.stubGlobal("fetch", fetchMock);

    const transport = new HermesChatTransport({
      wsUrl: "",
      authToken: "hermes-key",
      targetEnvironment: "local",
      gatewayPort: 8642,
      tunnelActive: false,
      openClawVersion: "Hermes Agent",
      platform: "hermes",
      chatTransport: "hermes-api",
      apiBaseUrl: "http://127.0.0.1:8642/v1",
      apiKey: "hermes-key",
      supportsRuns: true,
      supportsAgentDiscovery: false,
    });

    const states: string[] = [];
    const deltas: string[] = [];
    const chatStates: string[] = [];

    transport.onStateChange = (state) => {
      states.push(state.status);
    };
    transport.onAgentEvent = (event) => {
      if (typeof event.data.text === "string") {
        deltas.push(event.data.text);
      }
    };
    transport.onChatEvent = (event) => {
      if (event.state) {
        chatStates.push(event.state);
      }
    };

    await transport.connect();

    const agents = await transport.listAgents();
    expect(agents.defaultId).toBe("hermes-agent");
    expect(agents.agents).toEqual([{ id: "hermes-agent", name: "hermes-agent" }]);

    const result = await transport.sendChat("main", "Hello Hermes");
    expect(result).toEqual({ runId: "run-123" });

    await Promise.resolve();
    await Promise.resolve();

    const history = await transport.loadHistory("main");

    expect(states).toContain("connected");
    expect(deltas).toContain("Hello");
    expect(chatStates).toContain("final");
    expect(history.messages).toEqual([
      { role: "user", text: "Hello Hermes" },
      { role: "assistant", text: "Hello from Hermes" },
    ]);
    expect(fetchMock).toHaveBeenCalledWith(
      "http://127.0.0.1:8642/health",
      expect.objectContaining({
        headers: expect.objectContaining({
          Authorization: "Bearer hermes-key",
        }),
      }),
    );
  });
});

describe("NodChatTransport live external sync", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("automatically syncs messages continued in n8n Nod Web UI on window focus and background polling", async () => {
    const serverMessages: Array<{ id: string; role: "user" | "assistant"; text: string; createdAt: string }> = [
      { id: "m1", role: "user", text: "Started in Clawnetes", createdAt: "2026-12-18T15:00:00Z" },
      { id: "m2", role: "assistant", text: "Initial reply", createdAt: "2026-12-18T15:00:01Z" },
    ];

    const fetchMock = vi.fn().mockImplementation((url: string) => {
      if (url.endsWith("/api/health")) {
        return Promise.resolve(new Response(JSON.stringify({ ok: true }), { status: 200 }));
      }
      if (url.endsWith("/api/messages")) {
        return Promise.resolve(new Response(JSON.stringify({ messages: [...serverMessages], hasMore: false }), { status: 200 }));
      }
      return Promise.resolve(new Response("{}", { status: 200 }));
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new NodChatTransport({
      wsUrl: "",
      authToken: "nod-tok",
      targetEnvironment: "local",
      gatewayPort: 4310,
      tunnelActive: false,
      openClawVersion: "n8n Nod",
      platform: "nod",
      chatTransport: "nod-api",
      apiBaseUrl: "http://127.0.0.1:4310",
      apiKey: "nod-tok",
      supportsRuns: false,
      supportsAgentDiscovery: true,
    });

    const syncedUpdates: Array<Array<Record<string, unknown>>> = [];
    transport.onHistoryUpdated = (_sessionKey, messages) => {
      syncedUpdates.push(messages);
    };

    await transport.connect();
    await transport.loadHistory("nod");
    expect(syncedUpdates).toHaveLength(0);

    // Simulate user continuing conversation in n8n Nod Web UI
    serverMessages.push(
      { id: "m3", role: "user", text: "Continued in Nod Web UI", createdAt: "2026-12-18T15:01:00Z" },
      { id: "m4", role: "assistant", text: "Reply from Nod Web UI", createdAt: "2026-12-18T15:01:02Z" },
    );

    // Returning focus to Clawnetes window immediately syncs the new messages
    window.dispatchEvent(new Event("focus"));
    await vi.waitFor(() => {
      expect(syncedUpdates).toHaveLength(1);
    });
    expect(syncedUpdates[0].map((m) => m.text)).toEqual([
      "Started in Clawnetes",
      "Initial reply",
      "Continued in Nod Web UI",
      "Reply from Nod Web UI",
    ]);

    // No-op poll when nothing changed should not emit duplicate updates
    const changed = await transport.syncExternalMessages();
    expect(changed).toBe(false);
    expect(syncedUpdates).toHaveLength(1);

    transport.disconnect();
  });
});
