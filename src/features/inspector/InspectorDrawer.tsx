import { useEffect, useState } from "react";
import ApiKeyPicker from "../../components/ApiKeyPicker";
import Select from "../../components/Select";
import {
  IconExternal,
  IconPlay,
  IconRefresh,
  IconStop,
  IconTerminal,
  IconX,
} from "../../components/icons/Icons";
import { getSavedKeysForProvider } from "../../core/keyVault";
import {
  getDefaultModelForProvider,
  getModelsForProvider,
  getProviderLabel,
  getProvidersForPlatform,
} from "../../core/modelManifest";
import { getPlatform } from "../../core/platforms";
import type {
  EnvironmentInspection,
  InspectorTab,
  ModelManifest,
  SavedEnvironment,
  SavedProviderKey,
  SetupDraft,
} from "../../core/types";

interface InspectorDrawerProps {
  env: SavedEnvironment;
  inspection: EnvironmentInspection | null;
  draft: SetupDraft;
  manifest: ModelManifest;
  manifestSource: "bundled" | "cached" | "remote";
  manifestFeedback: { kind: "ok" | "error"; text: string } | null;
  refreshingManifest: boolean;
  savedKeys: SavedProviderKey[];
  busy: boolean;
  taskLogs: string[];
  onClose: () => void;
  onPatchDraft: (patch: Partial<SetupDraft>) => void;
  onSaveSettings: (applyRaw: boolean) => void;
  onServiceAction: (action: "start" | "stop" | "restart") => void;
  onMaintenanceAction: (action: "repair" | "audit" | "update" | "uninstall") => void;
  onRefreshManifest: () => void;
  onOpenSetup: () => void;
  onToggleTunnel: () => void;
  onOpenDashboard: (url: string) => void;
  onSaveWorkspaceFiles?: (files: { identity: string; user: string; soul: string }) => void;
}

