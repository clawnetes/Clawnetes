import { useEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import PlatformMark from "../../components/PlatformMark";
import Select from "../../components/Select";
import {
  IconAlert,
  IconCopy,
  IconExternal,
  IconPlay,
  IconRefresh,
  IconSend,
  IconSettings,
  IconSliders,
  IconStop,
  IconTerminal,
} from "../../components/icons/Icons";
import { getPlatform, getPlatformStatusCopy } from "../../core/platforms";
import type {
  ChatMessage,
  EnvironmentInspection,
  SavedEnvironment,
  ServiceStatus,
} from "../../core/types";
import type { GatewayChatAgent } from "../../lib/gatewayChat";

interface WorkspaceViewProps {
  env: SavedEnvironment;
  inspection: EnvironmentInspection | null;
  inspecting: boolean;
  connectionStatus: "disconnected" | "connecting" | "connected" | "error";
  connectionError: string | null;
  agents: GatewayChatAgent[];
  activeAgentId: string;
  messages: ChatMessage[];
  generating: boolean;
  startingService: boolean;
  serviceLogs: string[];
  resolvedTheme: "light" | "dark";
  onSelectAgent: (agentId: string) => void;
  onSendMessage: (text: string) => void;
  onStopGeneration: () => void;
  onResetChat: () => void;
  onStartService: () => void;
  onRetryConnect: () => void;
  onOpenSetup: () => void;
  onOpenInspector: () => void;
  onOpenDashboard: (url: string) => void;
}

export default function WorkspaceView({
  env,
  inspection,
  inspecting,
  connectionStatus,
  connectionError,
  agents,
  activeAgentId,
  messages,
  generating,
  startingService,
  serviceLogs,
  resolvedTheme,
  onSelectAgent,
  onSendMessage,
  onStopGeneration,
  onResetChat,
  onStartService,
  onRetryConnect,
  onOpenSetup,
  onOpenInspector,
  onOpenDashboard,
}: WorkspaceViewProps) {
  const [input, setInput] = useState("");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const bottomRef = useRef<HTMLDivElement | null>(null);
  const platform = getPlatform(env.platform);

  const effectiveStatus: ServiceStatus = startingService
    ? "starting"
    : inspection?.serviceStatus === "not_installed"
      ? "not_installed"
      : inspection?.serviceStatus === "stopped"
        ? "stopped"
        : connectionStatus === "error"
          ? "error"
          : connectionStatus === "connected" || inspection?.serviceStatus === "running"
            ? "running"
            : "stopped";

  const activeModel =
    typeof inspection?.config?.model === "string" && inspection.config.model.trim()
      ? inspection.config.model.trim()
      : null;

  const port =
    typeof inspection?.config?.gateway_port === "number"
      ? inspection.config.gateway_port
      : platform.defaultPort;

  const canChat = effectiveStatus === "running" && connectionStatus === "connected";

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages.length, generating]);

  function handleSubmit() {
    const trimmed = input.trim();
    if (!trimmed || !canChat || generating) return;
    setInput("");
    onSendMessage(trimmed);
  }

  function handleCopy(id: string, text: string) {
    navigator.clipboard?.writeText(text).catch(() => {});
    setCopiedId(id);
    window.setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1500);
  }

  const badgeStyle =
    effectiveStatus === "running" && connectionStatus === "connected"
      ? { bg: "var(--status-running-soft)", fg: "var(--status-running)", label: "Connected" }
      : effectiveStatus === "starting" || connectionStatus === "connecting" || inspecting
        ? { bg: "var(--status-stopped-soft)", fg: "var(--status-stopped)", label: startingService ? "Starting..." : "Connecting..." }
        : effectiveStatus === "not_installed"
          ? { bg: "var(--status-idle-soft)", fg: "var(--text-muted)", label: "Not installed" }
          : effectiveStatus === "stopped"
            ? { bg: "var(--status-stopped-soft)", fg: "var(--status-stopped)", label: "Stopped" }
            : { bg: "var(--status-error-soft)", fg: "var(--status-error)", label: "Offline" };

  const statusCopy = getPlatformStatusCopy(env.platform, effectiveStatus, port);

  return (
    <main
      data-testid="v2-workspace"
      className="flex-1 min-w-0 h-full flex flex-col"
      style={{ background: "var(--bg-canvas)" }}
    >
      {/* Crisp Header */}
      <header
        className="h-[54px] shrink-0 px-5 border-b flex items-center justify-between gap-3"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        <div className="flex items-center gap-2.5 min-w-0">
          <PlatformMark platform={env.platform} size={22} resolvedTheme={resolvedTheme} />
          <div className="min-w-0 flex items-center gap-2">
            {agents.length > 1 ? (
              <Select
                testId="agent-selector"
                ariaLabel="Active agent"
                size="sm"
                searchable={false}
                value={activeAgentId}
                options={agents.map((a) => ({ value: a.id, label: a.name || a.id }))}
                onChange={onSelectAgent}
                className="max-w-[210px]"
              />
            ) : (
              <h1
                data-testid="workspace-title"
                className="text-[14px] font-semibold m-0 truncate"
                style={{ color: "var(--text-primary)" }}
              >
                {agents[0]?.name || platform.name}
              </h1>
            )}

            {activeModel && (
              <button
                type="button"
                onClick={onOpenInspector}
                className="text-[11.5px] px-2 py-0.5 rounded-full border cursor-pointer truncate max-w-[240px]"
                style={{
                  background: "var(--bg-surface)",
                  borderColor: "var(--border-subtle)",
                  color: "var(--text-secondary)",
                }}
                title="Change model in Settings"
              >
                {activeModel}
              </button>
            )}

            <span
              data-testid="workspace-status-pill"
              className="inline-flex items-center gap-1.5 text-[11.5px] font-medium px-2 py-0.5 rounded-full shrink-0"
              style={{ background: badgeStyle.bg, color: badgeStyle.fg }}
            >
              <span className="w-1.5 h-1.5 rounded-full" style={{ background: badgeStyle.fg }} />
              {badgeStyle.label}
            </span>

            {inspection && inspection.inspectDurationMs > 0 && (
              <span
                className="text-[11px] tabular-nums hidden sm:inline"
                style={{ color: "var(--text-muted)" }}
                title="Last environment check duration"
              >
                {inspection.inspectDurationMs}ms
              </span>
            )}
          </div>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          {platform.capabilities.webDashboard && inspection?.dashboardUrl && effectiveStatus === "running" && (
            <button
              type="button"
              data-testid="btn-open-web-ui"
              onClick={() => onOpenDashboard(inspection.dashboardUrl!)}
              className="v2-btn-ghost"
            >
              <IconExternal size={14} />
              <span>Web UI</span>
            </button>
          )}
          {canChat && (
            <button
              type="button"
              data-testid="btn-reset-chat"
              onClick={onResetChat}
              className="v2-btn-ghost"
              title="Reset active conversation"
            >
              <IconRefresh size={14} />
              <span>Reset</span>
            </button>
          )}
          <button
            type="button"
            data-testid="btn-header-reconnect"
            onClick={onRetryConnect}
            className="v2-btn-secondary"
            style={{ height: 32, padding: "0 0.7rem" }}
          >
            <IconRefresh size={13} />
            <span>Refresh</span>
          </button>
        </div>
      </header>

      {/* Main Content Stage */}
      <div className="flex-1 min-h-0 overflow-y-auto px-5 py-6">
        {effectiveStatus !== "running" || connectionStatus !== "connected" ? (
          <div className="max-w-[540px] mx-auto my-8" data-testid="workspace-state-card">
            <div
              className="rounded-xl p-6 border"
              style={{
                background: "var(--bg-surface)",
                borderColor: "var(--border-subtle)",
              }}
            >
              <div className="flex items-start gap-3.5">
                <PlatformMark platform={env.platform} size={36} resolvedTheme={resolvedTheme} />
                <div className="min-w-0 flex-1">
                  <h2
                    data-testid="state-card-title"
                    className="text-[16px] font-semibold m-0 mb-1"
                    style={{ color: "var(--text-primary)" }}
                  >
                    {statusCopy.title}
                  </h2>
                  <p className="text-[13px] m-0 leading-relaxed" style={{ color: "var(--text-secondary)" }}>
                    {inspection?.statusDetail || statusCopy.subtitle}
                  </p>
                </div>
              </div>

              {connectionError && effectiveStatus === "error" && (
                <div
                  data-testid="state-card-error"
                  className="mt-4 rounded-lg px-3 py-2.5 text-[12px] font-mono-code border flex items-start gap-2"
                  style={{
                    background: "var(--status-error-soft)",
                    borderColor: "rgba(239, 68, 68, 0.25)",
                    color: "var(--text-primary)",
                    wordBreak: "break-word",
                  }}
                >
                  <IconAlert size={14} className="shrink-0 mt-0.5" style={{ color: "var(--status-error)" }} />
                  <span>{connectionError}</span>
                </div>
              )}

              <div className="mt-5 flex flex-wrap items-center gap-2">
                {effectiveStatus === "not_installed" ? (
                  <button
                    type="button"
                    data-testid="btn-state-setup"
                    onClick={onOpenSetup}
                    className="v2-btn-primary"
                  >
                    <IconSliders size={14} />
                    <span>Set up {platform.name}</span>
                  </button>
                ) : (
                  <>
                    <button
                      type="button"
                      data-testid="btn-state-start-service"
                      onClick={onStartService}
                      disabled={startingService}
                      className="v2-btn-primary"
                    >
                      <IconPlay size={13} />
                      <span>{startingService ? `Starting ${platform.name}...` : `Start ${platform.name}`}</span>
                    </button>
                    <button
                      type="button"
                      data-testid="btn-state-retry"
                      onClick={onRetryConnect}
                      disabled={startingService}
                      className="v2-btn-secondary"
                    >
                      <IconRefresh size={13} />
                      <span>Retry connection</span>
                    </button>
                    <button
                      type="button"
                      data-testid="btn-state-open-setup"
                      onClick={onOpenSetup}
                      disabled={startingService}
                      className="v2-btn-ghost"
                    >
                      <IconSettings size={13} />
                      <span>Configure</span>
                    </button>
                  </>
                )}
              </div>

              {(startingService || serviceLogs.length > 0) && (
                <div className="mt-4">
                  <div className="flex items-center gap-1.5 text-[11.5px] font-medium mb-1.5" style={{ color: "var(--text-muted)" }}>
                    <IconTerminal size={12} />
                    <span>Live output</span>
                  </div>
                  <div className="v2-terminal max-h-[200px]" data-testid="service-live-logs">
                    {serviceLogs.length > 0 ? serviceLogs.join("\n") : `Starting ${platform.name}...`}
                  </div>
                </div>
              )}
            </div>
          </div>
        ) : messages.length === 0 ? (
          <div className="max-w-[640px] mx-auto my-12" data-testid="workspace-empty-chat">
            <div className="flex items-center gap-3 mb-4">
              <PlatformMark platform={env.platform} size={32} resolvedTheme={resolvedTheme} />
              <div>
                <h2 className="text-[16px] font-semibold m-0" style={{ color: "var(--text-primary)" }}>
                  Ready with {platform.name}
                </h2>
                <p className="text-[12.5px] m-0" style={{ color: "var(--text-secondary)" }}>
                  {env.type === "cloud" ? `Connected via SSH tunnel to ${env.name}` : `Running locally on port ${port}`}
                </p>
              </div>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5 mt-5">
              {platform.starterPrompts.map((prompt) => (
                <button
                  key={prompt}
                  type="button"
                  onClick={() => onSendMessage(prompt)}
                  className="p-3 rounded-xl border text-left text-[12.5px] leading-snug cursor-pointer transition-colors"
                  style={{
                    background: "var(--bg-surface)",
                    borderColor: "var(--border-subtle)",
                    color: "var(--text-secondary)",
                  }}
                >
                  {prompt}
                </button>
              ))}
            </div>
          </div>
        ) : (
          <div className="max-w-[740px] mx-auto space-y-5" data-testid="chat-transcript">
            {messages.map((msg) => (
              <div
                key={msg.id}
                data-testid={`chat-msg-${msg.role}`}
                className={msg.role === "user" ? "flex justify-end" : "flex justify-start"}
              >
                {msg.role === "user" ? (
                  <div
                    className="max-w-[78%] rounded-2xl px-4 py-2.5 text-[13.5px] leading-relaxed"
                    style={{
                      background: "var(--bg-surface-active)",
                      color: "var(--text-primary)",
                    }}
                  >
                    {msg.text}
                  </div>
                ) : (
                  <div className="w-full min-w-0 group">
                    <div className="flex items-center justify-between mb-1">
                      <span className="text-[11.5px] font-medium" style={{ color: "var(--text-muted)" }}>
                        {agents.find((a) => a.id === activeAgentId)?.name || platform.name}
                      </span>
                      <button
                        type="button"
                        onClick={() => handleCopy(msg.id, msg.text)}
                        className="v2-btn-ghost h-6 px-1.5 text-[11px] opacity-0 group-hover:opacity-100 focus:opacity-100 transition-opacity"
                      >
                        <IconCopy size={12} />
                        <span>{copiedId === msg.id ? "Copied" : "Copy"}</span>
                      </button>
                    </div>
                    <div className="v2-prose text-[13.5px]">
                      <ReactMarkdown remarkPlugins={[remarkGfm]}>{msg.text}</ReactMarkdown>
                    </div>
                  </div>
                )}
              </div>
            ))}
            {generating && (
              <div className="text-[12px]" style={{ color: "var(--text-muted)" }} data-testid="chat-generating">
                {platform.name} is working...
              </div>
            )}
            <div ref={bottomRef} />
          </div>
        )}
      </div>

      {/* Composer Dock */}
      <div className="shrink-0 px-5 pb-4 pt-2">
        <div className="max-w-[740px] mx-auto">
          <div
            className="rounded-xl border flex items-end gap-2 p-2 transition-colors"
            style={{
              background: "var(--bg-input)",
              borderColor: canChat ? "var(--border-strong)" : "var(--border-subtle)",
            }}
          >
            <textarea
              data-testid="chat-composer"
              aria-label={`Message ${platform.name}`}
              rows={1}
              value={input}
              disabled={!canChat}
              placeholder={
                canChat
                  ? `Message ${platform.name} (Enter to send, Shift+Enter for newline)`
                  : `Start ${platform.name} to begin chatting`
              }
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  handleSubmit();
                }
              }}
              className="flex-1 resize-none bg-transparent border-0 text-[13.5px] px-2 py-1.5 max-h-[160px] focus:outline-none"
              style={{ color: "var(--text-primary)" }}
            />
            {generating ? (
              <button
                type="button"
                data-testid="chat-stop"
                onClick={onStopGeneration}
                className="v2-btn-secondary shrink-0"
                style={{ height: 34, width: 34, padding: 0 }}
                title="Stop response"
              >
                <IconStop size={13} />
              </button>
            ) : (
              <button
                type="button"
                data-testid="chat-send"
                onClick={handleSubmit}
                disabled={!canChat || !input.trim()}
                className="v2-btn-primary shrink-0"
                style={{ height: 34, width: 34, padding: 0 }}
                title="Send message"
              >
                <IconSend size={14} />
              </button>
            )}
          </div>
        </div>
      </div>
    </main>
  );
}
