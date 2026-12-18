use std::time::Instant;

use crate::core::adapter::{
    EnvironmentInspection, MaintenanceAction, PlatformAdapter, PrereqItem, ServiceAction,
    ServiceStatus,
};
use crate::core::env::invalidate_local_env_cache;
use crate::core::host::{ExecutionHost, TargetKind};
use crate::error::ClawError;
use crate::install::{is_supported_openclaw_node_version, OPENCLAW_NPM_PACKAGE};
use crate::platforms::hermes::{
    build_structured_hermes_files, parse_hermes_version_output, HERMES_GATEWAY_BACKGROUND_COMMAND,
    HERMES_INSTALL_COMMAND,
};
const DEFAULT_HERMES_PORT: u16 = 8642;
use crate::platforms::nod::{
    build_structured_nod_env, nod_compose_command, nod_install_command, nod_maintenance_command,
    DEFAULT_NOD_PORT, NOD_DOCKER_ENV_PREAMBLE,
};
use crate::platforms::types::AgentPlatform;
use crate::ssh::REMOTE_TUNNEL_LOCAL_PORT;
use crate::system::shell_single_quote;
use crate::types::{AgentConfig, GatewayChatBootstrap, RemoteInfo};

pub fn adapter_for(platform: AgentPlatform) -> Box<dyn PlatformAdapter> {
    match platform {
        AgentPlatform::Openclaw => Box::new(OpenClawAdapter),
        AgentPlatform::Hermes => Box::new(HermesAdapter),
        AgentPlatform::Nod => Box::new(NodAdapter),
    }
}

fn target_label(kind: TargetKind) -> String {
    match kind {
        TargetKind::Local => "local".to_string(),
        TargetKind::Remote => "cloud".to_string(),
    }
}

