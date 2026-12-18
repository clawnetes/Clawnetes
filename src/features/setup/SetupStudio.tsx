import { useState } from "react";
import ApiKeyPicker from "../../components/ApiKeyPicker";
import PlatformMark from "../../components/PlatformMark";
import Select from "../../components/Select";
import {
  IconAlert,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconExternal,
  IconLaptop,
  IconRefresh,
  IconServer,
  IconShield,
  IconTerminal,
  IconWrench,
} from "../../components/icons/Icons";
import { getSavedKeysForProvider } from "../../core/keyVault";
import {
  getDefaultModelForProvider,
  getModelsForProvider,
  getProviderLabel,
  getProvidersForPlatform,
} from "../../core/modelManifest";
import { getPlatform, PLATFORM_LIST } from "../../core/platforms";
import type {
  AgentPlatform,
  EnvironmentInspection,
  ModelManifest,
  SavedProviderKey,
  SetupDraft,
  SetupStage,
  TargetEnvironment,
} from "../../core/types";
import { openDialog } from "../../lib/tauri";

interface SetupStudioProps {
  stage: SetupStage;
  draft: SetupDraft;
  inspection: EnvironmentInspection | null;
  inspecting: boolean;
  manifest: ModelManifest;
  manifestSource: "bundled" | "cached" | "remote";
  manifestFeedback: { kind: "ok" | "error"; text: string } | null;
  refreshingManifest: boolean;
  savedKeys: SavedProviderKey[];
  dynamicModels: string[];
  deploying: boolean;
  deployDone: boolean;
  deployError: string | null;
  deployStageLabel: string;
  deployLogs: string[];
  fixingPrereqId: string | null;
  dashboardUrl: string | null;
  resolvedTheme: "light" | "dark";
  onChangeStage: (stage: SetupStage) => void;
  onPatchDraft: (patch: Partial<SetupDraft>) => void;
  onSelectPlatform: (platform: AgentPlatform) => void;
  onSelectTarget: (target: TargetEnvironment) => void;
  onTestSsh: () => void;
  onRunPreflight: () => void;
  onFixPrereq: (action: string, prereqId: string) => void;
  onRefreshManifest: () => void;
  onStartOAuth: (provider: string) => void;
  onDeploy: () => void;
  onFinishToWorkspace: () => void;
  onCancel: () => void;
  onOpenDashboard: (url: string) => void;
}

const STAGES: Array<{ id: SetupStage; label: string }> = [
  { id: "target", label: "1. Target" },
  { id: "preflight", label: "2. Preflight" },
  { id: "configure", label: "3. Configure" },
  { id: "deploy", label: "4. Deploy" },
];

