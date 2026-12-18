import { useEffect, useRef, useState } from "react";
import PlatformMark from "../../components/PlatformMark";
import {
  IconChevronDown,
  IconLaptop,
  IconMessage,
  IconMonitor,
  IconMoon,
  IconPlus,
  IconSearch,
  IconServer,
  IconSettings,
  IconSliders,
  IconSun,
} from "../../components/icons/Icons";
import { getPlatform, PLATFORM_LIST } from "../../core/platforms";
import type {
  AgentPlatform,
  AppView,
  ChatThread,
  SavedEnvironment,
  ServiceStatus,
  ThemePreference,
} from "../../core/types";

interface SidebarProps {
  environments: SavedEnvironment[];
  activeEnv: SavedEnvironment;
  statusByEnvId: Record<string, ServiceStatus>;
  threads: ChatThread[];
  activeThreadKey: string;
  view: AppView;
  theme: ThemePreference;
  resolvedTheme: "light" | "dark";
  inspectorOpen: boolean;
  onSelectEnvironment: (envId: string) => void;
  onAddEnvironment: (platform?: AgentPlatform) => void;
  onNewChat: () => void;
  onSelectThread: (threadKey: string) => void;
  onOpenSetup: () => void;
  onToggleInspector: () => void;
  onOpenPalette: () => void;
  onChangeTheme: (theme: ThemePreference) => void;
}

function statusDotColor(status?: ServiceStatus): string {
  switch (status) {
    case "running":
      return "var(--status-running)";
    case "stopped":
    case "starting":
      return "var(--status-stopped)";
    case "error":
      return "var(--status-error)";
    default:
      return "var(--status-idle)";
  }
}