fn parse_kv_lines(raw: &str) -> std::collections::HashMap<String, String> {
    raw.lines()
        .filter_map(|line| {
            let (k, v) = line.split_once('=')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

// ============================================================================
// OpenClaw Adapter
// ============================================================================
pub struct OpenClawAdapter;

impl PlatformAdapter for OpenClawAdapter {
    fn platform(&self) -> AgentPlatform {
        AgentPlatform::Openclaw
    }

    fn inspect(
        &self,
        host: &dyn ExecutionHost,
        tunnel_active: bool,
    ) -> Result<EnvironmentInspection, ClawError> {
        let started = Instant::now();
        let home = host.home_dir()?;

        // Single batched shell probe for Node, Git, OpenClaw CLI, and version.
        let probe_cmd = "\
          echo \"NODE=$(node -v 2>/dev/null || echo MISSING)\"; \
          echo \"GIT=$(git --version 2>/dev/null | head -n 1 || echo MISSING)\"; \
          echo \"CLI=$(openclaw --version 2>/dev/null | head -n 1 || echo MISSING)\"";
        let kv = parse_kv_lines(&host.exec(probe_cmd).unwrap_or_default());

        let node_ver = kv.get("NODE").map(String::as_str).unwrap_or("MISSING");
        let node_ok = node_ver != "MISSING" && is_supported_openclaw_node_version(node_ver);
        let node_detail = if node_ver == "MISSING" {
            "Node.js 24.16+ (or 26.1+) not found".to_string()
        } else if node_ok {
            format!("{} (supported)", node_ver)
        } else {
            format!("{} detected — OpenClaw requires 24.16+ or 26.1+", node_ver)
        };

        let git_raw = kv.get("GIT").map(String::as_str).unwrap_or("MISSING");
        let git_ok = git_raw != "MISSING" && !git_raw.is_empty();

        let cli_raw = kv.get("CLI").map(String::as_str).unwrap_or("MISSING");
        let installed = cli_raw != "MISSING" && !cli_raw.is_empty();
        let version = if installed {
            cli_raw.to_string()
        } else {
            "Not installed".to_string()
        };

        let cfg_path = format!("{}/.openclaw/openclaw.json", home);
        let has_config = host.file_exists(&cfg_path);

        let config_struct = if installed && has_config {
            match host.target_kind() {
                TargetKind::Local => crate::config::get_current_config(None).ok(),
                TargetKind::Remote => None,
            }
        } else {
            None
        };

        let port = config_struct.as_ref().map(|c| c.gateway_port).unwrap_or(18789);
        let config = config_struct.and_then(|c| serde_json::to_value(c).ok());
        let running = installed && host.tcp_port_open("127.0.0.1", port);

        let service_status = if !installed {
            ServiceStatus::NotInstalled
        } else if running {
            ServiceStatus::Running
        } else {
            ServiceStatus::Stopped
        };

        let dashboard_url = if installed {
            Some(if host.target_kind() == TargetKind::Remote {
                format!("http://127.0.0.1:{}", REMOTE_TUNNEL_LOCAL_PORT)
            } else {
                format!("http://127.0.0.1:{}", port)
            })
        } else {
            None
        };

        let prereqs = vec![
            PrereqItem {
                id: "node".into(),
                label: "Node.js 24.16+ / 26.1+".into(),
                ok: node_ok,
                severity: "required".into(),
                detail: node_detail,
                fix_action: if !node_ok {
                    Some("install_node".into())
                } else {
                    None
                },
            },
            PrereqItem {
                id: "git".into(),
                label: "Git".into(),
                ok: git_ok,
                severity: "recommended".into(),
                detail: if git_ok {
                    git_raw.to_string()
                } else {
                    "Not installed".to_string()
                },
                fix_action: None,
            },
        ];

        let ready_to_install = match host.target_kind() {
            TargetKind::Local => node_ok,
            TargetKind::Remote => true, // Remote setup auto-installs Node 24 LTS if missing
        };

        let status_detail = match service_status {
            ServiceStatus::NotInstalled => Some("OpenClaw is not installed yet.".into()),
            ServiceStatus::Stopped => {
                Some(format!("OpenClaw gateway is not listening on port {}.", port))
            }
            ServiceStatus::Running => Some(format!("OpenClaw gateway running on port {}.", port)),
            _ => None,
        };

        Ok(EnvironmentInspection {
            platform: AgentPlatform::Openclaw,
            target: target_label(host.target_kind()),
            service_status,
            installed,
            version,
            prereqs,
            ready_to_install,
            config,
            dashboard_url,
            tunnel_active,
            status_detail,
            inspect_duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn install(
        &self,
        host: &dyn ExecutionHost,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let cmd = if host.target_kind() == TargetKind::Remote {
            format!(
                "if ! node -v 2>/dev/null | grep -Eq '^v(24\\.(1[6-9]|[2-9][0-9])|2[6-9]\\.)'; then \
                   if [ \"$(uname -s)\" = \"Linux\" ]; then \
                     SUDO=\"\"; [ \"$(id -u)\" != \"0\" ] && SUDO=\"sudo \"; \
                     curl -fsSL https://deb.nodesource.com/setup_24.x | ${{SUDO}}bash - && ${{SUDO}}apt-get install -y nodejs; \
                   fi; \
                 fi && npm install -g {}",
                OPENCLAW_NPM_PACKAGE
            )
        } else {
            format!("npm install -g {}", OPENCLAW_NPM_PACKAGE)
        };
        let out = host.exec_streaming(&cmd, on_log)?;
        if host.target_kind() == TargetKind::Local {
            invalidate_local_env_cache();
        }
        Ok(out)
    }

    fn configure(&self, _host: &dyn ExecutionHost, _config: &AgentConfig) -> Result<String, ClawError> {
        Ok("Configured via OpenClaw config pipeline".into())
    }

    fn service(
        &self,
        host: &dyn ExecutionHost,
        action: ServiceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let cmd = match action {
            ServiceAction::Start => {
                "(openclaw doctor --fix --non-interactive || openclaw doctor --fix --yes || true) && (openclaw gateway install --force --allow-unconfigured || openclaw gateway install --force || true) && (openclaw gateway start || openclaw gateway restart)"
            }
            ServiceAction::Stop => "openclaw gateway stop --force || openclaw gateway stop || true",
            ServiceAction::Restart => {
                "(openclaw doctor --fix --non-interactive || openclaw doctor --fix --yes || true) && (openclaw gateway stop --force || openclaw gateway stop || true) && (openclaw gateway start || openclaw gateway restart)"
            }
        };
        host.exec_streaming(cmd, on_log)
    }

    fn maintenance(
        &self,
        host: &dyn ExecutionHost,
        action: MaintenanceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let cmd = match action {
            MaintenanceAction::Repair => "openclaw doctor --repair --yes || openclaw doctor --repair",
            MaintenanceAction::Audit => "openclaw security audit --fix",
            MaintenanceAction::Update => {
                return {
                    let install_out = self.install(host, on_log)?;
                    let restart_out = self.service(host, ServiceAction::Restart, on_log)?;
                    Ok(format!("{}\n{}", install_out, restart_out))
                };
            }
            MaintenanceAction::Uninstall => {
                "(openclaw gateway stop --force || openclaw gateway stop || true) && (openclaw gateway uninstall || true) && (npm uninstall -g openclaw || true) && rm -rf \"$HOME/.openclaw\""
            }
        };
        host.exec_streaming(cmd, on_log)
    }

    fn chat_bootstrap(
        &self,
        host: &dyn ExecutionHost,
        tunnel_port: Option<u16>,
    ) -> Result<GatewayChatBootstrap, ClawError> {
        let port = tunnel_port.unwrap_or(18789);
        Ok(GatewayChatBootstrap {
            ws_url: format!("ws://127.0.0.1:{}", port),
            auth_token: String::new(),
            target_environment: target_label(host.target_kind()),
            gateway_port: port,
            tunnel_active: tunnel_port.is_some(),
            openclaw_version: "OpenClaw".into(),
            platform: Some("openclaw".into()),
            chat_transport: Some("openclaw-ws".into()),
            api_base_url: None,
            api_key: None,
            supports_runs: Some(false),
            supports_agent_discovery: Some(true),
        })
    }
}

// ============================================================================
// Hermes Agent Adapter
// ============================================================================
pub struct HermesAdapter;

impl PlatformAdapter for HermesAdapter {
    fn platform(&self) -> AgentPlatform {
        AgentPlatform::Hermes
    }

    fn inspect(
        &self,
        host: &dyn ExecutionHost,
        tunnel_active: bool,
    ) -> Result<EnvironmentInspection, ClawError> {
        let started = Instant::now();
        let home = host.home_dir()?;
        let hermes_home = format!("{}/.hermes", home);

        let probe_cmd = format!(
            "export HERMES_HOME={hh}; \
             echo \"GIT=$(git --version 2>/dev/null | head -n 1 || echo MISSING)\"; \
             echo \"PY=$(python3 --version 2>/dev/null | head -n 1 || echo MISSING)\"; \
             echo \"VER=$(hermes --version 2>/dev/null | head -n 1 || echo MISSING)\"",
            hh = shell_single_quote(&hermes_home)
        );
        let kv = parse_kv_lines(&host.exec(&probe_cmd).unwrap_or_default());

        let git_raw = kv.get("GIT").map(String::as_str).unwrap_or("MISSING");
        let git_ok = git_raw != "MISSING" && !git_raw.is_empty();
        let py_raw = kv.get("PY").map(String::as_str).unwrap_or("MISSING");
        let py_ok = py_raw != "MISSING" && !py_raw.is_empty();

        let ver_raw = kv.get("VER").map(String::as_str).unwrap_or("MISSING");
        let installed = ver_raw != "MISSING" && !ver_raw.is_empty();
        let version = if installed {
            let parsed = parse_hermes_version_output(ver_raw);
            if parsed.is_empty() {
                ver_raw.to_string()
            } else {
                parsed
            }
        } else {
            "Not installed".to_string()
        };

        let env_path = format!("{}/.env", hermes_home);
        let env_content = host.read_file(&env_path).unwrap_or_default();
        let port = env_content
            .lines()
            .find_map(|l| l.trim().strip_prefix("API_SERVER_PORT="))
            .and_then(|v| v.trim().trim_matches('"').parse::<u16>().ok())
            .unwrap_or(DEFAULT_HERMES_PORT);

        let running = installed && host.tcp_port_open("127.0.0.1", port);

        let service_status = if !installed {
            ServiceStatus::NotInstalled
        } else if running {
            ServiceStatus::Running
        } else {
            ServiceStatus::Stopped
        };

        let dashboard_url = if installed {
            Some(if host.target_kind() == TargetKind::Remote {
                format!("http://127.0.0.1:{}/v1", REMOTE_TUNNEL_LOCAL_PORT)
            } else {
                format!("http://127.0.0.1:{}/v1", port)
            })
        } else {
            None
        };

        let prereqs = vec![
            PrereqItem {
                id: "git".into(),
                label: "Git".into(),
                ok: git_ok,
                severity: "required".into(),
                detail: if git_ok {
                    git_raw.to_string()
                } else {
                    "Git is required to install Hermes Agent".to_string()
                },
                fix_action: None,
            },
            PrereqItem {
                id: "python".into(),
                label: "Python 3 / uv runtime".into(),
                ok: py_ok,
                severity: "recommended".into(),
                detail: if py_ok {
                    py_raw.to_string()
                } else {
                    "Installed automatically via uv during setup".to_string()
                },
                fix_action: None,
            },
        ];

        let status_detail = match service_status {
            ServiceStatus::NotInstalled => Some("Hermes Agent is not installed yet.".into()),
            ServiceStatus::Stopped => {
                Some(format!("Hermes API server is not running on port {}.", port))
            }
            ServiceStatus::Running => Some(format!("Hermes API server running on port {}.", port)),
            _ => None,
        };

        Ok(EnvironmentInspection {
            platform: AgentPlatform::Hermes,
            target: target_label(host.target_kind()),
            service_status,
            installed,
            version,
            prereqs,
            ready_to_install: git_ok || host.target_kind() == TargetKind::Remote,
            config: None,
            dashboard_url,
            tunnel_active,
            status_detail,
            inspect_duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn install(
        &self,
        host: &dyn ExecutionHost,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let hermes_home = format!("{}/.hermes", home);
        host.mkdir_p(&hermes_home)?;
        let cmd = format!(
            "export HERMES_HOME={}; {}",
            shell_single_quote(&hermes_home),
            HERMES_INSTALL_COMMAND
        );
        let out = host.exec_streaming(&cmd, on_log)?;
        if host.target_kind() == TargetKind::Local {
            invalidate_local_env_cache();
        }
        Ok(out)
    }

    fn configure(&self, host: &dyn ExecutionHost, config: &AgentConfig) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let hermes_home = format!("{}/.hermes", home);
        host.mkdir_p(&hermes_home)?;

        let cfg_path = format!("{}/config.yaml", hermes_home);
        let env_path = format!("{}/.env", hermes_home);
        let existing_yaml = host.read_file(&cfg_path).unwrap_or_default();
        let existing_env = host.read_file(&env_path).unwrap_or_default();

        let (yaml_out, env_out) = if config.hermes_apply_raw_files.unwrap_or(false) {
            (
                config.hermes_raw_config_yaml.clone().unwrap_or(existing_yaml),
                config.hermes_raw_env.clone().unwrap_or(existing_env),
            )
        } else {
            build_structured_hermes_files(config, &existing_yaml, &existing_env)?
        };

        host.write_file(&cfg_path, &yaml_out, false)?;
        host.write_file(&env_path, &env_out, true)?;
        Ok("Hermes configuration saved.".into())
    }

    fn service(
        &self,
        host: &dyn ExecutionHost,
        action: ServiceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let hermes_home = format!("{}/.hermes", home);
        let hh = shell_single_quote(&hermes_home);
        let cmd = match action {
            ServiceAction::Stop => format!(
                "export HERMES_HOME={hh}; (hermes gateway stop 2>/dev/null || true); pkill -f 'hermes gateway' 2>/dev/null || true"
            ),
            ServiceAction::Start | ServiceAction::Restart => format!(
                "export HERMES_HOME={hh}; (hermes gateway stop 2>/dev/null || true); pkill -f 'hermes gateway' 2>/dev/null || true; sleep 0.3; {}",
                HERMES_GATEWAY_BACKGROUND_COMMAND
            ),
        };
        host.exec_streaming(&cmd, on_log)
    }

    fn maintenance(
        &self,
        host: &dyn ExecutionHost,
        action: MaintenanceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let hermes_home = format!("{}/.hermes", home);
        let hh = shell_single_quote(&hermes_home);
        let cmd = match action {
            MaintenanceAction::Repair => format!("export HERMES_HOME={hh}; hermes doctor"),
            MaintenanceAction::Audit => format!("export HERMES_HOME={hh}; hermes doctor"),
            MaintenanceAction::Update => {
                format!("export HERMES_HOME={hh}; hermes update --yes || hermes update")
            }
            MaintenanceAction::Uninstall => format!(
                "export HERMES_HOME={hh}; (hermes gateway stop 2>/dev/null || true); pkill -f 'hermes gateway' 2>/dev/null || true; rm -rf {hh}"
            ),
        };
        host.exec_streaming(&cmd, on_log)
    }

    fn chat_bootstrap(
        &self,
        host: &dyn ExecutionHost,
        tunnel_port: Option<u16>,
    ) -> Result<GatewayChatBootstrap, ClawError> {
        let home = host.home_dir()?;
        let env_path = format!("{}/.hermes/.env", home);
        let env_content = host.read_file(&env_path).unwrap_or_default();
        let port = env_content
            .lines()
            .find_map(|l| l.trim().strip_prefix("API_SERVER_PORT="))
            .and_then(|v| v.trim().trim_matches('"').parse::<u16>().ok())
            .unwrap_or(DEFAULT_HERMES_PORT);
        let api_key = env_content
            .lines()
            .find_map(|l| l.trim().strip_prefix("API_SERVER_KEY="))
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_default();
        let connect_port = tunnel_port.unwrap_or(port);

        Ok(GatewayChatBootstrap {
            ws_url: String::new(),
            auth_token: api_key.clone(),
            target_environment: target_label(host.target_kind()),
            gateway_port: port,
            tunnel_active: tunnel_port.is_some(),
            openclaw_version: "Hermes Agent".into(),
            platform: Some("hermes".into()),
            chat_transport: Some("hermes-api".into()),
            api_base_url: Some(format!("http://127.0.0.1:{}/v1", connect_port)),
            api_key: Some(api_key),
            supports_runs: Some(true),
            supports_agent_discovery: Some(false),
        })
    }
}

// ============================================================================
// n8n Nod Adapter
// ============================================================================
pub struct NodAdapter;

impl PlatformAdapter for NodAdapter {
    fn platform(&self) -> AgentPlatform {
        AgentPlatform::Nod
    }

    fn inspect(
        &self,
        host: &dyn ExecutionHost,
        tunnel_active: bool,
    ) -> Result<EnvironmentInspection, ClawError> {
        let started = Instant::now();
        let home = host.home_dir()?;
        let nod_home = format!("{}/.nod", home);
        let repo_dir = format!("{}/nod", nod_home);
        let self_host_dir = format!("{}/deployment/self-host", repo_dir);
        let compose_path = format!("{}/compose.yaml", self_host_dir);
        let env_path = format!("{}/.env", self_host_dir);

        // Single batched shell probe checking Docker daemon, Compose v2, Buildx, Docker RAM, Git, and Nod version.
        let probe_cmd = format!(
            "{preamble}\
             echo \"DOCKER=$(docker version --format '{{{{.Server.Version}}}}' 2>/dev/null || echo MISSING)\"; \
             echo \"MEM=$(docker info --format '{{{{.MemTotal}}}}' 2>/dev/null || echo 0)\"; \
             echo \"COMPOSE=$(docker compose version --short 2>/dev/null || (command -v docker-compose >/dev/null 2>&1 && docker-compose version --short 2>/dev/null) || echo MISSING)\"; \
             echo \"BUILDX=$(docker buildx version 2>/dev/null | head -n 1 || echo MISSING)\"; \
             echo \"GIT=$(git --version 2>/dev/null | head -n 1 || echo MISSING)\"; \
             if [ -d {repo}/.git ]; then \
               echo \"VER=$(git -C {repo} describe --tags --abbrev=0 2>/dev/null || echo nod-latest)\"; \
             else \
               echo \"VER=MISSING\"; \
             fi",
            preamble = NOD_DOCKER_ENV_PREAMBLE,
            repo = shell_single_quote(&repo_dir),
        );
        let kv = parse_kv_lines(&host.exec(&probe_cmd).unwrap_or_default());

        let docker_ver = kv.get("DOCKER").map(String::as_str).unwrap_or("MISSING");
        let docker_ok = docker_ver != "MISSING" && !docker_ver.is_empty();
        let compose_ver = kv.get("COMPOSE").map(String::as_str).unwrap_or("MISSING");
        let compose_ok = compose_ver != "MISSING" && !compose_ver.is_empty();
        let buildx_ver = kv.get("BUILDX").map(String::as_str).unwrap_or("MISSING");
        let buildx_ok = buildx_ver != "MISSING" && !buildx_ver.is_empty();
        let git_raw = kv.get("GIT").map(String::as_str).unwrap_or("MISSING");
        let git_ok = git_raw != "MISSING" && !git_raw.is_empty();

        let mem_bytes: u64 = kv
            .get("MEM")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let mem_gib = (mem_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
        let mem_ok = mem_bytes == 0 || mem_gib >= 5.5;

        let installed = host.file_exists(&compose_path);
        let ver_raw = kv.get("VER").map(String::as_str).unwrap_or("MISSING");
        let version = if installed && ver_raw != "MISSING" && !ver_raw.is_empty() {
            ver_raw.to_string()
        } else if installed {
            "nod-latest".to_string()
        } else {
            "Not installed".to_string()
        };

        let env_content = host.read_file(&env_path).unwrap_or_default();
        let port = env_content
            .lines()
            .find_map(|l| l.trim().strip_prefix("PORT="))
            .and_then(|v| v.trim().trim_matches('"').parse::<u16>().ok())
            .unwrap_or(DEFAULT_NOD_PORT);

        let running = installed && host.tcp_port_open("127.0.0.1", port);

        let service_status = if !installed {
            ServiceStatus::NotInstalled
        } else if running {
            ServiceStatus::Running
        } else {
            ServiceStatus::Stopped
        };

        let dashboard_url = if installed {
            Some(if host.target_kind() == TargetKind::Remote {
                format!("http://127.0.0.1:{}", REMOTE_TUNNEL_LOCAL_PORT)
            } else {
                format!("http://127.0.0.1:{}", port)
            })
        } else {
            None
        };

        let mut prereqs = vec![
            PrereqItem {
                id: "docker".into(),
                label: "Docker Engine".into(),
                ok: docker_ok,
                severity: "required".into(),
                detail: if docker_ok {
                    format!("Engine {} running", docker_ver)
                } else {
                    "Start Docker Desktop, OrbStack, or Colima".to_string()
                },
                fix_action: None,
            },
            PrereqItem {
                id: "compose".into(),
                label: "Docker Compose v2".into(),
                ok: compose_ok,
                severity: "required".into(),
                detail: if compose_ok {
                    format!("v{}", compose_ver.trim_start_matches('v'))
                } else {
                    "Install Compose v2 (brew install docker-compose)".to_string()
                },
                fix_action: if !compose_ok && host.target_kind() == TargetKind::Local {
                    Some("install_docker_plugins".into())
                } else {
                    None
                },
            },
            PrereqItem {
                id: "buildx".into(),
                label: "Docker Buildx (BuildKit)".into(),
                ok: buildx_ok,
                severity: "recommended".into(),
                detail: if buildx_ok {
                    "Available".to_string()
                } else {
                    "Auto-installed via Homebrew / apt during setup".to_string()
                },
                fix_action: if !buildx_ok && host.target_kind() == TargetKind::Local {
                    Some("install_docker_plugins".into())
                } else {
                    None
                },
            },
            PrereqItem {
                id: "git".into(),
                label: "Git".into(),
                ok: git_ok,
                severity: "required".into(),
                detail: if git_ok {
                    git_raw.to_string()
                } else {
                    "Git is required to clone n8n Nod".to_string()
                },
                fix_action: None,
            },
        ];

        if docker_ok && mem_bytes > 0 {
            prereqs.push(PrereqItem {
                id: "docker_ram".into(),
                label: "Docker VM Memory (6+ GiB recommended)".into(),
                ok: mem_ok,
                severity: "recommended".into(),
                detail: if mem_ok {
                    format!("{:.1} GiB allocated", mem_gib)
                } else {
                    format!(
                        "{:.1} GiB allocated — run `colima stop && colima start --cpu 4 --memory 8` to avoid build OOMs",
                        mem_gib
                    )
                },
                fix_action: None,
            });
        }

        let ready_to_install = match host.target_kind() {
            TargetKind::Local => docker_ok && compose_ok && git_ok,
            TargetKind::Remote => true, // Remote Linux installs Docker/Compose/Git automatically
        };

        let status_detail = match service_status {
            ServiceStatus::NotInstalled => Some("n8n Nod is not installed yet.".into()),
            ServiceStatus::Stopped => Some(format!(
                "n8n Nod Docker stack is stopped (nothing listening on port {}).",
                port
            )),
            ServiceStatus::Running => Some(format!("n8n Nod stack running on port {}.", port)),
            _ => None,
        };

        Ok(EnvironmentInspection {
            platform: AgentPlatform::Nod,
            target: target_label(host.target_kind()),
            service_status,
            installed,
            version,
            prereqs,
            ready_to_install,
            config: None,
            dashboard_url,
            tunnel_active,
            status_detail,
            inspect_duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn install(
        &self,
        host: &dyn ExecutionHost,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let nod_home = format!("{}/.nod", home);
        let cmd = nod_install_command(&nod_home, host.target_kind() == TargetKind::Remote);
        let out = host.exec_streaming(&cmd, on_log)?;
        if host.target_kind() == TargetKind::Local {
            invalidate_local_env_cache();
        }
        Ok(out)
    }

    fn configure(&self, host: &dyn ExecutionHost, config: &AgentConfig) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let nod_home = format!("{}/.nod", home);
        let self_host_dir = format!("{}/nod/deployment/self-host", nod_home);
        let env_path = format!("{}/.env", self_host_dir);
        host.mkdir_p(&self_host_dir)?;

        let existing_env = host.read_file(&env_path).unwrap_or_default();
        let next_env = if config.nod_apply_raw_env.unwrap_or(false) {
            config.nod_raw_env.clone().unwrap_or(existing_env)
        } else {
            build_structured_nod_env(config, &existing_env)
        };

        // Native local std::fs / remote SFTP write with 0600 permissions — zero heredoc bugs ever!
        host.write_file(&env_path, &next_env, true)?;
        Ok("n8n Nod .env configured.".into())
    }

    fn service(
        &self,
        host: &dyn ExecutionHost,
        action: ServiceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let self_host_dir = format!("{}/.nod/nod/deployment/self-host", home);
        let compose_args = match action {
            ServiceAction::Start => "up -d --build --wait",
            ServiceAction::Stop => "down",
            ServiceAction::Restart => "up -d --wait",
        };
        let cmd = nod_compose_command(&self_host_dir, compose_args);
        host.exec_streaming(&cmd, on_log)
    }

    fn maintenance(
        &self,
        host: &dyn ExecutionHost,
        action: MaintenanceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let home = host.home_dir()?;
        let nod_home = format!("{}/.nod", home);
        let action_str = match action {
            MaintenanceAction::Repair => "repair",
            MaintenanceAction::Audit => "audit",
            MaintenanceAction::Update => "update",
            MaintenanceAction::Uninstall => "uninstall",
        };
        let cmd = nod_maintenance_command(&nod_home, action_str).map_err(ClawError::System)?;
        host.exec_streaming(&cmd, on_log)
    }

    fn chat_bootstrap(
        &self,
        host: &dyn ExecutionHost,
        tunnel_port: Option<u16>,
    ) -> Result<GatewayChatBootstrap, ClawError> {
        let home = host.home_dir()?;
        let env_path = format!("{}/.nod/nod/deployment/self-host/.env", home);
        let env_content = host.read_file(&env_path).unwrap_or_default();
        let port = env_content
            .lines()
            .find_map(|l| l.trim().strip_prefix("PORT="))
            .and_then(|v| v.trim().trim_matches('"').parse::<u16>().ok())
            .unwrap_or(DEFAULT_NOD_PORT);
        let token = env_content
            .lines()
            .find_map(|l| l.trim().strip_prefix("NOD_AUTH_TOKEN="))
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_default();
        let connect_port = tunnel_port.unwrap_or(port);

        Ok(GatewayChatBootstrap {
            ws_url: String::new(),
            auth_token: token.clone(),
            target_environment: target_label(host.target_kind()),
            gateway_port: port,
            tunnel_active: tunnel_port.is_some(),
            openclaw_version: "n8n Nod".into(),
            platform: Some("nod".into()),
            chat_transport: Some("nod-api".into()),
            api_base_url: Some(format!("http://127.0.0.1:{}", connect_port)),
            api_key: Some(token),
            supports_runs: Some(false),
            supports_agent_discovery: Some(true),
        })
    }
}

pub fn load_platform_config_v2(
    platform: AgentPlatform,
    remote: Option<RemoteInfo>,
) -> Result<Option<serde_json::Value>, String> {
    let cfg = match platform {
        AgentPlatform::Openclaw => crate::config::get_current_config(remote.as_ref()).ok(),
        AgentPlatform::Hermes => crate::platforms::hermes::get_config(remote.as_ref()).ok(),
        AgentPlatform::Nod => crate::platforms::nod::get_config(remote.as_ref()).ok(),
    };
    Ok(cfg.and_then(|c| serde_json::to_value(c).ok()))
}

fn rewrite_url_for_remote_tunnel(raw_url: &str, remote_port: u16, tunnel_port: u16) -> String {
    let remote_port_str = remote_port.to_string();
    let tunnel_port_str = tunnel_port.to_string();
    raw_url
        .replace(
            &format!("http://127.0.0.1:{}", remote_port_str),
            &format!("http://127.0.0.1:{}", tunnel_port_str),
        )
        .replace(
            &format!("http://localhost:{}", remote_port_str),
            &format!("http://127.0.0.1:{}", tunnel_port_str),
        )
        .replace(
            &format!("ws://127.0.0.1:{}", remote_port_str),
            &format!("ws://127.0.0.1:{}", tunnel_port_str),
        )
        .replace(
            &format!("ws%3A%2F%2F127.0.0.1%3A{}", remote_port_str),
            &format!("ws%3A%2F%2F127.0.0.1%3A{}", tunnel_port_str),
        )
        .replace(
            &format!("ws%3A%2F%2Flocalhost%3A{}", remote_port_str),
            &format!("ws%3A%2F%2F127.0.0.1%3A{}", tunnel_port_str),
        )
}

fn parse_openclaw_dashboard_json_url(raw_output: &str) -> Option<(String, Option<u16>)> {
    let json_start = raw_output.find('{')?;
    let val: serde_json::Value = serde_json::from_str(&raw_output[json_start..]).ok()?;
    let port = val.get("port").and_then(|p| p.as_u64()).map(|p| p as u16);
    let url = val
        .get("browserUrl")
        .or_else(|| val.get("url"))
        .and_then(|u| u.as_str())
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToString::to_string)?;
    Some((url, port))
}

/// Resolves a fresh, auto-authenticated Web UI URL just-in-time on user click:
/// - OpenClaw: issues a one-time browser pairing URL (`openclaw dashboard --no-open --json --browser-only`),
///   falling back to `#token=<gateway.auth.token>` (rewritten to `127.0.0.1:28789` over Remote SSH tunnels).
/// - n8n Nod: appends `#access=<NOD_AUTH_TOKEN>`, which Nod's built-in `claimAccess()` exchanges for
///   a session cookie and immediately strips from the browser address bar.
/// - Hermes Agent: returns the OpenAI-compatible API endpoint URL.
pub fn resolve_authenticated_dashboard_url(
    platform: AgentPlatform,
    host: &dyn ExecutionHost,
) -> Result<String, ClawError> {
    let is_remote = host.target_kind() == TargetKind::Remote;
    let home = host.home_dir()?;

    match platform {
        AgentPlatform::Openclaw => {
            let cfg_path = format!("{}/.openclaw/openclaw.json", home);
            let cfg_json = host
                .read_file(&cfg_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
            let configured_port = cfg_json
                .as_ref()
                .and_then(|v| v.get("gateway"))
                .and_then(|g| g.get("port"))
                .and_then(|p| p.as_u64())
                .map(|p| p as u16)
                .unwrap_or(18789);
            let connect_port = if is_remote {
                REMOTE_TUNNEL_LOCAL_PORT
            } else {
                configured_port
            };

            // 1. Prefer official one-time browser pairing handoff URL (auto-pairs browser with device token)
            if let Ok(cli_out) = host.exec("openclaw dashboard --no-open --json --browser-only") {
                if let Some((url, reported_port)) = parse_openclaw_dashboard_json_url(&cli_out) {
                    if is_remote {
                        return Ok(rewrite_url_for_remote_tunnel(
                            &url,
                            reported_port.unwrap_or(configured_port),
                            REMOTE_TUNNEL_LOCAL_PORT,
                        ));
                    }
                    return Ok(url);
                }
            }

            // 2. Fallback to `#token=<gateway.auth.token>` directly from openclaw.json
            let token = cfg_json
                .as_ref()
                .and_then(|v| v.get("gateway"))
                .and_then(|g| g.get("auth"))
                .and_then(|a| a.get("token"))
                .and_then(|t| t.as_str())
                .map(str::trim)
                .unwrap_or("");
            if !token.is_empty() {
                Ok(format!("http://127.0.0.1:{}/#token={}", connect_port, token))
            } else {
                Ok(format!("http://127.0.0.1:{}/", connect_port))
            }
        }
        AgentPlatform::Nod => {
            let env_path = format!("{}/.nod/nod/deployment/self-host/.env", home);
            let env_content = host.read_file(&env_path).unwrap_or_default();
            let port = env_content
                .lines()
                .find_map(|l| l.trim().strip_prefix("PORT="))
                .and_then(|v| v.trim().trim_matches('"').parse::<u16>().ok())
                .unwrap_or(DEFAULT_NOD_PORT);
            let token = env_content
                .lines()
                .find_map(|l| l.trim().strip_prefix("NOD_AUTH_TOKEN="))
                .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
                .unwrap_or_default();
            let connect_port = if is_remote {
                REMOTE_TUNNEL_LOCAL_PORT
            } else {
                port
            };
            if !token.is_empty() {
                Ok(format!("http://127.0.0.1:{}/#access={}", connect_port, token))
            } else {
                Ok(format!("http://127.0.0.1:{}/", connect_port))
            }
        }
        AgentPlatform::Hermes => {
            let env_path = format!("{}/.hermes/.env", home);
            let env_content = host.read_file(&env_path).unwrap_or_default();
            let port = env_content
                .lines()
                .find_map(|l| l.trim().strip_prefix("API_SERVER_PORT="))
                .and_then(|v| v.trim().trim_matches('"').parse::<u16>().ok())
                .unwrap_or(DEFAULT_HERMES_PORT);
            let connect_port = if is_remote {
                REMOTE_TUNNEL_LOCAL_PORT
            } else {
                port
            };
            Ok(format!("http://127.0.0.1:{}/v1", connect_port))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MockHost {
        kind: TargetKind,
        home: String,
        files: Mutex<HashMap<String, String>>,
        open_ports: Vec<u16>,
        probe_output: String,
    }

    impl ExecutionHost for MockHost {
        fn target_kind(&self) -> TargetKind {
            self.kind
        }
        fn exec(&self, _cmd: &str) -> Result<String, ClawError> {
            Ok(self.probe_output.clone())
        }
        fn read_file(&self, path: &str) -> Result<String, ClawError> {
            self.files
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .ok_or_else(|| ClawError::System("not found".into()))
        }
        fn write_file(&self, path: &str, content: &str, _private: bool) -> Result<(), ClawError> {
            self.files
                .lock()
                .unwrap()
                .insert(path.to_string(), content.to_string());
            Ok(())
        }
        fn file_exists(&self, path: &str) -> bool {
            self.files.lock().unwrap().contains_key(path)
        }
        fn mkdir_p(&self, _path: &str) -> Result<(), ClawError> {
            Ok(())
        }
        fn home_dir(&self) -> Result<String, ClawError> {
            Ok(self.home.clone())
        }
        fn os_kind(&self) -> String {
            "Linux".into()
        }
        fn tcp_port_open(&self, _host: &str, port: u16) -> bool {
            self.open_ports.contains(&port)
        }
    }

    #[test]
    fn nod_adapter_reports_stopped_when_compose_exists_but_port_closed() {
        let mut files = HashMap::new();
        files.insert(
            "/home/u/.nod/nod/deployment/self-host/compose.yaml".into(),
            "services: {}".into(),
        );
        files.insert(
            "/home/u/.nod/nod/deployment/self-host/.env".into(),
            "PORT=4310\nNOD_AUTH_TOKEN=secret\n".into(),
        );
        let host = MockHost {
            kind: TargetKind::Local,
            home: "/home/u".into(),
            files: Mutex::new(files),
            open_ports: vec![], // Containers NOT running!
            probe_output: "DOCKER=29.5.2\nMEM=8589934592\nCOMPOSE=2.40.0\nBUILDX=v0.39.1\nGIT=git version 2.45\nVER=v0.11.1\n".into(),
        };

        let snap = NodAdapter.inspect(&host, false).expect("inspect should work");
        assert!(snap.installed);
        assert_eq!(snap.service_status, ServiceStatus::Stopped);
        assert!(snap.ready_to_install);
        assert_eq!(snap.version, "v0.11.1");
        assert!(snap.prereqs.iter().all(|p| p.ok));
    }

    #[test]
    fn all_three_adapters_report_running_and_bootstrap_for_local_and_remote() {
        for (platform, port, probe, file_key, file_val) in [
            (
                AgentPlatform::Openclaw,
                18789u16,
                "NODE=v24.16.0\nGIT=git version 2.45\nCLI=2026.12.15\n",
                "/home/u/.openclaw/openclaw.json",
                "{}",
            ),
            (
                AgentPlatform::Hermes,
                8642u16,
                "GIT=git version 2.45\nPY=Python 3.12\nVER=Hermes Agent v1.0.7\n",
                "/home/u/.hermes/.env",
                "API_SERVER_PORT=8642\nAPI_SERVER_KEY=abcd\n",
            ),
            (
                AgentPlatform::Nod,
                4310u16,
                "DOCKER=29.5.2\nMEM=8589934592\nCOMPOSE=2.40.0\nBUILDX=v0.39.1\nGIT=git version 2.45\nVER=v0.11.1\n",
                "/home/u/.nod/nod/deployment/self-host/compose.yaml",
                "services: {}",
            ),
        ] {
            for kind in [TargetKind::Local, TargetKind::Remote] {
                let mut files = HashMap::new();
                files.insert(file_key.to_string(), file_val.to_string());
                if platform == AgentPlatform::Nod {
                    files.insert(
                        "/home/u/.nod/nod/deployment/self-host/.env".into(),
                        "PORT=4310\nNOD_AUTH_TOKEN=tok\n".into(),
                    );
                }
                let host = MockHost {
                    kind,
                    home: "/home/u".into(),
                    files: Mutex::new(files),
                    open_ports: vec![port],
                    probe_output: probe.to_string(),
                };
                let adapter = adapter_for(platform);
                let snap = adapter.inspect(&host, kind == TargetKind::Remote).unwrap();
                assert_eq!(snap.platform, platform);
                assert_eq!(snap.service_status, ServiceStatus::Running);
                let boot = adapter
                    .chat_bootstrap(&host, if kind == TargetKind::Remote { Some(28789) } else { None })
                    .unwrap();
                assert_eq!(boot.tunnel_active, kind == TargetKind::Remote);
            }
        }
    }

    #[test]
    fn resolves_auto_authenticated_dashboard_urls_for_openclaw_and_nod_local_and_remote() {
        // 1. OpenClaw local prefers official one-time browserUrl from CLI JSON
        let oc_local = MockHost {
            kind: TargetKind::Local,
            home: "/home/u".into(),
            files: Mutex::new(HashMap::from([(
                "/home/u/.openclaw/openclaw.json".into(),
                r#"{"gateway":{"port":18789,"auth":{"token":"static-gw-tok"}}}"#.into(),
            )])),
            open_ports: vec![18789],
            probe_output: r#"{"ok":true,"port":18789,"browserUrl":"http://127.0.0.1:18789/#bootstrapToken=otp123&gatewayUrl=ws%3A%2F%2F127.0.0.1%3A18789"}"#.into(),
        };
        let url_oc_local = resolve_authenticated_dashboard_url(AgentPlatform::Openclaw, &oc_local).unwrap();
        assert_eq!(
            url_oc_local,
            "http://127.0.0.1:18789/#bootstrapToken=otp123&gatewayUrl=ws%3A%2F%2F127.0.0.1%3A18789"
        );

        // 2. OpenClaw remote rewrites origin & gatewayUrl to local SSH tunnel port 28789
        let oc_remote = MockHost {
            kind: TargetKind::Remote,
            home: "/home/u".into(),
            files: Mutex::new(HashMap::from([(
                "/home/u/.openclaw/openclaw.json".into(),
                r#"{"gateway":{"port":18789,"auth":{"token":"static-gw-tok"}}}"#.into(),
            )])),
            open_ports: vec![18789],
            probe_output: r#"{"ok":true,"port":18789,"browserUrl":"http://127.0.0.1:18789/#bootstrapToken=otp123&gatewayUrl=ws%3A%2F%2F127.0.0.1%3A18789"}"#.into(),
        };
        let url_oc_remote = resolve_authenticated_dashboard_url(AgentPlatform::Openclaw, &oc_remote).unwrap();
        assert_eq!(
            url_oc_remote,
            "http://127.0.0.1:28789/#bootstrapToken=otp123&gatewayUrl=ws%3A%2F%2F127.0.0.1%3A28789"
        );

        // 3. OpenClaw fallback when CLI JSON unavailable uses #token=
        let oc_fallback = MockHost {
            kind: TargetKind::Local,
            home: "/home/u".into(),
            files: Mutex::new(HashMap::from([(
                "/home/u/.openclaw/openclaw.json".into(),
                r#"{"gateway":{"port":18789,"auth":{"token":"static-gw-tok"}}}"#.into(),
            )])),
            open_ports: vec![18789],
            probe_output: "".into(),
        };
        assert_eq!(
            resolve_authenticated_dashboard_url(AgentPlatform::Openclaw, &oc_fallback).unwrap(),
            "http://127.0.0.1:18789/#token=static-gw-tok"
        );

        // 4. n8n Nod local & remote use #access=<NOD_AUTH_TOKEN>
        for (kind, expected_port) in [(TargetKind::Local, 4310), (TargetKind::Remote, 28789)] {
            let nod_host = MockHost {
                kind,
                home: "/home/u".into(),
                files: Mutex::new(HashMap::from([(
                    "/home/u/.nod/nod/deployment/self-host/.env".into(),
                    "PORT=4310\nNOD_AUTH_TOKEN=nod-secret-token-xyz\n".into(),
                )])),
                open_ports: vec![4310],
                probe_output: "".into(),
            };
            assert_eq!(
                resolve_authenticated_dashboard_url(AgentPlatform::Nod, &nod_host).unwrap(),
                format!("http://127.0.0.1:{}/#access=nod-secret-token-xyz", expected_port)
            );
        }
    }

    fn make_gemini_4_neon_agent_config(platform: AgentPlatform, api_key: String, port: u16) -> AgentConfig {
        let plat_str = match platform {
            AgentPlatform::Openclaw => "openclaw",
            AgentPlatform::Hermes => "hermes",
            AgentPlatform::Nod => "nod",
        };
        serde_json::from_value(serde_json::json!({
            "platform": plat_str,
            "provider": "google",
            "api_key": api_key,
            "auth_method": "token",
            "model": "google/gemini-4-neon",
            "user_name": "Operator",
            "agent_name": if platform == AgentPlatform::Nod { "n8n Nod" } else { "OpenClaw" },
            "agent_vibe": "",
            "agent_type": "custom",
            "telegram_token": "",
            "gateway_port": port,
            "gateway_bind": "loopback",
            "gateway_auth_mode": "token",
            "tailscale_mode": "off",
            "node_manager": if platform == AgentPlatform::Nod { "docker" } else { "npm" },
            "skills": [],
            "service_keys": {},
            "provider_auths": {
                "google": {
                    "auth_method": "token",
                    "token": api_key,
                    "profile_key": null,
                    "profile": null,
                    "oauth_provider_id": null
                }
            },
            "sandbox_mode": "off",
            "tools_mode": "all",
            "heartbeat_mode": "never",
            "identity_md": "# IDENTITY.md\n- **Name:** OpenClaw\n",
            "memory_enabled": true,
            "preserve_state": true,
            "whatsapp_enabled": false,
            "nod_public_url": format!("http://localhost:{}", port),
            "nod_server_memory": "2g",
            "nod_browser_memory": "3g",
            "nod_workspace_memory": "2g",
            "nod_apply_raw_env": false
        }))
        .expect("valid AgentConfig JSON")
    }

    #[test]
    #[ignore = "real local machine E2E for OpenClaw with google/gemini-4-neon"]
    fn e2e_real_local_openclaw_gemini_4_neon() {
        let keys = crate::core::keychain::list_saved_provider_keys().expect("list saved keys");
        let google_key = keys
            .iter()
            .find(|k| k.provider == "google")
            .expect("expected a saved/discovered Google Gemini API key")
            .clone();
        eprintln!(
            "[E2E OpenClaw] Reusing Google API key {} from {}",
            google_key.masked, google_key.source
        );

        let host = crate::core::host::LocalHost;
        let snap0 = OpenClawAdapter.inspect(&host, false).expect("inspect 0");
        eprintln!(
            "[E2E OpenClaw] Initial inspect ({}ms): status={:?} prereqs={:?}",
            snap0.inspect_duration_ms, snap0.service_status, snap0.prereqs
        );

        let node_ok = snap0.prereqs.iter().any(|p| p.id == "node" && p.ok);
        if !node_ok {
            eprintln!("[E2E OpenClaw] Installing Node.js 24 LTS via install_local_nodejs...");
            let out = crate::install::install_local_nodejs().expect("install_local_nodejs failed");
            eprintln!("[E2E OpenClaw] Node install done ({} bytes)", out.len());
            invalidate_local_env_cache();
        }

        let snap1 = OpenClawAdapter.inspect(&host, false).expect("inspect 1");
        eprintln!(
            "[E2E OpenClaw] Post-Node inspect ({}ms): prereqs={:?}",
            snap1.inspect_duration_ms, snap1.prereqs
        );
        assert!(
            snap1.prereqs.iter().any(|p| p.id == "node" && p.ok),
            "Node 24+ must be detected after install: {:?}",
            snap1.prereqs
        );

        if !snap1.installed {
            eprintln!("[E2E OpenClaw] Installing openclaw@latest...");
            OpenClawAdapter
                .install(&host, &mut |line| eprintln!("  [install] {}", line))
                .expect("OpenClaw install failed");
        }

        eprintln!("[E2E OpenClaw] Configuring OpenClaw with google/gemini-4-neon...");
        let cfg = make_gemini_4_neon_agent_config(AgentPlatform::Openclaw, google_key.api_key.clone(), 18789);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let cfg_res = rt
            .block_on(crate::platforms::openclaw::configure(cfg, None))
            .expect("OpenClaw configure failed");
        eprintln!("[E2E OpenClaw] Configure result: {}", cfg_res);
        let _ = crate::core::keychain::save_provider_key("google", &google_key.api_key, "OpenClaw");

        eprintln!("[E2E OpenClaw] Starting OpenClaw gateway...");
        OpenClawAdapter
            .service(&host, ServiceAction::Start, &mut |line| eprintln!("  [service] {}", line))
            .expect("OpenClaw service start failed");

        let mut running = false;
        for _ in 0..30 {
            if host.tcp_port_open("127.0.0.1", 18789) {
                running = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        assert!(running, "OpenClaw gateway did not start listening on port 18789");

        let snap2 = OpenClawAdapter.inspect(&host, false).expect("inspect 2");
        eprintln!(
            "[E2E OpenClaw] Final inspect ({}ms): status={:?} version={}",
            snap2.inspect_duration_ms, snap2.service_status, snap2.version
        );
        assert_eq!(snap2.service_status, ServiceStatus::Running);

        let boot = rt
            .block_on(crate::gateway::prepare_gateway_chat_connection(18789, None))
            .expect("prepare_gateway_chat_connection failed");
        eprintln!(
            "[E2E OpenClaw] Bootstrap OK: ws_url={} token_len={}",
            boot.ws_url,
            boot.auth_token.len()
        );
        assert!(!boot.auth_token.is_empty(), "gateway auth token must be present");
    }

    #[test]
    #[ignore = "real local machine E2E for n8n Nod with google/gemini-4-neon"]
    fn e2e_real_local_nod_gemini_4_neon() {
        let keys = crate::core::keychain::list_saved_provider_keys().expect("list saved keys");
        let google_key = keys
            .iter()
            .find(|k| k.provider == "google")
            .expect("expected saved Google Gemini API key from OpenClaw/vault")
            .clone();
        eprintln!(
            "[E2E Nod] Reusing Google API key {} from {}",
            google_key.masked, google_key.source
        );

        let host = crate::core::host::LocalHost;
        let snap0 = NodAdapter.inspect(&host, false).expect("inspect 0");
        eprintln!(
            "[E2E Nod] Initial inspect ({}ms): status={:?} ready={} prereqs={:?}",
            snap0.inspect_duration_ms, snap0.service_status, snap0.ready_to_install, snap0.prereqs
        );
        assert!(snap0.ready_to_install, "Nod prereqs not ready: {:?}", snap0.prereqs);

        if !snap0.installed {
            eprintln!("[E2E Nod] Installing n8n Nod repo + setup.sh...");
            NodAdapter
                .install(&host, &mut |line| eprintln!("  [install] {}", line))
                .expect("Nod install failed");
        }

        eprintln!("[E2E Nod] Configuring n8n Nod with google/gemini-4-neon...");
        let cfg = make_gemini_4_neon_agent_config(AgentPlatform::Nod, google_key.api_key.clone(), 4310);
        let cfg_res = NodAdapter.configure(&host, &cfg).expect("Nod configure failed");
        eprintln!("[E2E Nod] Configure result: {}", cfg_res);
        let _ = crate::core::keychain::save_provider_key("google", &google_key.api_key, "n8n Nod");

        eprintln!("[E2E Nod] Starting n8n Nod Docker stack (build + wait)...");
        NodAdapter
            .service(&host, ServiceAction::Start, &mut |line| eprintln!("  [service] {}", line))
            .expect("Nod service start failed");

        let snap1 = NodAdapter.inspect(&host, false).expect("inspect 1");
        eprintln!(
            "[E2E Nod] Final inspect ({}ms): status={:?} version={}",
            snap1.inspect_duration_ms, snap1.service_status, snap1.version
        );
        assert_eq!(snap1.service_status, ServiceStatus::Running);

        let boot = NodAdapter.chat_bootstrap(&host, None).expect("Nod chat_bootstrap");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let health = rt
            .block_on(crate::platforms::nod::proxy_api_request(
                boot.api_base_url.as_deref().unwrap_or("http://127.0.0.1:4310"),
                4310,
                boot.api_key.as_deref().unwrap_or(""),
                "GET",
                "/api/health",
                None,
            ))
            .expect("Nod /api/health failed");
        eprintln!("[E2E Nod] /api/health => {}", health);
    }
}