export default function InspectorDrawer({
  env,
  inspection,
  draft,
  manifest,
  manifestSource,
  manifestFeedback,
  refreshingManifest,
  savedKeys,
  busy,
  taskLogs,
  onClose,
  onPatchDraft,
  onSaveSettings,
  onServiceAction,
  onMaintenanceAction,
  onRefreshManifest,
  onOpenSetup,
  onToggleTunnel,
  onOpenDashboard,
  onSaveWorkspaceFiles,
}: InspectorDrawerProps) {
  const [tab, setTab] = useState<InspectorTab>("overview");
  const [confirmAction, setConfirmAction] = useState<"repair" | "audit" | "update" | "uninstall" | null>(null);
  const [rawDirty, setRawDirty] = useState(false);

  const platform = getPlatform(env.platform);
  const providers = getProvidersForPlatform(manifest, env.platform);
  const providerOptions = providers.map((p) => ({ value: p, label: getProviderLabel(p) }));
  const models = getModelsForProvider(manifest, draft.provider);

  useEffect(() => {
    setConfirmAction(null);
    setRawDirty(false);
    if (tab === "agents" && !platform.capabilities.workspaceFiles) {
      setTab("overview");
    }
  }, [env.id, env.platform, platform.capabilities.workspaceFiles, tab]);

  const tabs: Array<{ id: InspectorTab; label: string }> = [
    { id: "overview", label: "Overview" },
    { id: "settings", label: "Settings" },
    ...(platform.capabilities.workspaceFiles ? [{ id: "agents" as const, label: "Workspace" }] : []),
    { id: "maintenance", label: "Maintenance" },
  ];

  return (
    <aside
      data-testid="v2-inspector"
      className="w-[370px] shrink-0 h-full border-l flex flex-col"
      style={{
        background: "var(--bg-sidebar)",
        borderColor: "var(--border-subtle)",
      }}
    >
      {/* Header */}
      <div
        className="h-[54px] shrink-0 px-4 border-b flex items-center justify-between"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        <span className="text-[13.5px] font-semibold" style={{ color: "var(--text-primary)" }}>
          {platform.name} Inspector
        </span>
        <button
          type="button"
          data-testid="btn-close-inspector"
          onClick={onClose}
          className="v2-btn-ghost p-1"
          aria-label="Close inspector"
        >
          <IconX size={15} />
        </button>
      </div>

      {/* Tabs */}
      <div
        className="px-3 pt-2 pb-2 border-b flex items-center gap-1"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        {tabs.map((t) => (
          <button
            key={t.id}
            type="button"
            data-testid={`inspector-tab-${t.id}`}
            onClick={() => setTab(t.id)}
            className="px-2.5 py-1 rounded-md text-[12px] font-medium border-0 cursor-pointer transition-colors"
            style={{
              background: tab === t.id ? "var(--bg-surface-active)" : "transparent",
              color: tab === t.id ? "var(--text-primary)" : "var(--text-muted)",
            }}
          >
            {t.label}
          </button>
        ))}
      </div>

      {/* Body */}
      <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-4">
        {tab === "overview" && (
          <>
            <div
              className="rounded-xl border divide-y text-[12.5px]"
              style={{ background: "var(--bg-surface)", borderColor: "var(--border-subtle)" }}
            >
              {[
                { k: "Platform", v: platform.name },
                { k: "Environment", v: env.type === "cloud" ? `Remote SSH (${env.name})` : "Local Machine" },
                { k: "Version", v: inspection?.version || "Unknown" },
                { k: "Status", v: inspection?.serviceStatus || "unknown" },
                { k: "Port", v: String(draft.gatewayPort || platform.defaultPort) },
              ].map((row) => (
                <div
                  key={row.k}
                  className="px-3 py-2 flex items-center justify-between gap-2"
                  style={{ borderColor: "var(--border-subtle)" }}
                >
                  <span style={{ color: "var(--text-muted)" }}>{row.k}</span>
                  <span className="font-medium tabular-nums truncate" style={{ color: "var(--text-primary)" }}>
                    {row.v}
                  </span>
                </div>
              ))}
            </div>

            <div className="grid grid-cols-3 gap-2">
              <button
                type="button"
                data-testid="inspector-btn-start"
                disabled={busy}
                onClick={() => onServiceAction("start")}
                className="v2-btn-secondary"
              >
                <IconPlay size={12} />
                <span>Start</span>
              </button>
              <button
                type="button"
                data-testid="inspector-btn-restart"
                disabled={busy}
                onClick={() => onServiceAction("restart")}
                className="v2-btn-secondary"
              >
                <IconRefresh size={12} />
                <span>Restart</span>
              </button>
              <button
                type="button"
                data-testid="inspector-btn-stop"
                disabled={busy}
                onClick={() => onServiceAction("stop")}
                className="v2-btn-secondary"
              >
                <IconStop size={11} />
                <span>Stop</span>
              </button>
            </div>

            {env.type === "cloud" && (
              <button
                type="button"
                data-testid="inspector-btn-tunnel"
                disabled={busy}
                onClick={onToggleTunnel}
                className="w-full v2-btn-secondary"
              >
                {inspection?.tunnelActive ? "Stop SSH Tunnel" : "Establish SSH Tunnel"}
              </button>
            )}

            {platform.capabilities.webDashboard && inspection?.dashboardUrl && (
              <button
                type="button"
                data-testid="inspector-open-dashboard"
                onClick={() => onOpenDashboard(inspection.dashboardUrl!)}
                className="w-full v2-btn-secondary"
              >
                <IconExternal size={13} />
                <span>Open {platform.shortName} Web UI</span>
              </button>
            )}

            {/* Remote-Refreshable Model Manifest Card */}
            <div
              className="rounded-xl border p-3 space-y-2"
              style={{ background: "var(--bg-surface)", borderColor: "var(--border-subtle)" }}
            >
              <div className="flex items-center justify-between text-[12px]">
                <span className="font-medium" style={{ color: "var(--text-primary)" }}>Model Catalog</span>
                <span className="tabular-nums text-[11px]" style={{ color: "var(--text-muted)" }}>
                  {manifestSource} · {manifest.updatedAt.slice(0, 10)}
                </span>
              </div>
              <button
                type="button"
                data-testid="inspector-refresh-manifest"
                disabled={refreshingManifest}
                onClick={onRefreshManifest}
                className="w-full v2-btn-secondary"
                style={{ height: 32, fontSize: 12 }}
              >
                <IconRefresh size={12} />
                <span>{refreshingManifest ? "Checking for new models..." : "Refresh Remote Model Manifest"}</span>
              </button>
              {manifestFeedback && (
                <p
                  className="text-[11px] m-0"
                  style={{
                    color:
                      manifestFeedback.kind === "error"
                        ? "var(--status-error)"
                        : "var(--status-running)",
                  }}
                >
                  {manifestFeedback.text}
                </p>
              )}
            </div>
          </>
        )}

        {tab === "settings" && (
          <div className="space-y-3.5" data-testid="inspector-settings">
            <div>
              <label className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                Provider
              </label>
              <Select
                testId="inspector-select-provider"
                ariaLabel="Provider"
                value={draft.provider}
                options={providerOptions}
                searchable={false}
                onChange={(p) => {
                  const saved = getSavedKeysForProvider(savedKeys, p)[0];
                  onPatchDraft({
                    provider: p,
                    model: getDefaultModelForProvider(manifest, p),
                    apiKey: saved ? saved.apiKey : "",
                  });
                }}
              />
            </div>

            <div>
              <div className="flex items-center justify-between mb-1">
                <label className="text-[12px] font-medium" style={{ color: "var(--text-secondary)" }}>
                  Model
                </label>
                <button
                  type="button"
                  disabled={refreshingManifest}
                  onClick={onRefreshManifest}
                  className="inline-flex items-center gap-1 text-[11px] bg-transparent border-0 cursor-pointer"
                  style={{ color: "var(--accent)" }}
                >
                  <IconRefresh size={11} />
                  <span>{refreshingManifest ? "Refreshing..." : "Refresh"}</span>
                </button>
              </div>
              <Select
                testId="inspector-select-model"
                ariaLabel="Model"
                value={draft.model}
                options={models}
                searchable={models.length > 6}
                searchPlaceholder={`Search ${models.length} models...`}
                onChange={(m) => onPatchDraft({ model: m })}
              />
              {manifestFeedback && (
                <p
                  className="text-[11px] m-0 mt-1"
                  style={{
                    color:
                      manifestFeedback.kind === "error"
                        ? "var(--status-error)"
                        : "var(--status-running)",
                  }}
                >
                  {manifestFeedback.text}
                </p>
              )}
            </div>

            {draft.provider !== "ollama" && draft.provider !== "lmstudio" && draft.provider !== "local" && (
              <ApiKeyPicker
                provider={draft.provider}
                value={draft.apiKey}
                savedKeys={savedKeys}
                inputId="inspector-api-key"
                inputTestId="inspector-input-api-key"
                selectTestId="inspector-select-saved-api-key"
                onChange={(nextKey) => onPatchDraft({ apiKey: nextKey })}
              />
            )}

            {env.platform === "nod" && (
              <>
                <div>
                  <label htmlFor="ins-nod-url" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                    Public URL
                  </label>
                  <input
                    id="ins-nod-url"
                    className="v2-input"
                    value={draft.nodPublicUrl}
                    onChange={(e) => onPatchDraft({ nodPublicUrl: e.target.value })}
                  />
                </div>
                <div className="grid grid-cols-3 gap-2">
                  <div>
                    <label htmlFor="ins-nod-srv" className="block text-[11px] mb-1" style={{ color: "var(--text-secondary)" }}>Server RAM</label>
                    <input id="ins-nod-srv" className="v2-input" value={draft.nodServerMemory} onChange={(e) => onPatchDraft({ nodServerMemory: e.target.value })} />
                  </div>
                  <div>
                    <label htmlFor="ins-nod-brw" className="block text-[11px] mb-1" style={{ color: "var(--text-secondary)" }}>Browser RAM</label>
                    <input id="ins-nod-brw" className="v2-input" value={draft.nodBrowserMemory} onChange={(e) => onPatchDraft({ nodBrowserMemory: e.target.value })} />
                  </div>
                  <div>
                    <label htmlFor="ins-nod-ws" className="block text-[11px] mb-1" style={{ color: "var(--text-secondary)" }}>Workspace</label>
                    <input id="ins-nod-ws" className="v2-input" value={draft.nodWorkspaceMemory} onChange={(e) => onPatchDraft({ nodWorkspaceMemory: e.target.value })} />
                  </div>
                </div>
                <div>
                  <label htmlFor="ins-nod-env" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                    Raw .env
                  </label>
                  <textarea
                    id="ins-nod-env"
                    rows={5}
                    className="v2-textarea font-mono-code text-[11.5px]"
                    value={draft.nodRawEnv}
                    onChange={(e) => {
                      onPatchDraft({ nodRawEnv: e.target.value });
                      setRawDirty(true);
                    }}
                  />
                </div>
              </>
            )}

            {env.platform === "hermes" && (
              <>
                <div>
                  <label htmlFor="ins-hermes-key" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                    API Server Key
                  </label>
                  <input
                    id="ins-hermes-key"
                    type="password"
                    className="v2-input"
                    value={draft.hermesApiServerKey}
                    onChange={(e) => onPatchDraft({ hermesApiServerKey: e.target.value })}
                  />
                </div>
                <div>
                  <label htmlFor="ins-hermes-yaml" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                    Raw config.yaml
                  </label>
                  <textarea
                    id="ins-hermes-yaml"
                    rows={5}
                    className="v2-textarea font-mono-code text-[11.5px]"
                    value={draft.hermesRawConfigYaml}
                    onChange={(e) => {
                      onPatchDraft({ hermesRawConfigYaml: e.target.value });
                      setRawDirty(true);
                    }}
                  />
                </div>
              </>
            )}

            {env.platform === "openclaw" && (
              <div className="grid grid-cols-2 gap-2.5">
                <div>
                  <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Heartbeat</label>
                  <Select
                    testId="inspector-select-heartbeat"
                    ariaLabel="Heartbeat"
                    value={draft.heartbeatMode}
                    searchable={false}
                    options={[
                      { value: "never", label: "Never" },
                      { value: "30m", label: "30m" },
                      { value: "1h", label: "1h" },
                      { value: "6h", label: "6h" },
                    ]}
                    onChange={(val) => onPatchDraft({ heartbeatMode: val })}
                  />
                </div>
                <div>
                  <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Sandbox</label>
                  <Select
                    testId="inspector-select-sandbox"
                    ariaLabel="Sandbox"
                    value={draft.sandboxMode}
                    searchable={false}
                    options={[
                      { value: "none", label: "Off" },
                      { value: "partial", label: "Sub-agents" },
                      { value: "full", label: "Full" },
                    ]}
                    onChange={(val) => onPatchDraft({ sandboxMode: val as SetupDraft["sandboxMode"] })}
                  />
                </div>
              </div>
            )}

            <button
              type="button"
              data-testid="inspector-btn-save-settings"
              disabled={busy}
              onClick={() => {
                onSaveSettings(rawDirty);
                setRawDirty(false);
              }}
              className="w-full v2-btn-primary"
            >
              {busy ? "Saving & applying..." : "Save changes"}
            </button>
          </div>
        )}

        {tab === "agents" && platform.capabilities.workspaceFiles && (
          <div className="space-y-3" data-testid="inspector-workspace-files">
            <div>
              <label className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>IDENTITY.md</label>
              <textarea
                rows={4}
                className="v2-textarea font-mono-code text-[11.5px]"
                value={draft.identityMd}
                onChange={(e) => onPatchDraft({ identityMd: e.target.value })}
              />
            </div>
            <div>
              <label className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>USER.md</label>
              <textarea
                rows={4}
                className="v2-textarea font-mono-code text-[11.5px]"
                value={draft.userMd}
                onChange={(e) => onPatchDraft({ userMd: e.target.value })}
              />
            </div>
            <div>
              <label className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>SOUL.md</label>
              <textarea
                rows={4}
                className="v2-textarea font-mono-code text-[11.5px]"
                value={draft.soulMd}
                onChange={(e) => onPatchDraft({ soulMd: e.target.value })}
              />
            </div>
            {onSaveWorkspaceFiles && (
              <button
                type="button"
                disabled={busy}
                onClick={() =>
                  onSaveWorkspaceFiles({
                    identity: draft.identityMd,
                    user: draft.userMd,
                    soul: draft.soulMd,
                  })
                }
                className="w-full v2-btn-primary"
              >
                Save workspace files
              </button>
            )}
          </div>
        )}

        {tab === "maintenance" && (
          <div className="space-y-2.5" data-testid="inspector-maintenance">
            {platform.maintenanceActions.map((act) => {
              const awaitingConfirm = confirmAction === act.id;
              return (
                <div
                  key={act.id}
                  className="rounded-xl border p-3"
                  style={{
                    background: "var(--bg-surface)",
                    borderColor: act.danger ? "rgba(239, 68, 68, 0.25)" : "var(--border-subtle)",
                  }}
                >
                  <div className="text-[13px] font-medium" style={{ color: act.danger ? "var(--status-error)" : "var(--text-primary)" }}>
                    {act.label}
                  </div>
                  <div className="text-[11.5px] mt-0.5 mb-2.5" style={{ color: "var(--text-secondary)" }}>
                    {act.description}
                  </div>
                  {awaitingConfirm ? (
                    <div className="flex items-center gap-2">
                      <button
                        type="button"
                        data-testid={`maint-confirm-${act.id}`}
                        disabled={busy}
                        onClick={() => {
                          setConfirmAction(null);
                          onMaintenanceAction(act.id);
                        }}
                        className="v2-btn-primary flex-1"
                        style={{ height: 30, fontSize: 12 }}
                      >
                        Confirm {act.label}
                      </button>
                      <button
                        type="button"
                        onClick={() => setConfirmAction(null)}
                        className="v2-btn-secondary"
                        style={{ height: 30, fontSize: 12 }}
                      >
                        Cancel
                      </button>
                    </div>
                  ) : (
                    <button
                      type="button"
                      data-testid={`maint-trigger-${act.id}`}
                      disabled={busy}
                      onClick={() => setConfirmAction(act.id)}
                      className="v2-btn-secondary w-full"
                      style={{ height: 32, fontSize: 12 }}
                    >
                      {act.label}
                    </button>
                  )}
                </div>
              );
            })}

            <button type="button" onClick={onOpenSetup} className="w-full v2-btn-ghost">
              Reconfigure in Setup Studio
            </button>
          </div>
        )}

        {taskLogs.length > 0 && (
          <div className="pt-2">
            <div className="flex items-center gap-1.5 text-[11.5px] font-medium mb-1.5" style={{ color: "var(--text-muted)" }}>
              <IconTerminal size={12} />
              <span>Task output</span>
            </div>
            <div className="v2-terminal max-h-[180px]" data-testid="inspector-logs">
              {taskLogs.join("\n")}
            </div>
          </div>
        )}
      </div>
    </aside>
  );
}
