import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  configureEnvironment,
  controlService,
  getLmStudioModels,
  getOllamaModels,
  inspectEnvironment,
  installEnvironment,
  installPrereqFix,
  listenTaskLogs,
  openExternal,
  prepareChatBootstrap,
  readWorkspaceFiles,
  resolveDashboardLaunchUrl,
  runMaintenance,
  saveWorkspaceFiles,
  startProviderOAuth,
  startSshTunnel,
  stopSshTunnel,
  testSshConnection,
  verifyTunnelConnectivity,
} from "./core/api";
import { buildAgentConfigPayload } from "./core/configBuilder";
import { createSetupDraft } from "./core/defaults";
import { loadSavedProviderKeys, rememberProviderKey } from "./core/keyVault";
import {
  countManifestModels,
  loadBestManifest,
  loadInitialManifest,
  refreshManifestFromRemote,
  shouldAutoRefreshManifest,
} from "./core/modelManifest";
import { getPlatform } from "./core/platforms";
import {
  ensureDefaultEnvironments,
  getActiveEnvironmentId,
  loadThemePreference,
  saveThemePreference,
  setActiveEnvironmentId,
  upsertEnvironment,
} from "./core/storage";
import { ConnectionSupervisor } from "./core/transports/supervisor";
import type {
  AgentPlatform,
  AppView,
  ChatMessage,
  ChatThread,
  EnvironmentInspection,
  ModelManifest,
  RemoteConfig,
  SavedEnvironment,
  SavedProviderKey,
  ServiceStatus,
  SetupDraft,
  SetupStage,
  TargetEnvironment,
  ThemePreference,
} from "./core/types";
import InspectorDrawer from "./features/inspector/InspectorDrawer";
import CommandPalette from "./features/palette/CommandPalette";
import SetupStudio from "./features/setup/SetupStudio";
import Sidebar from "./features/shell/Sidebar";
import WorkspaceView from "./features/workspace/WorkspaceView";
import type { GatewayChatAgent } from "./lib/gatewayChat";

function buildRemoteFromEnv(env: SavedEnvironment, password = ""): RemoteConfig | null {
  if (env.type !== "cloud" || !env.remoteIp || !env.remoteUser) return null;
  return {
    ip: env.remoteIp,
    user: env.remoteUser,
    password: password || null,
    privateKeyPath: env.remotePrivateKeyPath || null,
  };
}

function buildRemoteFromDraft(draft: SetupDraft): RemoteConfig | null {
  if (draft.target !== "cloud" || !draft.remoteIp.trim() || !draft.remoteUser.trim()) return null;
  return {
    ip: draft.remoteIp.trim(),
    user: draft.remoteUser.trim(),
    password: draft.remotePassword || null,
    privateKeyPath: draft.remotePrivateKeyPath.trim() || null,
  };
}

function resolveSystemTheme(): "light" | "dark" {
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: light)").matches) {
    return "light";
  }
  return "dark";
}