export default function Sidebar({
  environments,
  activeEnv,
  statusByEnvId,
  threads,
  activeThreadKey,
  view,
  theme,
  resolvedTheme,
  inspectorOpen,
  onSelectEnvironment,
  onAddEnvironment,
  onNewChat,
  onSelectThread,
  onOpenSetup,
  onToggleInspector,
  onOpenPalette,
  onChangeTheme,
}: SidebarProps) {
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const switcherRef = useRef<HTMLDivElement | null>(null);
  const activePlatform = getPlatform(activeEnv.platform);
  const activeStatus = statusByEnvId[activeEnv.id];

  useEffect(() => {
    if (!switcherOpen) return;
    const onPointerDown = (ev: MouseEvent) => {
      if (switcherRef.current && !switcherRef.current.contains(ev.target as Node)) {
        setSwitcherOpen(false);
      }
    };
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        setSwitcherOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [switcherOpen]);

  return (
    <aside
      data-testid="v2-sidebar"
      className="w-[260px] shrink-0 h-full flex flex-col border-r select-none"
      style={{
        background: "var(--bg-sidebar)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* Top: Brand + Environment Switcher */}
      <div className="p-3 border-b" style={{ borderColor: "var(--border-subtle)" }}>
        <div className="flex items-center justify-between mb-2.5 px-1">
          <span className="text-[13px] font-semibold tracking-tight" style={{ color: "var(--text-primary)" }}>
            Clawnetes
          </span>
          <button
            type="button"
            data-testid="btn-open-palette"
            onClick={onOpenPalette}
            className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[11px] border cursor-pointer"
            style={{
              borderColor: "var(--border-subtle)",
              background: "var(--bg-surface)",
              color: "var(--text-muted)",
            }}
            title="Quick switcher (Cmd+K)"
          >
            <IconSearch size={11} />
            <span className="tabular-nums">⌘K</span>
          </button>
        </div>

        <div className="relative" ref={switcherRef}>
          <button
            type="button"
            data-testid="env-switcher-trigger"
            onClick={() => setSwitcherOpen((open) => !open)}
            className="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-lg border text-left cursor-pointer transition-colors"
            style={{
              background: "var(--bg-surface)",
              borderColor: switcherOpen ? "var(--border-strong)" : "var(--border-subtle)",
            }}
          >
            <PlatformMark platform={activeEnv.platform} size={22} resolvedTheme={resolvedTheme} />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5">
                <span
                  data-testid="active-platform-label"
                  className="text-[13px] font-medium truncate"
                  style={{ color: "var(--text-primary)" }}
                >
                  {activePlatform.name}
                </span>
                <span
                  className="w-2 h-2 rounded-full shrink-0"
                  style={{ background: statusDotColor(activeStatus) }}
                  aria-label={`Status: ${activeStatus || "unknown"}`}
                />
              </div>
              <div className="flex items-center gap-1 text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
                {activeEnv.type === "cloud" ? <IconServer size={11} /> : <IconLaptop size={11} />}
                <span className="truncate">{activeEnv.name}</span>
              </div>
            </div>
            <IconChevronDown size={14} style={{ color: "var(--text-muted)" }} />
          </button>

          {switcherOpen && (
            <div
              data-testid="env-switcher-menu"
              className="absolute left-0 right-0 mt-1.5 rounded-xl p-1.5 z-50 max-h-[340px] overflow-y-auto border"
              style={{
                background: "var(--bg-surface)",
                borderColor: "var(--border-strong)",
                boxShadow: "var(--shadow-popover)",
              }}
            >
              {PLATFORM_LIST.map((plat) => {
                const group = environments.filter((e) => e.platform === plat.id);
                return (
                  <div key={plat.id} className="mb-1.5 last:mb-0">
                    <div
                      className="px-2 py-1 text-[11px] font-medium flex items-center justify-between"
                      style={{ color: "var(--text-muted)" }}
                    >
                      <span>{plat.name}</span>
                      <button
                        type="button"
                        data-testid={`env-add-${plat.id}`}
                        onClick={() => {
                          setSwitcherOpen(false);
                          onAddEnvironment(plat.id);
                        }}
                        className="inline-flex items-center gap-0.5 text-[11px] hover:underline cursor-pointer bg-transparent border-0"
                        style={{ color: "var(--text-secondary)" }}
                      >
                        <IconPlus size={11} />
                        Add
                      </button>
                    </div>
                    {group.map((env) => {
                      const selected = env.id === activeEnv.id;
                      const st = statusByEnvId[env.id];
                      return (
                        <button
                          key={env.id}
                          type="button"
                          data-testid={`env-option-${env.id}`}
                          onClick={() => {
                            setSwitcherOpen(false);
                            onSelectEnvironment(env.id);
                          }}
                          className="v2-menu-item w-full flex items-center gap-2 px-2 py-1.5 rounded-lg text-left text-[12px] cursor-pointer border-0 transition-colors"
                          style={{
                            background: selected ? "var(--bg-surface-active)" : "transparent",
                            color: "var(--text-primary)",
                          }}
                        >
                          <PlatformMark platform={env.platform} size={18} resolvedTheme={resolvedTheme} />
                          <span className="flex-1 truncate font-medium">{env.name}</span>
                          <span
                            className="text-[10px] px-1.5 py-0.5 rounded"
                            style={{
                              background: "var(--bg-surface-hover)",
                              color: "var(--text-muted)",
                            }}
                          >
                            {env.type === "cloud" ? "SSH" : "Local"}
                          </span>
                          <span
                            className="w-2 h-2 rounded-full shrink-0"
                            style={{ background: statusDotColor(st) }}
                          />
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Primary Action */}
      <div className="px-3 pt-3 pb-2">
        <button
          type="button"
          data-testid="btn-new-chat"
          onClick={onNewChat}
          className="w-full v2-btn-secondary justify-start"
          style={{ height: 34 }}
        >
          <IconPlus size={15} />
          <span>New conversation</span>
        </button>
      </div>

      {/* Single Clean Scrollable Conversation List (zero clipped dual scrollboxes!) */}
      <div className="flex-1 min-h-0 overflow-y-auto px-2 pb-2" data-testid="thread-list">
        {threads.length === 0 ? (
          <div className="px-3 py-8 text-center">
            <div
              className="w-8 h-8 rounded-lg mx-auto mb-2.5 flex items-center justify-center"
              style={{ background: "var(--bg-surface)", color: "var(--text-muted)", border: "1px solid var(--border-subtle)" }}
            >
              <IconMessage size={15} />
            </div>
            <p className="text-[12px] font-medium m-0 mb-1" style={{ color: "var(--text-secondary)" }}>
              No conversations yet
            </p>
            <p className="text-[11px] m-0 leading-relaxed" style={{ color: "var(--text-muted)" }}>
              Send a message to {activePlatform.name} to start a thread.
            </p>
          </div>
        ) : (
          <div className="space-y-0.5">
            {threads.map((thread) => {
              const isSelected = view === "workspace" && thread.key === activeThreadKey;
              return (
                <button
                  key={thread.key}
                  type="button"
                  data-testid={`thread-item-${thread.key}`}
                  onClick={() => onSelectThread(thread.key)}
                  className="w-full flex flex-col gap-0.5 px-2.5 py-2 rounded-lg text-left cursor-pointer border-0 transition-colors"
                  style={{
                    background: isSelected ? "var(--bg-surface-active)" : "transparent",
                    color: isSelected ? "var(--text-primary)" : "var(--text-secondary)",
                  }}
                >
                  <span className="text-[12.5px] font-medium truncate">{thread.title}</span>
                  {thread.preview && (
                    <span className="text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
                      {thread.preview}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        )}
      </div>

      {/* Bottom Controls */}
      <div className="p-3 border-t space-y-2" style={{ borderColor: "var(--border-subtle)" }}>
        <div className="grid grid-cols-2 gap-1.5">
          <button
            type="button"
            data-testid="btn-open-setup"
            onClick={onOpenSetup}
            className="v2-btn-ghost justify-start px-2"
            style={{
              background: view === "setup" ? "var(--bg-surface-active)" : undefined,
              color: view === "setup" ? "var(--text-primary)" : undefined,
            }}
          >
            <IconSliders size={14} />
            <span className="truncate">Setup</span>
          </button>
          <button
            type="button"
            data-testid="btn-toggle-inspector"
            onClick={onToggleInspector}
            className="v2-btn-ghost justify-start px-2"
            style={{
              background: inspectorOpen ? "var(--bg-surface-active)" : undefined,
              color: inspectorOpen ? "var(--text-primary)" : undefined,
            }}
          >
            <IconSettings size={14} />
            <span className="truncate">Settings</span>
          </button>
        </div>

        {/* Compact Segmented Theme Switch */}
        <div
          className="grid grid-cols-3 p-0.5 rounded-lg border"
          style={{
            background: "var(--bg-input)",
            borderColor: "var(--border-subtle)",
          }}
          role="radiogroup"
          aria-label="Theme"
        >
          {(
            [
              { id: "light", label: "Light", Icon: IconSun },
              { id: "dark", label: "Dark", Icon: IconMoon },
              { id: "system", label: "Auto", Icon: IconMonitor },
            ] as const
          ).map(({ id, label, Icon }) => {
            const active = theme === id;
            return (
              <button
                key={id}
                type="button"
                role="radio"
                aria-checked={active}
                data-testid={`theme-${id}`}
                onClick={() => onChangeTheme(id)}
                className="flex items-center justify-center gap-1 py-1 rounded-md text-[11px] font-medium cursor-pointer border-0 transition-colors"
                style={{
                  background: active ? "var(--bg-surface-active)" : "transparent",
                  color: active ? "var(--text-primary)" : "var(--text-muted)",
                }}
              >
                <Icon size={12} />
                <span>{label}</span>
              </button>
            );
          })}
        </div>
      </div>
    </aside>
  );
}