export default function SetupStudio({
  stage,
  draft,
  inspection,
  inspecting,
  manifest,
  manifestSource,
  manifestFeedback,
  refreshingManifest,
  savedKeys,
  dynamicModels,
  deploying,
  deployDone,
  deployError,
  deployStageLabel,
  deployLogs,
  fixingPrereqId,
  dashboardUrl,
  resolvedTheme,
  onChangeStage,
  onPatchDraft,
  onSelectPlatform,
  onSelectTarget,
  onTestSsh,
  onRunPreflight,
  onFixPrereq,
  onRefreshManifest,
  onStartOAuth,
  onDeploy,
  onFinishToWorkspace,
  onCancel,
  onOpenDashboard,
}: SetupStudioProps) {
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const platform = getPlatform(draft.platform);
  const providers = getProvidersForPlatform(manifest, draft.platform);
  const allModels = getModelsForProvider(manifest, draft.provider, dynamicModels);
  const providerOptions = providers.map((p) => ({ value: p, label: getProviderLabel(p) }));
  const isLocalProvider = draft.provider === "ollama" || draft.provider === "lmstudio" || draft.provider === "local";

  const canProceedTarget =
    draft.target === "local" ||
    (Boolean(draft.remoteIp.trim()) && Boolean(draft.remoteUser.trim()) && draft.sshStatus === "connected");

  const canProceedPreflight =
    !inspecting && (draft.target === "cloud" || Boolean(inspection?.readyToInstall));

  return (
    <main
      data-testid="v2-setup-studio"
      className="flex-1 min-w-0 h-full flex flex-col"
      style={{ background: "var(--bg-canvas)" }}
    >
      {/* Top Bar */}
      <header
        className="h-[54px] shrink-0 px-5 border-b flex items-center justify-between gap-4"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        <div className="flex items-center gap-3 min-w-0">
          <button type="button" data-testid="btn-setup-cancel" onClick={onCancel} className="v2-btn-ghost px-2">
            Back to Workspace
          </button>
          <span className="h-4 w-px" style={{ background: "var(--border-subtle)" }} />
          <div className="flex items-center gap-2">
            <PlatformMark platform={draft.platform} size={18} resolvedTheme={resolvedTheme} />
            <span className="text-[13px] font-semibold" style={{ color: "var(--text-primary)" }}>
              Set up {platform.name}
            </span>
          </div>
        </div>

        {/* Clean 4-Stage Step Rail */}
        <nav className="flex items-center gap-1" aria-label="Setup stages">
          {STAGES.map((s) => {
            const active = stage === s.id;
            return (
              <button
                key={s.id}
                type="button"
                data-testid={`setup-tab-${s.id}`}
                onClick={() => {
                  if (s.id === "target" || s.id === "preflight" || s.id === "configure") {
                    if (s.id === "preflight") onRunPreflight();
                    onChangeStage(s.id);
                  }
                }}
                className="px-2.5 py-1 rounded-md text-[12px] font-medium border-0 cursor-pointer transition-colors"
                style={{
                  background: active ? "var(--bg-surface-active)" : "transparent",
                  color: active ? "var(--text-primary)" : "var(--text-muted)",
                }}
              >
                {s.label}
              </button>
            );
          })}
        </nav>
      </header>

      {/* Stage Body */}
      <div className="flex-1 min-h-0 overflow-y-auto px-6 py-7">
        <div className="max-w-[700px] mx-auto">
          {/* STAGE 1: TARGET */}
          {stage === "target" && (
            <section data-testid="setup-stage-target" className="space-y-6">
              <div>
                <h2 className="text-[18px] font-semibold m-0 mb-1" style={{ color: "var(--text-primary)" }}>
                  Choose runtime and host
                </h2>
                <p className="text-[13px] m-0" style={{ color: "var(--text-secondary)" }}>
                  Install locally on this machine or provision a remote server over SSH.
                </p>
              </div>

              {/* Platform Selection */}
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                {PLATFORM_LIST.map((item) => {
                  const selected = draft.platform === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      data-testid={`setup-platform-${item.id}`}
                      onClick={() => onSelectPlatform(item.id)}
                      className="p-4 rounded-xl border text-left cursor-pointer transition-colors flex flex-col gap-2.5"
                      style={{
                        background: selected ? "var(--bg-surface-active)" : "var(--bg-surface)",
                        borderColor: selected ? "var(--accent)" : "var(--border-subtle)",
                      }}
                    >
                      <div className="flex items-center justify-between">
                        <PlatformMark platform={item.id} size={26} resolvedTheme={resolvedTheme} />
                        <span
                          className="text-[11px] tabular-nums px-1.5 py-0.5 rounded"
                          style={{ background: "var(--bg-input)", color: "var(--text-muted)" }}
                        >
                          :{item.defaultPort}
                        </span>
                      </div>
                      <div>
                        <div className="text-[13.5px] font-semibold" style={{ color: "var(--text-primary)" }}>
                          {item.name}
                        </div>
                        <div className="text-[12px] mt-0.5 leading-snug" style={{ color: "var(--text-secondary)" }}>
                          {item.tagline}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>

              {/* Target Machine */}
              <div>
                <label className="block text-[12px] font-medium mb-2" style={{ color: "var(--text-secondary)" }}>
                  Execution target
                </label>
                <div className="grid grid-cols-2 gap-3">
                  {(
                    [
                      { id: "local", title: "Local machine", desc: `Run ${platform.name} on this computer`, Icon: IconLaptop },
                      { id: "cloud", title: "Remote SSH server", desc: `Provision ${platform.name} on a VPS over SSH`, Icon: IconServer },
                    ] as const
                  ).map(({ id, title, desc, Icon }) => {
                    const selected = draft.target === id;
                    return (
                      <button
                        key={id}
                        type="button"
                        data-testid={`setup-target-${id}`}
                        onClick={() => onSelectTarget(id)}
                        className="p-3.5 rounded-xl border text-left cursor-pointer transition-colors flex items-start gap-3"
                        style={{
                          background: selected ? "var(--bg-surface-active)" : "var(--bg-surface)",
                          borderColor: selected ? "var(--accent)" : "var(--border-subtle)",
                        }}
                      >
                        <Icon size={18} className="shrink-0 mt-0.5" style={{ color: selected ? "var(--accent)" : "var(--text-muted)" }} />
                        <div>
                          <div className="text-[13px] font-semibold" style={{ color: "var(--text-primary)" }}>
                            {title}
                          </div>
                          <div className="text-[12px] mt-0.5" style={{ color: "var(--text-secondary)" }}>
                            {desc}
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Remote SSH Inline Form */}
              {draft.target === "cloud" && (
                <div
                  className="p-4 rounded-xl border space-y-3"
                  style={{ background: "var(--bg-surface)", borderColor: "var(--border-subtle)" }}
                >
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <div>
                      <label htmlFor="v2-ssh-ip" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                        Server IP / Host
                      </label>
                      <input
                        id="v2-ssh-ip"
                        data-testid="input-ssh-ip"
                        className="v2-input"
                        placeholder="203.0.113.10"
                        value={draft.remoteIp}
                        onChange={(e) => onPatchDraft({ remoteIp: e.target.value, sshStatus: "idle", sshError: "" })}
                      />
                    </div>
                    <div>
                      <label htmlFor="v2-ssh-user" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                        SSH User
                      </label>
                      <input
                        id="v2-ssh-user"
                        data-testid="input-ssh-user"
                        className="v2-input"
                        placeholder="ubuntu"
                        value={draft.remoteUser}
                        onChange={(e) => onPatchDraft({ remoteUser: e.target.value, sshStatus: "idle", sshError: "" })}
                      />
                    </div>
                  </div>

                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <div>
                      <label htmlFor="v2-ssh-key" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                        Private Key Path (optional)
                      </label>
                      <div className="flex gap-1.5">
                        <input
                          id="v2-ssh-key"
                          data-testid="input-ssh-key"
                          className="v2-input"
                          placeholder="~/.ssh/id_ed25519"
                          value={draft.remotePrivateKeyPath}
                          onChange={(e) => onPatchDraft({ remotePrivateKeyPath: e.target.value, sshStatus: "idle" })}
                        />
                        <button
                          type="button"
                          className="v2-btn-secondary shrink-0"
                          style={{ height: 34 }}
                          onClick={async () => {
                            const selected = await openDialog({ title: "Select SSH Private Key", directory: false, multiple: false }).catch(() => null);
                            if (typeof selected === "string" && selected) {
                              onPatchDraft({ remotePrivateKeyPath: selected, sshStatus: "idle" });
                            }
                          }}
                        >
                          Browse
                        </button>
                      </div>
                    </div>
                    <div>
                      <label htmlFor="v2-ssh-pw" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                        Password (if not using key)
                      </label>
                      <input
                        id="v2-ssh-pw"
                        data-testid="input-ssh-password"
                        type="password"
                        className="v2-input"
                        placeholder="Optional SSH password"
                        value={draft.remotePassword}
                        onChange={(e) => onPatchDraft({ remotePassword: e.target.value, sshStatus: "idle" })}
                      />
                    </div>
                  </div>

                  <div className="flex items-center justify-between gap-3 pt-1">
                    <button
                      type="button"
                      data-testid="btn-ssh-test"
                      onClick={onTestSsh}
                      disabled={!draft.remoteIp.trim() || !draft.remoteUser.trim() || draft.sshStatus === "checking"}
                      className="v2-btn-secondary"
                    >
                      {draft.sshStatus === "checking" ? "Testing SSH..." : "Test SSH connection"}
                    </button>
                    {draft.sshStatus === "connected" && (
                      <span
                        data-testid="ssh-status-ok"
                        className="inline-flex items-center gap-1.5 text-[12px] font-medium"
                        style={{ color: "var(--status-running)" }}
                      >
                        <IconCheck size={14} />
                        SSH connection verified
                      </span>
                    )}
                    {draft.sshStatus === "error" && (
                      <span className="text-[12px]" style={{ color: "var(--status-error)" }}>
                        {draft.sshError || "SSH connection failed"}
                      </span>
                    )}
                  </div>
                </div>
              )}

              <div className="flex justify-end pt-2">
                <button
                  type="button"
                  data-testid="btn-target-next"
                  disabled={!canProceedTarget}
                  onClick={() => {
                    onRunPreflight();
                    onChangeStage("preflight");
                  }}
                  className="v2-btn-primary"
                >
                  Continue to Preflight
                </button>
              </div>
            </section>
          )}

          {/* STAGE 2: PREFLIGHT */}
          {stage === "preflight" && (
            <section data-testid="setup-stage-preflight" className="space-y-5">
              <div className="flex items-center justify-between">
                <div>
                  <h2 className="text-[18px] font-semibold m-0 mb-1" style={{ color: "var(--text-primary)" }}>
                    Preflight check for {platform.name}
                  </h2>
                  <p className="text-[13px] m-0" style={{ color: "var(--text-secondary)" }}>
                    Verifying runtime requirements on {draft.target === "cloud" ? `${draft.remoteUser}@${draft.remoteIp}` : "this computer"}.
                  </p>
                </div>
                <button
                  type="button"
                  data-testid="btn-preflight-recheck"
                  onClick={onRunPreflight}
                  disabled={inspecting}
                  className="v2-btn-secondary"
                >
                  <IconRefresh size={13} />
                  <span>{inspecting ? "Checking..." : "Re-check"}</span>
                </button>
              </div>

              <div
                className="rounded-xl border divide-y"
                style={{
                  background: "var(--bg-surface)",
                  borderColor: "var(--border-subtle)",
                }}
              >
                {inspecting && !inspection ? (
                  <div className="p-5 text-[13px]" style={{ color: "var(--text-muted)" }}>
                    Running batched preflight inspection...
                  </div>
                ) : (
                  (inspection?.prereqs || []).map((item) => {
                    const color = item.ok
                      ? "var(--status-running)"
                      : item.severity === "required"
                        ? "var(--status-error)"
                        : "var(--status-stopped)";
                    return (
                      <div
                        key={item.id}
                        data-testid={`prereq-${item.id}`}
                        className="px-4 py-3 flex items-center justify-between gap-3"
                        style={{ borderColor: "var(--border-subtle)" }}
                      >
                        <div className="flex items-start gap-3 min-w-0">
                          <span
                            className="w-2.5 h-2.5 rounded-full mt-1.5 shrink-0"
                            style={{ background: color }}
                          />
                          <div className="min-w-0">
                            <div className="text-[13px] font-medium" style={{ color: "var(--text-primary)" }}>
                              {item.label}
                            </div>
                            <div className="text-[12px] mt-0.5 break-words" style={{ color: "var(--text-secondary)" }}>
                              {item.detail}
                            </div>
                          </div>
                        </div>
                        {!item.ok && item.fixAction && draft.target === "local" && (
                          <button
                            type="button"
                            data-testid={`btn-fix-${item.id}`}
                            disabled={Boolean(fixingPrereqId)}
                            onClick={() => onFixPrereq(item.fixAction!, item.id)}
                            className="v2-btn-secondary shrink-0"
                            style={{ height: 30, fontSize: 12 }}
                          >
                            <IconWrench size={12} />
                            <span>{fixingPrereqId === item.id ? "Installing..." : "Fix now"}</span>
                          </button>
                        )}
                      </div>
                    );
                  })
                )}
              </div>

              <div
                className="rounded-xl p-3.5 border flex items-start gap-2.5 text-[12.5px]"
                style={{
                  background: "var(--bg-surface)",
                  borderColor: "var(--border-subtle)",
                  color: "var(--text-secondary)",
                }}
              >
                <IconShield size={16} className="shrink-0 mt-0.5" style={{ color: "var(--text-muted)" }} />
                <span>
                  {platform.name} can execute tools and manage files in its workspace. Secrets stay local in mode 600 config files and are never sent to Clawnetes servers.
                </span>
              </div>

              <div className="flex items-center justify-between pt-2">
                <button type="button" onClick={() => onChangeStage("target")} className="v2-btn-secondary">
                  Back
                </button>
                <button
                  type="button"
                  data-testid="btn-preflight-next"
                  disabled={!canProceedPreflight}
                  onClick={() => onChangeStage("configure")}
                  className="v2-btn-primary"
                >
                  Continue to Configure
                </button>
              </div>
            </section>
          )}

          {/* STAGE 3: CONFIGURE */}
          {stage === "configure" && (
            <section data-testid="setup-stage-configure" className="space-y-5">
              <div className="flex items-start justify-between gap-3">
                <div>
                  <h2 className="text-[18px] font-semibold m-0 mb-1" style={{ color: "var(--text-primary)" }}>
                    Configure {platform.name}
                  </h2>
                  <p className="text-[13px] m-0" style={{ color: "var(--text-secondary)" }}>
                    Choose your model provider, port, and optional messaging channels.
                  </p>
                  {manifestFeedback && (
                    <p
                      data-testid="manifest-feedback"
                      className="text-[11.5px] m-0 mt-1"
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
                <button
                  type="button"
                  data-testid="btn-refresh-models"
                  onClick={onRefreshManifest}
                  disabled={refreshingManifest}
                  className="v2-btn-secondary shrink-0"
                  style={{ height: 32, fontSize: 12 }}
                  title={`Manifest updated ${manifest.updatedAt} (${manifestSource})`}
                >
                  <IconRefresh size={13} />
                  <span>{refreshingManifest ? "Refreshing..." : "Refresh models"}</span>
                </button>
              </div>

              <div
                className="rounded-xl border p-4 space-y-4"
                style={{ background: "var(--bg-surface)", borderColor: "var(--border-subtle)" }}
              >
                {/* Provider + Model */}
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                  <div>
                    <label htmlFor="v2-provider" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                      AI Provider
                    </label>
                    <Select
                      id="v2-provider"
                      testId="select-provider"
                      ariaLabel="AI Provider"
                      value={draft.provider}
                      options={providerOptions}
                      searchable={false}
                      onChange={(nextProvider) => {
                        const saved = getSavedKeysForProvider(savedKeys, nextProvider)[0];
                        onPatchDraft({
                          provider: nextProvider,
                          model: getDefaultModelForProvider(manifest, nextProvider),
                          apiKey: saved ? saved.apiKey : "",
                        });
                      }}
                    />
                  </div>

                  <div>
                    <div className="flex items-center justify-between mb-1">
                      <label htmlFor="v2-model" className="text-[12px] font-medium" style={{ color: "var(--text-secondary)" }}>
                        Primary Model
                      </label>
                      <span
                        data-testid="manifest-source-badge"
                        className="text-[10.5px] tabular-nums"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {manifestSource} · {manifest.updatedAt.slice(0, 10)}
                      </span>
                    </div>
                    <Select
                      id="v2-model"
                      testId="select-model"
                      ariaLabel="Primary Model"
                      value={draft.model}
                      options={allModels}
                      searchable={allModels.length > 6}
                      searchPlaceholder={`Search ${allModels.length} ${getProviderLabel(draft.provider)} models...`}
                      onChange={(nextModel) => onPatchDraft({ model: nextModel })}
                    />
                  </div>
                </div>

                {/* API Key / Local URL / OAuth */}
                {!isLocalProvider ? (
                  <ApiKeyPicker
                    provider={draft.provider}
                    value={draft.apiKey}
                    savedKeys={savedKeys}
                    onChange={(nextKey) => onPatchDraft({ apiKey: nextKey })}
                    rightSlot={
                      platform.capabilities.oauth &&
                      (draft.provider === "openai" || draft.provider === "google") ? (
                        <button
                          type="button"
                          onClick={() => onStartOAuth(draft.provider)}
                          className="text-[11.5px] bg-transparent border-0 cursor-pointer underline"
                          style={{ color: "var(--accent)" }}
                        >
                          Sign in with OAuth
                        </button>
                      ) : undefined
                    }
                  />
                ) : (
                  <div>
                    <label htmlFor="v2-local-url" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                      Local OpenAI-Compatible Endpoint
                    </label>
                    <input
                      id="v2-local-url"
                      data-testid="input-local-base-url"
                      className="v2-input"
                      placeholder={
                        draft.platform === "nod"
                          ? "http://host.docker.internal:11434/v1"
                          : "http://localhost:11434/v1"
                      }
                      value={draft.platform === "nod" ? draft.nodModelBaseUrl : draft.localBaseUrl}
                      onChange={(e) =>
                        draft.platform === "nod"
                          ? onPatchDraft({ nodModelBaseUrl: e.target.value })
                          : onPatchDraft({ localBaseUrl: e.target.value })
                      }
                    />
                  </div>
                )}

                {/* Port & Channels */}
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                  <div>
                    <label htmlFor="v2-port" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                      Service Port
                    </label>
                    <input
                      id="v2-port"
                      data-testid="input-port"
                      type="number"
                      className="v2-input tabular-nums"
                      value={draft.gatewayPort}
                      onChange={(e) => onPatchDraft({ gatewayPort: Number(e.target.value) || platform.defaultPort })}
                    />
                  </div>

                  <div>
                    <label htmlFor="v2-channel" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                      Messaging Channel (optional)
                    </label>
                    <Select
                      id="v2-channel"
                      testId="select-channel"
                      ariaLabel="Messaging Channel"
                      value={draft.messagingChannel}
                      searchable={false}
                      options={[
                        { value: "none", label: "Workspace only (No messaging)" },
                        { value: "telegram", label: "Telegram Bot" },
                        { value: "whatsapp", label: "WhatsApp" },
                      ]}
                      onChange={(val) =>
                        onPatchDraft({
                          messagingChannel: val as SetupDraft["messagingChannel"],
                        })
                      }
                    />
                  </div>
                </div>

                {draft.messagingChannel === "telegram" && (
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                    <div>
                      <label htmlFor="v2-tg-token" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                        Telegram Bot Token
                      </label>
                      <input
                        id="v2-tg-token"
                        data-testid="input-telegram-token"
                        type="password"
                        className="v2-input"
                        placeholder="123456:ABC-..."
                        value={draft.telegramToken}
                        onChange={(e) => onPatchDraft({ telegramToken: e.target.value })}
                      />
                    </div>
                    {draft.platform === "nod" && (
                      <div>
                        <label htmlFor="v2-tg-user" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                          Allowed Telegram User ID
                        </label>
                        <input
                          id="v2-tg-user"
                          className="v2-input"
                          placeholder="Optional numeric user ID"
                          value={draft.nodTelegramAllowedUserId}
                          onChange={(e) => onPatchDraft({ nodTelegramAllowedUserId: e.target.value })}
                        />
                      </div>
                    )}
                  </div>
                )}

                {draft.messagingChannel === "whatsapp" && (
                  <div>
                    <label htmlFor="v2-wa-phone" className="block text-[12px] font-medium mb-1" style={{ color: "var(--text-secondary)" }}>
                      Allowed WhatsApp Phone Number
                    </label>
                    <input
                      id="v2-wa-phone"
                      data-testid="input-whatsapp-phone"
                      className="v2-input"
                      placeholder="+15551234567"
                      value={draft.whatsappPhoneNumber}
                      onChange={(e) => onPatchDraft({ whatsappPhoneNumber: e.target.value })}
                    />
                  </div>
                )}

                {/* Collapsible Platform-Specific Advanced Settings */}
                <div className="pt-2 border-t" style={{ borderColor: "var(--border-subtle)" }}>
                  <button
                    type="button"
                    data-testid="btn-toggle-advanced"
                    onClick={() => setAdvancedOpen((o) => !o)}
                    className="v2-btn-ghost px-0 text-[12.5px] font-medium"
                  >
                    {advancedOpen ? <IconChevronDown size={14} /> : <IconChevronRight size={14} />}
                    <span>Advanced {platform.name} options</span>
                  </button>

                  {advancedOpen && (
                    <div className="mt-3 space-y-3">
                      {draft.platform === "openclaw" && (
                        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Agent Name</label>
                            <input className="v2-input" value={draft.agentName} onChange={(e) => onPatchDraft({ agentName: e.target.value })} />
                          </div>
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Sandbox</label>
                            <Select
                              testId="select-sandbox"
                              ariaLabel="Sandbox"
                              value={draft.sandboxMode}
                              searchable={false}
                              options={[
                                { value: "none", label: "Off" },
                                { value: "partial", label: "Sub-agents only" },
                                { value: "full", label: "Full sandbox" },
                              ]}
                              onChange={(val) => onPatchDraft({ sandboxMode: val as SetupDraft["sandboxMode"] })}
                            />
                          </div>
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Heartbeat</label>
                            <Select
                              testId="select-heartbeat"
                              ariaLabel="Heartbeat"
                              value={draft.heartbeatMode}
                              searchable={false}
                              options={[
                                { value: "never", label: "Never" },
                                { value: "30m", label: "Every 30m" },
                                { value: "1h", label: "Every 1h" },
                                { value: "6h", label: "Every 6h" },
                              ]}
                              onChange={(val) => onPatchDraft({ heartbeatMode: val })}
                            />
                          </div>
                        </div>
                      )}

                      {draft.platform === "hermes" && (
                        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Terminal Backend</label>
                            <Select
                              testId="select-hermes-backend"
                              ariaLabel="Terminal Backend"
                              value={draft.hermesTerminalBackend}
                              searchable={false}
                              options={[
                                { value: "local", label: "Local Host" },
                                { value: "docker", label: "Docker" },
                              ]}
                              onChange={(val) => onPatchDraft({ hermesTerminalBackend: val })}
                            />
                          </div>
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Reasoning Effort</label>
                            <Select
                              testId="select-hermes-reasoning"
                              ariaLabel="Reasoning Effort"
                              value={draft.hermesReasoningEffort}
                              searchable={false}
                              options={[
                                { value: "low", label: "Low" },
                                { value: "medium", label: "Medium" },
                                { value: "high", label: "High" },
                              ]}
                              onChange={(val) => onPatchDraft({ hermesReasoningEffort: val })}
                            />
                          </div>
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>API Server Key</label>
                            <input
                              type="password"
                              className="v2-input"
                              placeholder="Auto-generated 64-char hex"
                              value={draft.hermesApiServerKey}
                              onChange={(e) => onPatchDraft({ hermesApiServerKey: e.target.value })}
                            />
                          </div>
                        </div>
                      )}

                      {draft.platform === "nod" && (
                        <div className="space-y-3">
                          <div>
                            <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Public URL</label>
                            <input
                              className="v2-input"
                              value={draft.nodPublicUrl}
                              onChange={(e) => onPatchDraft({ nodPublicUrl: e.target.value })}
                            />
                          </div>
                          <div className="grid grid-cols-3 gap-3">
                            <div>
                              <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Server RAM</label>
                              <input className="v2-input" value={draft.nodServerMemory} onChange={(e) => onPatchDraft({ nodServerMemory: e.target.value })} />
                            </div>
                            <div>
                              <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Browser RAM</label>
                              <input className="v2-input" value={draft.nodBrowserMemory} onChange={(e) => onPatchDraft({ nodBrowserMemory: e.target.value })} />
                            </div>
                            <div>
                              <label className="block text-[12px] mb-1" style={{ color: "var(--text-secondary)" }}>Workspace RAM</label>
                              <input className="v2-input" value={draft.nodWorkspaceMemory} onChange={(e) => onPatchDraft({ nodWorkspaceMemory: e.target.value })} />
                            </div>
                          </div>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              </div>

              <div className="flex items-center justify-between pt-2">
                <button type="button" onClick={() => onChangeStage("preflight")} className="v2-btn-secondary">
                  Back
                </button>
                <button
                  type="button"
                  data-testid="btn-start-deploy"
                  onClick={() => {
                    onChangeStage("deploy");
                    onDeploy();
                  }}
                  className="v2-btn-primary"
                >
                  Deploy {platform.name}
                </button>
              </div>
            </section>
          )}

          {/* STAGE 4: DEPLOY */}
          {stage === "deploy" && (
            <section data-testid="setup-stage-deploy" className="space-y-5">
              <div>
                <h2 className="text-[18px] font-semibold m-0 mb-1" style={{ color: "var(--text-primary)" }}>
                  {deployDone
                    ? `${platform.name} is ready`
                    : deployError
                      ? `${platform.name} deployment failed`
                      : `Deploying ${platform.name}...`}
                </h2>
                <p className="text-[13px] m-0" style={{ color: "var(--text-secondary)" }}>
                  {deployDone
                    ? `Running on ${draft.target === "cloud" ? `${draft.remoteUser}@${draft.remoteIp} (SSH tunnel active)` : `localhost:${draft.gatewayPort}`}.`
                    : deployStageLabel || "Preparing installation pipeline..."}
                </p>
              </div>

              {deployError && (
                <div
                  data-testid="deploy-error-banner"
                  className="rounded-xl p-3.5 border flex items-start gap-2.5 text-[12.5px]"
                  style={{
                    background: "var(--status-error-soft)",
                    borderColor: "rgba(239, 68, 68, 0.25)",
                    color: "var(--text-primary)",
                    wordBreak: "break-word",
                  }}
                >
                  <IconAlert size={16} className="shrink-0 mt-0.5" style={{ color: "var(--status-error)" }} />
                  <span>{deployError}</span>
                </div>
              )}

              <div>
                <div className="flex items-center gap-1.5 text-[12px] font-medium mb-1.5" style={{ color: "var(--text-muted)" }}>
                  <IconTerminal size={13} />
                  <span>Live deployment output</span>
                </div>
                <div className="v2-terminal min-h-[180px] max-h-[320px]" data-testid="deploy-terminal">
                  {deployLogs.length > 0 ? deployLogs.join("\n") : "Waiting for output..."}
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
                {deployDone ? (
                  <>
                    <div className="text-[12px] font-mono-code" style={{ color: "var(--text-muted)" }}>
                      CLI: {platform.cliHint}
                    </div>
                    <div className="flex items-center gap-2">
                      {platform.capabilities.webDashboard && dashboardUrl && (
                        <button
                          type="button"
                          data-testid="btn-deploy-web-ui"
                          onClick={() => onOpenDashboard(dashboardUrl)}
                          className="v2-btn-secondary"
                        >
                          <IconExternal size={14} />
                          <span>Open {platform.shortName} Web UI</span>
                        </button>
                      )}
                      <button
                        type="button"
                        data-testid="btn-deploy-open-workspace"
                        onClick={onFinishToWorkspace}
                        className="v2-btn-primary"
                      >
                        Open Workspace
                      </button>
                    </div>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      disabled={deploying}
                      onClick={() => onChangeStage("configure")}
                      className="v2-btn-secondary"
                    >
                      Back to Configure
                    </button>
                    {deployError && (
                      <button
                        type="button"
                        data-testid="btn-deploy-retry"
                        onClick={onDeploy}
                        className="v2-btn-primary"
                      >
                        Retry Deploy
                      </button>
                    )}
                  </>
                )}
              </div>
            </section>
          )}
        </div>
      </div>
    </main>
  );
}