export default function App() {
  // Model manifest (instant bundled/cached + non-blocking remote refresh)
  const initialManifest = useMemo(() => loadInitialManifest(), []);
  const [manifest, setManifest] = useState<ModelManifest>(initialManifest.manifest);
  const [manifestSource, setManifestSource] = useState<"bundled" | "cached" | "remote">(initialManifest.source);
  const [refreshingManifest, setRefreshingManifest] = useState(false);
  const [manifestFeedback, setManifestFeedback] = useState<{ kind: "ok" | "error"; text: string } | null>(null);
  const [savedProviderKeys, setSavedProviderKeys] = useState<SavedProviderKey[]>([]);

  // Environments
  const [environments, setEnvironments] = useState<SavedEnvironment[]>(() => ensureDefaultEnvironments());
  const [activeEnvId, setActiveEnvIdState] = useState<string>(() => {
    const envs = ensureDefaultEnvironments();
    const saved = getActiveEnvironmentId();
    return envs.some((e) => e.id === saved) ? saved! : envs[0].id;
  });

  const activeEnv = useMemo(
    () => environments.find((e) => e.id === activeEnvId) || environments[0],
    [environments, activeEnvId],
  );

  // Theme
  const [theme, setTheme] = useState<ThemePreference>(() => loadThemePreference());
  const [systemTheme, setSystemTheme] = useState<"light" | "dark">(resolveSystemTheme);
  const resolvedTheme = theme === "system" ? systemTheme : theme;

  // Navigation & Overlays
  const [view, setView] = useState<AppView>("workspace");
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);

  // Inspection Cache per Environment ID (makes switching instant!)
  const [inspections, setInspections] = useState<Record<string, EnvironmentInspection>>({});
  const [inspecting, setInspecting] = useState(false);
  const activeInspection = inspections[activeEnv.id] || null;

  // Chat Runtime State (owned by ConnectionSupervisor)
  const [connectionStatus, setConnectionStatus] = useState<"disconnected" | "connecting" | "connected" | "error">("disconnected");
  const [connectionError, setConnectionError] = useState<string | null>(null);
  const [agents, setAgents] = useState<GatewayChatAgent[]>([]);
  const [activeAgentId, setActiveAgentId] = useState<string>("main");
  const [threads, setThreads] = useState<ChatThread[]>([]);
  const [activeThreadKey, setActiveThreadKey] = useState<string>("main");
  const [messagesByThread, setMessagesByThread] = useState<Record<string, ChatMessage[]>>({});
  const [generating, setGenerating] = useState(false);

  // Setup Studio State (strictly isolated from workspace inspection so background refreshes never clobber setup!)
  const [setupStage, setSetupStage] = useState<SetupStage>("target");
  const [setupDraft, setSetupDraft] = useState<SetupDraft>(() =>
    createSetupDraft(activeEnv.platform, activeEnv.type, initialManifest.manifest),
  );
  const [inspectorDraft, setInspectorDraft] = useState<SetupDraft>(() =>
    createSetupDraft(activeEnv.platform, activeEnv.type, initialManifest.manifest),
  );
  const manifestRef = useRef<ModelManifest>(manifest);
  manifestRef.current = manifest;
  const [setupInspection, setSetupInspection] = useState<EnvironmentInspection | null>(null);
  const [dynamicModels, setDynamicModels] = useState<string[]>([]);
  const [fixingPrereqId, setFixingPrereqId] = useState<string | null>(null);

  // Streaming Task Logs & Operations
  const [deploying, setDeploying] = useState(false);
  const [deployDone, setDeployDone] = useState(false);
  const [deployError, setDeployError] = useState<string | null>(null);
  const [deployStageLabel, setDeployStageLabel] = useState("");
  const [deployLogs, setDeployLogs] = useState<string[]>([]);
  const [deployDashboardUrl, setDeployDashboardUrl] = useState<string | null>(null);

  const [serviceBusy, setServiceBusy] = useState(false);
  const [serviceLogs, setServiceLogs] = useState<string[]>([]);
  const [inspectorBusy, setInspectorBusy] = useState(false);
  const [inspectorLogs, setInspectorLogs] = useState<string[]>([]);

  const activeTaskTargetRef = useRef<{ taskId: string; target: "deploy" | "service" | "inspector" } | null>(null);
  const sshPasswordsRef = useRef<Record<string, string>>({});

  // Apply theme to document instantaneously (zero mid-transition flash)
  useEffect(() => {
    const root = document.documentElement;
    root.classList.add("v2-theme-switching");
    root.dataset.theme = resolvedTheme;
    void root.offsetHeight;
    root.classList.remove("v2-theme-switching");
  }, [resolvedTheme]);

  useEffect(() => {
    const mq = window.matchMedia?.("(prefers-color-scheme: light)");
    if (!mq) return;
    const onChange = () => setSystemTheme(mq.matches ? "light" : "dark");
    mq.addEventListener?.("change", onChange);
    return () => mq.removeEventListener?.("change", onChange);
  }, []);

  // Global keyboard shortcuts (Cmd+K / Ctrl+K, Esc)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((open) => !open);
      } else if (e.key === "Escape") {
        setPaletteOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // Load best manifest on mount + background refresh when stale
  useEffect(() => {
    let cancelled = false;
    void loadBestManifest().then((res) => {
      if (!cancelled) {
        setManifest(res.manifest);
        setManifestSource(res.source);
      }
    });
    void loadSavedProviderKeys().then((keys) => {
      if (!cancelled) {
        setSavedProviderKeys(keys);
      }
    });
    if (shouldAutoRefreshManifest()) {
      void refreshManifestFromRemote()
        .then((res) => {
          if (!cancelled && res.refreshed) {
            setManifest(res.manifest);
            setManifestSource(res.source);
          }
        })
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, []);

  // Subscribe to Tauri streaming task logs
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void listenTaskLogs((ev) => {
      const target = activeTaskTargetRef.current;
      if (!target || target.taskId !== ev.taskId || !ev.line) return;
      const append = (prev: string[]) => [...prev.slice(-240), ev.line];
      if (target.target === "deploy") setDeployLogs(append);
      else if (target.target === "service") setServiceLogs(append);
      else setInspectorLogs(append);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  // ConnectionSupervisor (single transport owner across all 3 agents)
  const supervisorRef = useRef<ConnectionSupervisor | null>(null);
  if (!supervisorRef.current) {
    supervisorRef.current = new ConnectionSupervisor({
      onStatus: (status, err) => {
        setConnectionStatus(status);
        setConnectionError(err || null);
      },
      onAgents: (list, defaultId) => {
        setAgents(list);
        setActiveAgentId(defaultId);
      },
      onThreads: (list) => {
        setThreads((prev) => {
          if (list.length === 1 && prev.length > 1) {
            const incoming = list[0];
            const idx = prev.findIndex((t) => t.key === incoming.key);
            if (idx >= 0) {
              const next = [...prev];
              next[idx] = { ...next[idx], ...incoming };
              return next;
            }
          }
          return list;
        });
        setActiveThreadKey((current) => {
          if (current && list.some((t) => t.key === current)) return current;
          return list[0]?.key || current;
        });
      },
      onMessages: (sessionKey, msgs) => {
        setMessagesByThread((prev) => ({ ...prev, [sessionKey]: msgs }));
      },
      onStreamDelta: (sessionKey, runId, text) => {
        setMessagesByThread((prev) => {
          const list = prev[sessionKey] || [];
          const idx = list.findIndex((m) => m.id === `stream-${runId}`);
          if (idx >= 0) {
            const next = [...list];
            next[idx] = { ...next[idx], text, streaming: true };
            return { ...prev, [sessionKey]: next };
          }
          return {
            ...prev,
            [sessionKey]: [
              ...list,
              { id: `stream-${runId}`, role: "assistant", text, timestamp: Date.now(), streaming: true },
            ],
          };
        });
      },
      onTurnComplete: (_sessionKey, _runId, err) => {
        setGenerating(false);
        if (err) setConnectionError(err);
      },
    });
  }

  useEffect(() => {
    return () => {
      supervisorRef.current?.disconnect();
    };
  }, []);

  // Batched fast environment inspection + auto-connect when running
  const inspectAndConnect = useCallback(
    async (env: SavedEnvironment) => {
      const remote = buildRemoteFromEnv(env, sshPasswordsRef.current[env.id] || "");
      setInspecting(true);
      setConnectionError(null);
      setAgents([]);
      setThreads([]);

      try {
        const snap = await inspectEnvironment(env.platform, remote);
        setInspections((prev) => ({ ...prev, [env.id]: snap }));
        setInspectorDraft(
          createSetupDraft(env.platform, env.type, manifestRef.current, snap.config, {
            ip: env.remoteIp,
            user: env.remoteUser,
            privateKeyPath: env.remotePrivateKeyPath,
          }),
        );

        if (env.platform === "openclaw" && snap.installed) {
          void readWorkspaceFiles(remote).then((files) => {
            setInspectorDraft((prev) => ({
              ...prev,
              identityMd: files.identity ?? prev.identityMd,
              userMd: files.user ?? prev.userMd,
              soulMd: files.soul ?? prev.soulMd,
            }));
          });
        }

        if (snap.serviceStatus === "running") {
          const port =
            typeof snap.config?.gateway_port === "number"
              ? snap.config.gateway_port
              : getPlatform(env.platform).defaultPort;
          const bootstrap = await prepareChatBootstrap(env.platform, port, remote);
          await supervisorRef.current?.attach(bootstrap);
        } else {
          supervisorRef.current?.disconnect();
        }
      } catch (err) {
        supervisorRef.current?.disconnect();
        setConnectionStatus("error");
        setConnectionError(err instanceof Error ? err.message : String(err));
      } finally {
        setInspecting(false);
      }
    },
    [],
  );

  // Inspect active environment whenever it changes
  useEffect(() => {
    setServiceLogs([]);
    setInspectorLogs([]);
    void inspectAndConnect(activeEnv);
  }, [activeEnv, inspectAndConnect]);

  // Dynamic local model discovery when Ollama/LM Studio is selected
  useEffect(() => {
    if (setupDraft.provider !== "ollama" && setupDraft.provider !== "lmstudio") {
      setDynamicModels([]);
      return;
    }
    const remote = buildRemoteFromDraft(setupDraft);
    const fetcher =
      setupDraft.provider === "ollama"
        ? getOllamaModels(remote)
        : getLmStudioModels(setupDraft.lmstudioBaseUrl, remote);
    void fetcher.then((models) => setDynamicModels(models));
  }, [setupDraft.provider, setupDraft.lmstudioBaseUrl, setupDraft.target, setupDraft.remoteIp, setupDraft.remoteUser]);

  const statusByEnvId = useMemo(() => {
    const map: Record<string, ServiceStatus> = {};
    for (const env of environments) {
      const snap = inspections[env.id];
      if (snap) map[env.id] = snap.serviceStatus;
    }
    if (serviceBusy) map[activeEnv.id] = "starting";
    return map;
  }, [environments, inspections, serviceBusy, activeEnv.id]);

  // Actions
  const handleSelectEnvironment = (envId: string) => {
    setActiveEnvIdState(envId);
    setActiveEnvironmentId(envId);
    setView("workspace");
  };

  const handleOpenSetup = (platformOverride?: AgentPlatform) => {
    const targetPlatform = platformOverride || activeEnv.platform;
    const targetType = platformOverride ? "local" : activeEnv.type;
    const existingSnap = !platformOverride ? activeInspection : null;
    setSetupDraft(
      createSetupDraft(targetPlatform, targetType, manifestRef.current, existingSnap?.config, {
        ip: !platformOverride ? activeEnv.remoteIp : "",
        user: !platformOverride ? activeEnv.remoteUser : "ubuntu",
        privateKeyPath: !platformOverride ? activeEnv.remotePrivateKeyPath : "",
      }),
    );
    setSetupInspection(existingSnap);
    setSetupStage("target");
    setDeployDone(false);
    setDeployError(null);
    setDeployLogs([]);
    setView("setup");
  };

  const handleRunPreflight = async (draftOverride?: SetupDraft) => {
    const current = draftOverride || setupDraft;
    const remote = buildRemoteFromDraft(current);
    setInspecting(true);
    try {
      const snap = await inspectEnvironment(current.platform, remote);
      setSetupInspection(snap);
      if (snap.config) {
        setSetupDraft((prev) => ({
          ...createSetupDraft(prev.platform, prev.target, manifestRef.current, snap.config, {
            ip: prev.remoteIp,
            user: prev.remoteUser,
            privateKeyPath: prev.remotePrivateKeyPath,
          }),
          sshStatus: prev.sshStatus,
          remotePassword: prev.remotePassword,
        }));
      }
    } catch (err) {
      setSetupInspection(null);
      setDeployError(err instanceof Error ? err.message : String(err));
    } finally {
      setInspecting(false);
    }
  };

  const handleTestSsh = async () => {
    const remote = buildRemoteFromDraft(setupDraft);
    if (!remote) return;
    setSetupDraft((prev) => ({ ...prev, sshStatus: "checking", sshError: "" }));
    try {
      await testSshConnection(remote);
      setSetupDraft((prev) => ({ ...prev, sshStatus: "connected", sshError: "" }));
    } catch (err) {
      setSetupDraft((prev) => ({
        ...prev,
        sshStatus: "error",
        sshError: err instanceof Error ? err.message : String(err),
      }));
    }
  };

  const handleFixPrereq = async (action: string, prereqId: string) => {
    const taskId = `prereq-${Date.now()}`;
    setFixingPrereqId(prereqId);
    activeTaskTargetRef.current = { taskId, target: "deploy" };
    try {
      await installPrereqFix(action, taskId);
      await handleRunPreflight();
    } finally {
      setFixingPrereqId(null);
      activeTaskTargetRef.current = null;
    }
  };

  const handleOpenDashboard = async (
    platform: AgentPlatform,
    remote: RemoteConfig | null,
    fallbackUrl: string,
  ) => {
    try {
      const authenticatedUrl = await resolveDashboardLaunchUrl(platform, remote);
      if (authenticatedUrl && authenticatedUrl.trim()) {
        await openExternal(authenticatedUrl);
        return;
      }
    } catch {
      // Fall back to plain dashboard URL if running outside Tauri or CLI unavailable.
    }
    await openExternal(fallbackUrl);
  };

  const handleRefreshManifest = async () => {
    setRefreshingManifest(true);
    setManifestFeedback(null);
    try {
      const res = await refreshManifestFromRemote();
      setManifest(res.manifest);
      setManifestSource(res.source);
      const total = countManifestModels(res.manifest);
      let hostLabel = "remote catalog";
      try {
        if (res.remoteUrl.startsWith("http")) {
          hostLabel = new URL(res.remoteUrl).hostname;
        }
      } catch {
        // Keep generic label
      }
      setManifestFeedback({
        kind: "ok",
        text: res.refreshed
          ? `Updated ${total} models from ${hostLabel}`
          : `Already up to date (${total} models)`,
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setManifestFeedback({
        kind: "error",
        text: `Refresh failed: ${msg}`,
      });
    } finally {
      setRefreshingManifest(false);
    }
  };

  const handleDeploy = async () => {
    const current = setupDraft;
    const info = getPlatform(current.platform);
    const remote = buildRemoteFromDraft(current);
    const taskId = `deploy-${Date.now()}`;
    activeTaskTargetRef.current = { taskId, target: "deploy" };
    setDeploying(true);
    setDeployDone(false);
    setDeployError(null);
    setDeployLogs([`Starting ${info.name} deployment (${current.target === "cloud" ? `${current.remoteUser}@${current.remoteIp}` : "Local"})...`]);

    try {
      if (!setupInspection?.installed) {
        setDeployStageLabel(`Installing ${info.name}...`);
        setDeployLogs((prev) => [...prev, `→ Installing ${info.name}...`]);
        await installEnvironment(current.platform, remote, taskId);
      }

      setDeployStageLabel(`Configuring ${info.name}...`);
      setDeployLogs((prev) => [...prev, `→ Writing ${info.name} configuration...`]);
      const payload = buildAgentConfigPayload(current);
      await configureEnvironment(current.platform, payload, remote);
      if (current.apiKey.trim()) {
        const refreshedKeys = await rememberProviderKey(current.provider, current.apiKey, info.name);
        setSavedProviderKeys(refreshedKeys);
      }

      setDeployStageLabel(`Starting ${info.name} service...`);
      setDeployLogs((prev) => [...prev, `→ Starting ${info.name} service...`]);
      await controlService(current.platform, "start", remote, taskId);

      const port = (payload.gateway_port as number) || info.defaultPort;
      if (remote) {
        setDeployStageLabel("Establishing & verifying SSH tunnel...");
        setDeployLogs((prev) => [...prev, `→ Opening SSH tunnel to remote port ${port}...`]);
        try {
          await startSshTunnel(remote, port);
        } catch (err) {
          if (!String(err).includes("already running")) throw err;
        }
        const ok = await verifyTunnelConnectivity(current.platform, remote, port);
        if (!ok) {
          throw new Error(`SSH tunnel to ${info.name} on port ${port} did not respond.`);
        }
        setDeployDashboardUrl(
          current.platform === "hermes" ? "http://127.0.0.1:28789/v1" : "http://127.0.0.1:28789",
        );
      } else {
        setDeployDashboardUrl(
          current.platform === "hermes" ? `http://127.0.0.1:${port}/v1` : `http://127.0.0.1:${port}`,
        );
      }

      const saved = upsertEnvironment({
        platform: current.platform,
        type: current.target,
        remoteIp: current.remoteIp.trim() || undefined,
        remoteUser: current.remoteUser.trim() || undefined,
        remotePrivateKeyPath: current.remotePrivateKeyPath.trim() || undefined,
      });
      if (current.remotePassword) {
        sshPasswordsRef.current[saved.id] = current.remotePassword;
      }
      setEnvironments(ensureDefaultEnvironments());
      setActiveEnvIdState(saved.id);
      setActiveEnvironmentId(saved.id);

      setDeployLogs((prev) => [...prev, `✓ ${info.name} deployed and verified.`]);
      setDeployDone(true);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setDeployError(msg);
      setDeployLogs((prev) => [...prev, `✗ Error: ${msg}`]);
    } finally {
      setDeploying(false);
      activeTaskTargetRef.current = null;
    }
  };

  const handleStartActiveService = async (action: "start" | "stop" | "restart" = "start") => {
    const info = getPlatform(activeEnv.platform);
    const remote = buildRemoteFromEnv(activeEnv, sshPasswordsRef.current[activeEnv.id] || "");
    const taskId = `svc-${Date.now()}`;
    activeTaskTargetRef.current = { taskId, target: inspectorOpen ? "inspector" : "service" };
    setServiceBusy(true);
    setInspectorBusy(true);
    const initialLine = `→ Running ${action} for ${info.name}...`;
    if (inspectorOpen) setInspectorLogs([initialLine]);
    else setServiceLogs([initialLine]);

    try {
      await controlService(activeEnv.platform, action, remote, taskId);
      const doneLine = `✓ ${info.name} ${action} completed.`;
      if (inspectorOpen) setInspectorLogs((prev) => [...prev, doneLine]);
      else setServiceLogs((prev) => [...prev, doneLine]);
      await inspectAndConnect(activeEnv);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      const errLine = `✗ ${msg}`;
      if (inspectorOpen) setInspectorLogs((prev) => [...prev, errLine]);
      else setServiceLogs((prev) => [...prev, errLine]);
      setConnectionError(msg);
    } finally {
      setServiceBusy(false);
      setInspectorBusy(false);
      activeTaskTargetRef.current = null;
    }
  };

  const handleSaveSettings = async (applyRaw: boolean) => {
    const remote = buildRemoteFromEnv(activeEnv, sshPasswordsRef.current[activeEnv.id] || "");
    setInspectorBusy(true);
    setInspectorLogs([`→ Saving ${getPlatform(activeEnv.platform).name} configuration...`]);
    try {
      const payload = buildAgentConfigPayload(inspectorDraft, { applyRawConfig: applyRaw });
      await configureEnvironment(activeEnv.platform, payload, remote);
      if (inspectorDraft.apiKey.trim()) {
        const refreshedKeys = await rememberProviderKey(
          inspectorDraft.provider,
          inspectorDraft.apiKey,
          getPlatform(activeEnv.platform).name,
        );
        setSavedProviderKeys(refreshedKeys);
      }
      setInspectorLogs((prev) => [...prev, "→ Restarting service to apply changes..."]);
      await controlService(activeEnv.platform, "restart", remote, `restart-${Date.now()}`);
      setInspectorLogs((prev) => [...prev, "✓ Configuration saved and applied."]);
      await inspectAndConnect(activeEnv);
    } catch (err) {
      setInspectorLogs((prev) => [...prev, `✗ ${err instanceof Error ? err.message : String(err)}`]);
    } finally {
      setInspectorBusy(false);
    }
  };

  const handleMaintenanceAction = async (action: "repair" | "audit" | "update" | "uninstall") => {
    const remote = buildRemoteFromEnv(activeEnv, sshPasswordsRef.current[activeEnv.id] || "");
    const taskId = `maint-${Date.now()}`;
    activeTaskTargetRef.current = { taskId, target: "inspector" };
    setInspectorBusy(true);
    setInspectorLogs([`→ Running ${action} on ${getPlatform(activeEnv.platform).name}...`]);
    try {
      const out = await runMaintenance(activeEnv.platform, action, remote, taskId);
      if (out?.trim()) setInspectorLogs((prev) => [...prev, out.trim()]);
      setInspectorLogs((prev) => [...prev, `✓ ${action} completed.`]);
      await inspectAndConnect(activeEnv);
    } catch (err) {
      setInspectorLogs((prev) => [...prev, `✗ ${err instanceof Error ? err.message : String(err)}`]);
    } finally {
      setInspectorBusy(false);
      activeTaskTargetRef.current = null;
    }
  };

  const handleSendMessage = async (text: string) => {
    const key = activeThreadKey || (activeEnv.platform === "nod" ? "nod" : "main");
    setMessagesByThread((prev) => ({
      ...prev,
      [key]: [
        ...(prev[key] || []),
        { id: `user-${Date.now()}`, role: "user", text, timestamp: Date.now() },
      ],
    }));
    setGenerating(true);
    try {
      await supervisorRef.current?.sendMessage(key, text);
    } catch (err) {
      setGenerating(false);
      setConnectionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleResetChat = async () => {
    const key = activeThreadKey || (activeEnv.platform === "nod" ? "nod" : "main");
    setGenerating(false);
    await supervisorRef.current?.reset(key);
  };

  const handleChangeTheme = (next: ThemePreference) => {
    setTheme(next);
    saveThemePreference(next);
  };

  return (
    <div className="h-screen w-screen overflow-hidden flex" data-testid="v2-app-shell">
      <Sidebar
        environments={environments}
        activeEnv={activeEnv}
        statusByEnvId={statusByEnvId}
        threads={threads}
        activeThreadKey={activeThreadKey}
        view={view}
        theme={theme}
        resolvedTheme={resolvedTheme}
        inspectorOpen={inspectorOpen}
        onSelectEnvironment={handleSelectEnvironment}
        onAddEnvironment={(plat) => handleOpenSetup(plat)}
        onNewChat={() => {
          setView("workspace");
          void handleResetChat();
        }}
        onSelectThread={(key) => {
          setActiveThreadKey(key);
          setView("workspace");
          supervisorRef.current?.setSessionKey(key);
        }}
        onOpenSetup={() => handleOpenSetup()}
        onToggleInspector={() => setInspectorOpen((o) => !o)}
        onOpenPalette={() => setPaletteOpen(true)}
        onChangeTheme={handleChangeTheme}
      />

      {view === "setup" ? (
        <SetupStudio
          stage={setupStage}
          draft={setupDraft}
          inspection={setupInspection}
          inspecting={inspecting}
          manifest={manifest}
          manifestSource={manifestSource}
          manifestFeedback={manifestFeedback}
          refreshingManifest={refreshingManifest}
          savedKeys={savedProviderKeys}
          dynamicModels={dynamicModels}
          deploying={deploying}
          deployDone={deployDone}
          deployError={deployError}
          deployStageLabel={deployStageLabel}
          deployLogs={deployLogs}
          fixingPrereqId={fixingPrereqId}
          dashboardUrl={deployDashboardUrl}
          resolvedTheme={resolvedTheme}
          onChangeStage={setSetupStage}
          onPatchDraft={(patch) => setSetupDraft((prev) => ({ ...prev, ...patch }))}
          onSelectPlatform={(nextPlatform) => {
            setSetupDraft((prev) =>
              createSetupDraft(nextPlatform, prev.target, manifestRef.current, null, {
                ip: prev.remoteIp,
                user: prev.remoteUser,
                privateKeyPath: prev.remotePrivateKeyPath,
              }),
            );
          }}
          onSelectTarget={(nextTarget: TargetEnvironment) => {
            setSetupDraft((prev) => ({
              ...prev,
              target: nextTarget,
              nodPublicUrl:
                prev.platform === "nod"
                  ? nextTarget === "cloud"
                    ? "http://127.0.0.1:28789"
                    : `http://localhost:${prev.gatewayPort}`
                  : prev.nodPublicUrl,
            }));
          }}
          onTestSsh={handleTestSsh}
          onRunPreflight={() => void handleRunPreflight()}
          onFixPrereq={(act, id) => void handleFixPrereq(act, id)}
          onRefreshManifest={() => void handleRefreshManifest()}
          onStartOAuth={(provider) => {
            const oauthId = provider === "openai" ? "openai-codex" : "google-gemini-cli";
            void startProviderOAuth(setupDraft.platform, provider, oauthId, oauthId, buildRemoteFromDraft(setupDraft)).catch(() => {});
          }}
          onDeploy={() => void handleDeploy()}
          onFinishToWorkspace={() => {
            setView("workspace");
            void inspectAndConnect(activeEnv);
          }}
          onCancel={() => setView("workspace")}
          onOpenDashboard={(url) =>
            void handleOpenDashboard(setupDraft.platform, buildRemoteFromDraft(setupDraft), url)
          }
        />
      ) : (
        <WorkspaceView
          env={activeEnv}
          inspection={activeInspection}
          inspecting={inspecting}
          connectionStatus={connectionStatus}
          connectionError={connectionError}
          agents={agents}
          activeAgentId={activeAgentId}
          messages={messagesByThread[activeThreadKey] || []}
          generating={generating}
          startingService={serviceBusy}
          serviceLogs={serviceLogs}
          resolvedTheme={resolvedTheme}
          onSelectAgent={(id) => {
            setActiveAgentId(id);
            setActiveThreadKey(id);
            supervisorRef.current?.setSessionKey(id);
          }}
          onSendMessage={(text) => void handleSendMessage(text)}
          onStopGeneration={() => {
            setGenerating(false);
            void supervisorRef.current?.abort(activeThreadKey);
          }}
          onResetChat={() => void handleResetChat()}
          onStartService={() => void handleStartActiveService("start")}
          onRetryConnect={() => void inspectAndConnect(activeEnv)}
          onOpenSetup={() => handleOpenSetup()}
          onOpenInspector={() => setInspectorOpen(true)}
          onOpenDashboard={(url) =>
            void handleOpenDashboard(
              activeEnv.platform,
              buildRemoteFromEnv(activeEnv, sshPasswordsRef.current[activeEnv.id] || ""),
              url,
            )
          }
        />
      )}

      {inspectorOpen && (
        <InspectorDrawer
          env={activeEnv}
          inspection={activeInspection}
          draft={inspectorDraft}
          manifest={manifest}
          manifestSource={manifestSource}
          manifestFeedback={manifestFeedback}
          refreshingManifest={refreshingManifest}
          savedKeys={savedProviderKeys}
          busy={inspectorBusy}
          taskLogs={inspectorLogs}
          onClose={() => setInspectorOpen(false)}
          onPatchDraft={(patch) => setInspectorDraft((prev) => ({ ...prev, ...patch }))}
          onSaveSettings={(applyRaw) => void handleSaveSettings(applyRaw)}
          onServiceAction={(act) => void handleStartActiveService(act)}
          onMaintenanceAction={(act) => void handleMaintenanceAction(act)}
          onRefreshManifest={() => void handleRefreshManifest()}
          onOpenSetup={() => {
            setInspectorOpen(false);
            handleOpenSetup();
          }}
          onToggleTunnel={async () => {
            const remote = buildRemoteFromEnv(activeEnv, sshPasswordsRef.current[activeEnv.id] || "");
            if (!remote) return;
            setInspectorBusy(true);
            try {
              if (activeInspection?.tunnelActive) {
                await stopSshTunnel();
              } else {
                await startSshTunnel(remote, inspectorDraft.gatewayPort || getPlatform(activeEnv.platform).defaultPort);
              }
              await inspectAndConnect(activeEnv);
            } finally {
              setInspectorBusy(false);
            }
          }}
          onOpenDashboard={(url) =>
            void handleOpenDashboard(
              activeEnv.platform,
              buildRemoteFromEnv(activeEnv, sshPasswordsRef.current[activeEnv.id] || ""),
              url,
            )
          }
          onSaveWorkspaceFiles={async (files) => {
            setInspectorBusy(true);
            try {
              await saveWorkspaceFiles(buildRemoteFromEnv(activeEnv), files);
              setInspectorLogs((prev) => [...prev, "✓ Workspace markdown files saved."]);
            } finally {
              setInspectorBusy(false);
            }
          }}
        />
      )}

      <CommandPalette
        open={paletteOpen}
        environments={environments}
        onClose={() => setPaletteOpen(false)}
        onSelectEnvironment={handleSelectEnvironment}
        onNewChat={() => {
          setView("workspace");
          void handleResetChat();
        }}
        onOpenSetup={() => handleOpenSetup()}
        onRefreshManifest={() => void handleRefreshManifest()}
        onToggleInspector={() => setInspectorOpen((o) => !o)}
      />
    </div>
  );
}
