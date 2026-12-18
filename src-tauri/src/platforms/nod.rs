use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use rand::RngCore;

use crate::error::ClawError;
use crate::executor::{CommandExecutor, LocalExecutor, SshExecutor};
use crate::system::{shell_command, shell_single_quote};
use crate::types::{AgentConfig, CurrentConfig, GatewayChatBootstrap, RemoteInfo};

use super::types::PlatformPrereqCheck;

pub const DEFAULT_NOD_PORT: u16 = 4310;
pub const DEFAULT_NOD_BIND: &str = "127.0.0.1";
pub const NOD_REPO_URL: &str = "https://github.com/n8n-io/nod.git";
const REMOTE_NOD_SSH_TIMEOUT: Duration = Duration::from_secs(20);
const NOD_UNSET_SECRET_ENV: &str =
    "unset NOD_AUTH_TOKEN NOD_VAULT_KEY NOD_POSTGRES_PASSWORD NOD_ENV_FILE; ";

/// Ensures Docker daemon connectivity (including Colima, OrbStack, Rancher Desktop, and
/// Docker Desktop Unix sockets when `DOCKER_HOST` / context isn't already active) and heals
/// missing or broken `~/.docker/cli-plugins/{docker-compose,docker-buildx}` symlinks from
/// Homebrew or standard system paths before running `docker` / `docker compose`.
pub const NOD_DOCKER_ENV_PREAMBLE: &str = "\
if ! docker info >/dev/null 2>&1; then \
  for _claw_sock in \
    \"$HOME/.colima/default/docker.sock\" \
    \"$HOME/.colima/docker.sock\" \
    \"$HOME/.orbstack/run/docker.sock\" \
    \"$HOME/.docker/run/docker.sock\" \
    \"$HOME/.rd/docker.sock\" \
    \"/var/run/docker.sock\"; do \
    if [ -S \"$_claw_sock\" ] && DOCKER_HOST=\"unix://$_claw_sock\" docker info >/dev/null 2>&1; then \
      export DOCKER_HOST=\"unix://$_claw_sock\"; \
      break; \
    fi; \
  done; \
fi; \
if ! docker compose version >/dev/null 2>&1; then \
  for _claw_compose in \
    \"/opt/homebrew/lib/docker/cli-plugins/docker-compose\" \
    \"/opt/homebrew/bin/docker-compose\" \
    \"/usr/local/lib/docker/cli-plugins/docker-compose\" \
    \"/usr/local/bin/docker-compose\" \
    \"$(command -v docker-compose 2>/dev/null || true)\"; do \
    if [ -n \"$_claw_compose\" ] && [ -x \"$_claw_compose\" ] && \"$_claw_compose\" version 2>/dev/null | grep -Eq 'version v?[2-9]\\.'; then \
      if [ ! -e \"$HOME/.docker/cli-plugins/docker-compose\" ]; then \
        mkdir -p \"$HOME/.docker/cli-plugins\" && ln -sf \"$_claw_compose\" \"$HOME/.docker/cli-plugins/docker-compose\"; \
      fi; \
      break; \
    fi; \
  done; \
fi; \
if ! docker buildx version >/dev/null 2>&1; then \
  for _claw_buildx in \
    \"/opt/homebrew/lib/docker/cli-plugins/docker-buildx\" \
    \"/opt/homebrew/bin/docker-buildx\" \
    \"/usr/local/lib/docker/cli-plugins/docker-buildx\" \
    \"/usr/local/bin/docker-buildx\"; do \
    if [ -x \"$_claw_buildx\" ] && [ ! -e \"$HOME/.docker/cli-plugins/docker-buildx\" ]; then \
      mkdir -p \"$HOME/.docker/cli-plugins\" && ln -sf \"$_claw_buildx\" \"$HOME/.docker/cli-plugins/docker-buildx\"; \
      break; \
    fi; \
  done; \
fi; ";

const NOD_MACOS_PLUGIN_BOOTSTRAP: &str = "\
if [ \"$(uname -s)\" = \"Darwin\" ] && command -v brew >/dev/null 2>&1; then \
  if ! docker compose version >/dev/null 2>&1; then \
    brew install docker-compose || true; \
  fi; \
  if ! docker buildx version >/dev/null 2>&1; then \
    brew install docker-buildx || true; \
  fi; \
fi; ";

pub fn nod_docker_prereq_check_command() -> String {
    format!(
        "{}docker --version >/dev/null 2>&1 && docker info >/dev/null 2>&1 && (docker compose version >/dev/null 2>&1 || (command -v docker-compose >/dev/null 2>&1 && docker-compose version 2>/dev/null | grep -Eq 'version v?[2-9]\\.'))",
        NOD_DOCKER_ENV_PREAMBLE
    )
}

fn nod_home<E: CommandExecutor>(executor: &E) -> Result<String, ClawError> {
    Ok(format!("{}/.nod", executor.home_dir()?))
}

fn nod_repo_dir(home: &str) -> String {
    format!("{}/nod", home)
}

fn nod_self_host_dir(home: &str) -> String {
    format!("{}/nod/deployment/self-host", home)
}

fn nod_prefix(home: &str) -> String {
    format!(
        "{}export NOD_HOME={}; ",
        NOD_UNSET_SECRET_ENV,
        shell_single_quote(home)
    )
}

fn nod_run<E: CommandExecutor>(
    executor: &E,
    home: &str,
    cmd: &str,
) -> Result<String, ClawError> {
    executor.run(&format!("{}{}", nod_prefix(home), cmd))
}

fn resolve_client_host(bind: &str) -> &str {
    match bind.trim() {
        "" | "loopback" | "localhost" | "0.0.0.0" | "::" | "::1" => DEFAULT_NOD_BIND,
        other => other,
    }
}

fn normalize_provider_for_nod(provider: &str) -> &str {
    match provider {
        "gemini" => "google",
        "ollama" | "lmstudio" | "local" => "compatible",
        other => other,
    }
}

fn normalize_provider_for_ui(provider: &str) -> &str {
    match provider {
        "gemini" => "google",
        "compatible" => "local",
        other => other,
    }
}

fn provider_api_key_env(provider: &str) -> Option<&'static str> {
    match normalize_provider_for_nod(provider) {
        "openai" | "openai-codex" => Some("OPENAI_API_KEY"),
        "anthropic" => Some("ANTHROPIC_API_KEY"),
        "google" | "google-vertex" => Some("GEMINI_API_KEY"),
        "openrouter" => Some("OPENROUTER_API_KEY"),
        "xai" => Some("XAI_API_KEY"),
        "compatible" => Some("OPENAI_COMPATIBLE_API_KEY"),
        _ => None,
    }
}

fn generate_hex_secret(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{:02x}", byte)).collect()
}

fn generate_vault_key() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn is_valid_nod_auth_token(token: &str) -> bool {
    let trimmed = token.trim();
    trimmed.len() >= 43
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn parse_dotenv(contents: &str) -> HashMap<String, String> {
    contents
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let (key, value) = trimmed.split_once('=')?;
            Some((
                key.trim().to_string(),
                value.trim().trim_matches('"').trim_matches('\'').to_string(),
            ))
        })
        .collect()
}

fn update_env_contents(existing: &str, updates: &[(&str, String)]) -> String {
    let mut remaining: HashMap<String, String> = updates
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let mut lines = Vec::new();

    for line in existing.lines() {
        if line.contains("__CLAWNETES_NOD_EOF__") {
            continue;
        }
        if let Some((raw_key, _)) = line.split_once('=') {
            let key = raw_key.trim();
            if let Some(value) = remaining.remove(key) {
                lines.push(format!("{}={}", key, value));
                continue;
            }
        }
        lines.push(line.to_string());
    }

    let mut appended = remaining.into_iter().collect::<Vec<_>>();
    appended.sort_by(|a, b| a.0.cmp(&b.0));
    if !appended.is_empty()
        && !lines.is_empty()
        && !lines.last().map(|line| line.is_empty()).unwrap_or(false)
    {
        lines.push(String::new());
    }
    for (key, value) in appended {
        lines.push(format!("{}={}", key, value));
    }

    let mut rendered = lines.join("\n");
    if !rendered.is_empty() && !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    rendered
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct NodClawnetesMeta {
    version: u8,
    #[serde(default)]
    ui_provider: String,
    #[serde(default)]
    provider_auths: HashMap<String, crate::types::ProviderAuthData>,
}

fn sanitize_provider_auths_for_meta(
    provider_auths: &HashMap<String, crate::types::ProviderAuthData>,
) -> HashMap<String, crate::types::ProviderAuthData> {
    provider_auths
        .iter()
        .map(|(provider, auth)| {
            let mut sanitized = auth.clone();
            sanitized.token.clear();
            (provider.clone(), sanitized)
        })
        .collect()
}

fn serialize_nod_meta(config: &AgentConfig) -> Result<String, ClawError> {
    let provider_auths = config.provider_auths.clone().unwrap_or_default();
    serde_json::to_string_pretty(&NodClawnetesMeta {
        version: 1,
        ui_provider: config.provider.clone(),
        provider_auths: sanitize_provider_auths_for_meta(&provider_auths),
    })
    .map_err(|error| {
        ClawError::System(format!("Failed to serialize Nod metadata: {}", error))
    })
}

fn parse_nod_meta(contents: &str) -> NodClawnetesMeta {
    serde_json::from_str(contents).unwrap_or_default()
}

fn build_write_nod_file_command(path: &str, contents: &str, private_mode: bool) -> String {
    let quoted_path = shell_single_quote(path);
    let body = contents.trim_end_matches('\n');
    if private_mode {
        format!(
            "cat > {} <<'__CLAWNETES_NOD_EOF__'\n{}\n__CLAWNETES_NOD_EOF__\nchmod 600 {}",
            quoted_path, body, quoted_path
        )
    } else {
        format!(
            "cat > {} <<'__CLAWNETES_NOD_EOF__'\n{}\n__CLAWNETES_NOD_EOF__",
            quoted_path, body
        )
    }
}

fn write_nod_file<E: CommandExecutor>(
    executor: &E,
    home: &str,
    path: &str,
    contents: &str,
    private_mode: bool,
) -> Result<(), ClawError> {
    let cmd = build_write_nod_file_command(path, contents, private_mode);
    nod_run(executor, home, &cmd)?;
    Ok(())
}

pub fn build_structured_nod_env(config: &AgentConfig, existing_env: &str) -> String {
    let existing = parse_dotenv(existing_env);
    let port = config.gateway_port.unwrap_or(DEFAULT_NOD_PORT);
    let bind_address = config
        .gateway_bind
        .as_deref()
        .map(resolve_client_host)
        .unwrap_or(DEFAULT_NOD_BIND)
        .to_string();

    let project_name = existing
        .get("COMPOSE_PROJECT_NAME")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| format!("nod-{}", generate_hex_secret(8)));

    let auth_token = config
        .nod_auth_token
        .as_deref()
        .filter(|value| is_valid_nod_auth_token(value))
        .map(str::trim)
        .map(ToString::to_string)
        .or_else(|| {
            existing
                .get("NOD_AUTH_TOKEN")
                .filter(|value| is_valid_nod_auth_token(value))
                .cloned()
        })
        .unwrap_or_else(|| generate_hex_secret(32));

    let vault_key = existing
        .get("NOD_VAULT_KEY")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(generate_vault_key);

    let postgres_password = existing
        .get("NOD_POSTGRES_PASSWORD")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| generate_hex_secret(32));

    let public_url = config
        .nod_public_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("http://localhost:{}", port));

    let (raw_provider, model_id) = match config.model.split_once('/') {
        Some((provider, rest)) => (provider, rest),
        None => (config.provider.as_str(), config.model.as_str()),
    };
    let nod_provider = normalize_provider_for_nod(raw_provider);
    let ui_provider = normalize_provider_for_ui(nod_provider);

    let provider_token = config
        .provider_auths
        .as_ref()
        .and_then(|auths| {
            auths
                .get(raw_provider)
                .or_else(|| auths.get(ui_provider))
                .or_else(|| auths.get(&config.provider))
        })
        .map(|auth| auth.token.clone())
        .filter(|token| !token.trim().is_empty())
        .unwrap_or_else(|| config.api_key.clone());

    let telegram_token = config.telegram_token.clone().unwrap_or_default();
    let telegram_enabled = !telegram_token.trim().is_empty();
    let whatsapp_enabled = config.whatsapp_enabled.unwrap_or(false);

    let mut env_updates = vec![
        ("COMPOSE_PROJECT_NAME", project_name),
        ("PORT", port.to_string()),
        ("NOD_BIND_ADDRESS", bind_address),
        ("NOD_PUBLIC_URL", public_url),
        ("NOD_AUTH_TOKEN", auth_token),
        ("NOD_VAULT_KEY", vault_key),
        ("NOD_POSTGRES_PASSWORD", postgres_password),
        ("NOD_ANALYTICS_ENABLED", "false".to_string()),
        (
            "NOD_SERVER_MEMORY",
            config
                .nod_server_memory
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "2g".to_string()),
        ),
        (
            "NOD_BROWSER_MEMORY",
            config
                .nod_browser_memory
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "3g".to_string()),
        ),
        (
            "NOD_WORKSPACE_MEMORY",
            config
                .nod_workspace_memory
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "2g".to_string()),
        ),
        ("LLM_PROVIDER", nod_provider.to_string()),
        ("LLM_MODEL", model_id.to_string()),
        (
            "TELEGRAM_ENABLED",
            if telegram_enabled {
                "true".to_string()
            } else {
                "false".to_string()
            },
        ),
        (
            "TELEGRAM_MODE",
            if telegram_enabled {
                "polling".to_string()
            } else {
                String::new()
            },
        ),
        ("TELEGRAM_BOT_TOKEN", telegram_token),
        (
            "TELEGRAM_ALLOWED_USER_ID",
            config
                .nod_telegram_allowed_user_id
                .clone()
                .unwrap_or_default(),
        ),
        (
            "WHATSAPP_ENABLED",
            if whatsapp_enabled {
                "true".to_string()
            } else {
                "false".to_string()
            },
        ),
        (
            "WHATSAPP_ALLOWED_NUMBER",
            config.whatsapp_phone_number.clone().unwrap_or_default(),
        ),
    ];

    if let Some(api_key_env) = provider_api_key_env(nod_provider) {
        env_updates.push((api_key_env, provider_token));
    }

    if let Some(base_url) = config
        .nod_model_base_url
        .as_deref()
        .or(config.local_base_url.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        env_updates.push(("OPENAI_COMPATIBLE_BASE_URL", base_url.to_string()));
    }

    update_env_contents(existing_env, &env_updates)
}

pub fn nod_compose_command(self_host_dir: &str, args: &str) -> String {
    format!(
        "cd {} && {}{}docker compose --file compose.yaml --env-file .env {}",
        shell_single_quote(self_host_dir),
        NOD_UNSET_SECRET_ENV,
        NOD_DOCKER_ENV_PREAMBLE,
        args
    )
}

pub fn nod_install_command(home: &str, install_docker_if_missing: bool) -> String {
    let repo_dir = nod_repo_dir(home);
    let self_host_dir = nod_self_host_dir(home);
    let linux_bootstrap = if install_docker_if_missing {
        "if [ \"$(uname -s)\" = \"Linux\" ]; then \
            SUDO=\"\"; [ \"$(id -u)\" != \"0\" ] && SUDO=\"sudo \"; \
            command -v git >/dev/null 2>&1 || (${SUDO}apt-get update && ${SUDO}apt-get install -y git curl openssl); \
            command -v docker >/dev/null 2>&1 || (curl -fsSL https://get.docker.com | ${SUDO}sh && (${SUDO}systemctl enable --now docker >/dev/null 2>&1 || true)); \
            (docker compose version >/dev/null 2>&1 && docker buildx version >/dev/null 2>&1) || (command -v apt-get >/dev/null 2>&1 && ${SUDO}apt-get update && ${SUDO}apt-get install -y docker-compose-plugin docker-buildx-plugin || true); \
         fi; "
    } else {
        ""
    };
    format!(
        "{linux_bootstrap}{docker_env}{macos_plugin_bootstrap}{docker_env}mkdir -p {home_q}; \
         if [ -d {repo_q}/.git ]; then \
           git -C {repo_q} pull --ff-only; \
         else \
           git clone --depth 1 {repo_url_q} {repo_q}; \
         fi && \
         cd {self_host_q} && {unset_env}sh setup.sh",
        linux_bootstrap = linux_bootstrap,
        macos_plugin_bootstrap = NOD_MACOS_PLUGIN_BOOTSTRAP,
        docker_env = NOD_DOCKER_ENV_PREAMBLE,
        home_q = shell_single_quote(home),
        repo_q = shell_single_quote(&repo_dir),
        repo_url_q = shell_single_quote(NOD_REPO_URL),
        self_host_q = shell_single_quote(&self_host_dir),
        unset_env = NOD_UNSET_SECRET_ENV,
    )
}

pub fn nod_maintenance_command(home: &str, action: &str) -> Result<String, String> {
    let repo_dir = nod_repo_dir(home);
    let self_host_dir = nod_self_host_dir(home);
    match action {
        "repair" => Ok(nod_compose_command(
            &self_host_dir,
            "up -d --wait && docker compose --file compose.yaml --env-file .env ps",
        )),
        "audit" => Ok(format!(
            "cd {} && {}{}chmod 600 .env 2>/dev/null || true; docker compose --file compose.yaml --env-file .env config --quiet && docker compose --file compose.yaml --env-file .env ps",
            shell_single_quote(&self_host_dir),
            NOD_UNSET_SECRET_ENV,
            NOD_DOCKER_ENV_PREAMBLE
        )),
        "update" => Ok(format!(
            "git -C {} pull --ff-only && {}",
            shell_single_quote(&repo_dir),
            nod_compose_command(&self_host_dir, "up -d --build --wait")
        )),
        "uninstall" => Ok(format!(
            "if [ -d {} ]; then {}; fi; rm -rf {}",
            shell_single_quote(&self_host_dir),
            nod_compose_command(&self_host_dir, "down --volumes --remove-orphans || true"),
            shell_single_quote(home)
        )),
        other => Err(format!("Unsupported n8n Nod maintenance action: {}", other)),
    }
}

fn check_prerequisites_with<E: CommandExecutor>(
    executor: &E,
) -> Result<PlatformPrereqCheck, ClawError> {
    let docker_running = executor.run(&nod_docker_prereq_check_command()).is_ok();
    let git_installed =
        executor.run("command -v git").is_ok() || executor.run("git --version").is_ok();
    let node_installed = executor.run("node -v").is_ok();
    let home = nod_home(executor)?;
    let compose_path = format!("{}/compose.yaml", nod_self_host_dir(&home));
    let platform_installed = executor
        .run(&format!("test -f {}", shell_single_quote(&compose_path)))
        .is_ok();

    Ok(PlatformPrereqCheck {
        node_installed,
        docker_running,
        platform_installed,
        git_installed,
        wsl2_installed: None,
    })
}

fn install_with<E: CommandExecutor>(
    executor: &E,
    install_docker_if_missing: bool,
) -> Result<String, ClawError> {
    let home = nod_home(executor)?;
    let cmd = nod_install_command(&home, install_docker_if_missing);
    nod_run(executor, &home, &cmd)?;
    Ok("n8n Nod self-host stack initialized successfully.".to_string())
}

fn configure_with<E: CommandExecutor>(
    executor: &E,
    config: &AgentConfig,
) -> Result<String, ClawError> {
    let home = nod_home(executor)?;
    let self_host_dir = nod_self_host_dir(&home);
    let env_path = format!("{}/.env", self_host_dir);
    let meta_path = format!("{}/clawnetes-meta.json", home);

    executor.mkdir_p(&self_host_dir)?;

    if config.nod_apply_raw_env.unwrap_or(false) {
        if let Some(raw_env) = &config.nod_raw_env {
            write_nod_file(executor, &home, &env_path, raw_env, true)?;
        }
        return Ok("n8n Nod configured successfully.".to_string());
    }

    let existing_env = nod_run(
        executor,
        &home,
        &format!("cat {} 2>/dev/null || true", shell_single_quote(&env_path)),
    )?;
    let rendered_env = build_structured_nod_env(config, &existing_env);
    write_nod_file(executor, &home, &env_path, &rendered_env, true)?;
    let rendered_meta = serialize_nod_meta(config)?;
    write_nod_file(executor, &home, &meta_path, &rendered_meta, true)?;

    Ok("n8n Nod configured successfully.".to_string())
}

fn get_config_with<E: CommandExecutor>(executor: &E) -> Result<CurrentConfig, ClawError> {
    let home = nod_home(executor)?;
    let env_path = format!("{}/.env", nod_self_host_dir(&home));
    let meta_path = format!("{}/clawnetes-meta.json", home);

    let env_str = nod_run(
        executor,
        &home,
        &format!("cat {} 2>/dev/null || true", shell_single_quote(&env_path)),
    )?;
    let meta_str = nod_run(
        executor,
        &home,
        &format!("cat {} 2>/dev/null || true", shell_single_quote(&meta_path)),
    )?;

    let env = parse_dotenv(&env_str);
    let meta = parse_nod_meta(&meta_str);

    let raw_provider = env
        .get("LLM_PROVIDER")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| "openai".to_string());
    let provider = if !meta.ui_provider.trim().is_empty()
        && normalize_provider_for_nod(&meta.ui_provider) == normalize_provider_for_nod(&raw_provider)
    {
        meta.ui_provider.clone()
    } else {
        normalize_provider_for_ui(&raw_provider).to_string()
    };

    let default_model_id = env
        .get("LLM_MODEL")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| match provider.as_str() {
            "anthropic" => "claude-opus-4-6".to_string(),
            "google" => "gemini-3.1-pro-preview".to_string(),
            "openrouter" => "anthropic/claude-opus-4.6".to_string(),
            "xai" => "grok-4.1-fast".to_string(),
            _ => "gpt-5.4".to_string(),
        });
    let model = if default_model_id.contains('/') && provider != "openrouter" {
        default_model_id
    } else {
        format!("{}/{}", provider, default_model_id)
    };

    let api_key = provider_api_key_env(&provider)
        .and_then(|env_key| env.get(env_key).cloned())
        .unwrap_or_default();

    let mut provider_auths = meta.provider_auths;
    let entry = provider_auths
        .entry(provider.clone())
        .or_insert(crate::types::ProviderAuthData {
            auth_method: "token".to_string(),
            token: String::new(),
            profile_key: None,
            profile: None,
            oauth_provider_id: None,
        });
    entry.token = api_key.clone();

    let gateway_port = env
        .get("PORT")
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(DEFAULT_NOD_PORT);
    let gateway_bind = env
        .get("NOD_BIND_ADDRESS")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| DEFAULT_NOD_BIND.to_string());
    let whatsapp_enabled = env
        .get("WHATSAPP_ENABLED")
        .map(|value| matches!(value.trim(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false);

    Ok(CurrentConfig {
        platform: "nod".to_string(),
        provider,
        api_key,
        auth_method: "token".to_string(),
        model,
        user_name: String::new(),
        agent_name: "n8n Nod".to_string(),
        agent_vibe: String::new(),
        agent_emoji: "🟠".to_string(),
        agent_type: "custom".to_string(),
        telegram_token: env.get("TELEGRAM_BOT_TOKEN").cloned().unwrap_or_default(),
        gateway_port,
        gateway_bind,
        gateway_auth_mode: "token".to_string(),
        tailscale_mode: "off".to_string(),
        node_manager: "docker".to_string(),
        skills: vec![],
        service_keys: HashMap::new(),
        provider_auths,
        sandbox_mode: "full".to_string(),
        tools_mode: "all".to_string(),
        tools_profile: None,
        allowed_tools: vec![],
        denied_tools: vec![],
        fallback_models: vec![],
        heartbeat_mode: "never".to_string(),
        idle_timeout_ms: 3_600_000,
        identity_md: String::new(),
        user_md: String::new(),
        soul_md: String::new(),
        tools_md: None,
        agents_md: None,
        heartbeat_md: None,
        memory_md: None,
        memory_enabled: true,
        enable_multi_agent: false,
        agent_configs: vec![],
        is_paired: false,
        cron_jobs: None,
        local_base_url: env.get("OPENAI_COMPATIBLE_BASE_URL").cloned(),
        thinking_level: None,
        whatsapp_enabled: Some(whatsapp_enabled),
        whatsapp_dm_policy: None,
        whatsapp_phone_number: env.get("WHATSAPP_ALLOWED_NUMBER").cloned(),
        hermes_max_turns: None,
        hermes_reasoning_effort: None,
        hermes_personality: None,
        hermes_terminal_backend: None,
        hermes_memory_enabled: None,
        hermes_verbose: None,
        hermes_smart_routing: None,
        hermes_model_base_url: None,
        hermes_api_server_enabled: None,
        hermes_api_server_key: None,
        hermes_api_server_cors_origins: None,
        hermes_raw_config_yaml: None,
        hermes_raw_env: None,
        nod_public_url: env.get("NOD_PUBLIC_URL").cloned(),
        nod_auth_token: env.get("NOD_AUTH_TOKEN").cloned(),
        nod_server_memory: env.get("NOD_SERVER_MEMORY").cloned(),
        nod_browser_memory: env.get("NOD_BROWSER_MEMORY").cloned(),
        nod_workspace_memory: env.get("NOD_WORKSPACE_MEMORY").cloned(),
        nod_model_base_url: env.get("OPENAI_COMPATIBLE_BASE_URL").cloned(),
        nod_telegram_allowed_user_id: env.get("TELEGRAM_ALLOWED_USER_ID").cloned(),
        nod_raw_env: Some(env_str),
    })
}

fn start_service_with<E: CommandExecutor>(
    executor: &E,
    force_build: bool,
) -> Result<String, ClawError> {
    let home = nod_home(executor)?;
    let self_host_dir = nod_self_host_dir(&home);
    let args = if force_build {
        "up -d --build --wait"
    } else {
        "up -d --wait"
    };
    let compose_cmd = nod_compose_command(&self_host_dir, args);
    let cmd = if force_build {
        format!(
            "{}{}{}",
            NOD_DOCKER_ENV_PREAMBLE, NOD_MACOS_PLUGIN_BOOTSTRAP, compose_cmd
        )
    } else {
        compose_cmd
    };
    nod_run(executor, &home, &cmd)?;
    Ok("n8n Nod stack started successfully.".to_string())
}

fn get_version_with<E: CommandExecutor>(executor: &E) -> Result<String, ClawError> {
    let home = nod_home(executor)?;
    let repo_dir = nod_repo_dir(&home);
    let cmd = format!(
        "if [ -d {repo_q}/.git ]; then \
           git -C {repo_q} describe --tags --abbrev=0 2>/dev/null || \
           sed -n 's/.*\"version\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/nod-v\\1/p' {repo_q}/package.json | head -n 1; \
         else \
           echo 'Not installed'; \
         fi",
        repo_q = shell_single_quote(&repo_dir),
    );
    let output = nod_run(executor, &home, &cmd)?;
    let trimmed = output.trim();
    if trimmed.is_empty() {
        Ok("nod-latest".to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

fn run_timeout_task<T, F>(timeout: Duration, context: &str, task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let context = context.to_string();
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || {
        let _ = sender.send(task());
    });

    match receiver.recv_timeout(timeout) {
        Ok(result) => result.map_err(|error| format!("{}: {}", context, error)),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "Timed out after {}s while {}.",
            timeout.as_secs(),
            context
        )),
        Err(RecvTimeoutError::Disconnected) => {
            Err(format!("{} failed before returning a result.", context))
        }
    }
}

fn read_nod_env_token_and_port<E: CommandExecutor>(
    executor: &E,
) -> Result<(u16, String, String), ClawError> {
    let home = nod_home(executor)?;
    let env_path = format!("{}/.env", nod_self_host_dir(&home));
    let env_str = nod_run(
        executor,
        &home,
        &format!("cat {} 2>/dev/null || true", shell_single_quote(&env_path)),
    )?;
    let env = parse_dotenv(&env_str);
    let port = env
        .get("PORT")
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(DEFAULT_NOD_PORT);
    let bind = env
        .get("NOD_BIND_ADDRESS")
        .cloned()
        .unwrap_or_else(|| DEFAULT_NOD_BIND.to_string());
    let token = env.get("NOD_AUTH_TOKEN").cloned().unwrap_or_default();
    Ok((port, bind, token))
}

pub fn read_remote_nod_auth_token(remote: &RemoteInfo) -> Result<String, String> {
    let executor = SshExecutor::connect(remote).map_err(String::from)?;
    let (_, _, token) = read_nod_env_token_and_port(&executor).map_err(String::from)?;
    Ok(token)
}

fn prepare_chat_bootstrap_with<E: CommandExecutor>(
    executor: &E,
) -> Result<GatewayChatBootstrap, ClawError> {
    let (port, bind, token) = read_nod_env_token_and_port(executor)?;
    let version = get_version_with(executor).unwrap_or_else(|_| "n8n Nod".to_string());

    let health_cmd = format!(
        "curl -s -m 3 -H {} -H {} http://127.0.0.1:{}/api/health",
        shell_single_quote(&format!("Host: localhost:{}", port)),
        shell_single_quote(&format!("Authorization: Bearer {}", token)),
        port
    );
    let is_running = executor
        .run(&health_cmd)
        .map(|out| out.contains("\"ok\":true") || out.contains("\"ok\": true"))
        .unwrap_or(false);

    if !is_running {
        let _ = start_service_with(executor, false);
    }

    Ok(GatewayChatBootstrap {
        ws_url: String::new(),
        auth_token: token.clone(),
        target_environment: "local".to_string(),
        gateway_port: port,
        tunnel_active: false,
        openclaw_version: version,
        platform: Some("nod".to_string()),
        chat_transport: Some("nod-api".to_string()),
        api_base_url: Some(format!("http://{}:{}", resolve_client_host(&bind), port)),
        api_key: Some(token),
        supports_runs: Some(false),
        supports_agent_discovery: Some(true),
    })
}

fn apply_remote_chat_tunnel(mut bootstrap: GatewayChatBootstrap) -> GatewayChatBootstrap {
    bootstrap.target_environment = "cloud".to_string();
    bootstrap.tunnel_active = true;
    bootstrap.api_base_url = Some(format!(
        "http://127.0.0.1:{}",
        crate::ssh::REMOTE_TUNNEL_LOCAL_PORT
    ));
    bootstrap
}

pub fn check_prerequisites(remote: Option<&RemoteInfo>) -> Result<PlatformPrereqCheck, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        return check_prerequisites_with(&executor).map_err(String::from);
    }
    check_prerequisites_with(&LocalExecutor).map_err(String::from)
}

pub fn install(remote: Option<&RemoteInfo>) -> Result<String, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        return install_with(&executor, true).map_err(String::from);
    }
    install_with(&LocalExecutor, false).map_err(String::from)
}

pub fn get_version(remote: Option<&RemoteInfo>) -> Result<String, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        return get_version_with(&executor).map_err(String::from);
    }
    get_version_with(&LocalExecutor).map_err(String::from)
}

pub fn get_config(remote: Option<&RemoteInfo>) -> Result<CurrentConfig, String> {
    if let Some(remote_info) = remote {
        let remote_clone = remote_info.clone();
        return run_timeout_task(
            REMOTE_NOD_SSH_TIMEOUT,
            "reading remote n8n Nod config over SSH",
            move || {
                let executor = SshExecutor::connect(&remote_clone).map_err(String::from)?;
                get_config_with(&executor).map_err(String::from)
            },
        );
    }
    get_config_with(&LocalExecutor).map_err(String::from)
}

pub fn configure(config: &AgentConfig, remote: Option<&RemoteInfo>) -> Result<String, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        return configure_with(&executor, config).map_err(String::from);
    }
    configure_with(&LocalExecutor, config).map_err(String::from)
}

pub fn start_service(remote: Option<&RemoteInfo>) -> Result<String, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        return start_service_with(&executor, true).map_err(String::from);
    }
    start_service_with(&LocalExecutor, true).map_err(String::from)
}

pub fn restart_service(remote: Option<&RemoteInfo>) -> Result<String, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        return start_service_with(&executor, false).map_err(String::from);
    }
    start_service_with(&LocalExecutor, false).map_err(String::from)
}

pub fn prepare_chat_bootstrap(remote: Option<&RemoteInfo>) -> Result<GatewayChatBootstrap, String> {
    if let Some(remote_info) = remote {
        let remote_clone = remote_info.clone();
        let bootstrap = run_timeout_task(
            REMOTE_NOD_SSH_TIMEOUT,
            "preparing remote n8n Nod API bootstrap over SSH",
            move || {
                let executor = SshExecutor::connect(&remote_clone).map_err(String::from)?;
                prepare_chat_bootstrap_with(&executor).map_err(String::from)
            },
        )?;
        let remote_port = bootstrap.gateway_port;
        crate::gateway::ensure_remote_gateway_tunnel(remote_info, remote_port)?;
        if let Err(err) = crate::gateway::verify_tunnel_connectivity(
            remote_info,
            remote_port,
            Some(crate::platforms::types::AgentPlatform::Nod),
        ) {
            eprintln!("Warning: Failed to verify n8n Nod tunnel connectivity: {}", err);
        }
        return Ok(apply_remote_chat_tunnel(bootstrap));
    }
    prepare_chat_bootstrap_with(&LocalExecutor).map_err(String::from)
}

pub fn run_maintenance(action: &str, remote: Option<&RemoteInfo>) -> Result<String, String> {
    if let Some(remote_info) = remote {
        let executor = SshExecutor::connect(remote_info).map_err(String::from)?;
        let home = nod_home(&executor).map_err(String::from)?;
        let cmd = nod_maintenance_command(&home, action)?;
        return nod_run(&executor, &home, &cmd).map_err(String::from);
    }

    let home = nod_home(&LocalExecutor).map_err(String::from)?;
    let cmd = nod_maintenance_command(&home, action)?;
    shell_command(&format!("{}{}", nod_prefix(&home), cmd))
}

/// Proxies HTTP API calls to a local or SSH-tunneled Nod server from Rust,
/// avoiding browser Origin / Sec-Fetch-Site / Host-header restrictions enforced
/// by Nod's `registerLocalAccess` security middleware.
pub async fn proxy_api_request(
    base_url: &str,
    host_port: u16,
    auth_token: &str,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let trimmed_base = base_url.trim_end_matches('/');
    let normalized_path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{}", path)
    };
    let url = format!("{}{}", trimmed_base, normalized_path);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .build()
        .map_err(|e| format!("Failed to construct HTTP client for Nod: {}", e))?;

    let http_method = reqwest::Method::from_bytes(method.trim().to_uppercase().as_bytes())
        .map_err(|e| format!("Invalid HTTP method '{}': {}", method, e))?;

    let mut request = client
        .request(http_method, &url)
        .header(reqwest::header::HOST, format!("localhost:{}", host_port));

    if !auth_token.trim().is_empty() {
        request = request.header(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {}", auth_token.trim()),
        );
    }

    if let Some(payload) = body {
        request = request.json(&payload);
    }

    let response = request
        .send()
        .await
        .map_err(|e| format!("n8n Nod API request failed ({}): {}", url, e))?;

    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| format!("Failed reading n8n Nod API response: {}", e))?;

    if !status.is_success() {
        return Err(format!(
            "n8n Nod API returned HTTP {}: {}",
            status.as_u16(),
            text.trim()
        ));
    }

    if text.trim().is_empty() {
        return Ok(serde_json::json!({ "ok": true }));
    }

    serde_json::from_str::<serde_json::Value>(&text)
        .or_else(|_| Ok(serde_json::json!({ "raw": text })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn sample_nod_config() -> AgentConfig {
        AgentConfig {
            platform: Some("nod".to_string()),
            provider: "openai".to_string(),
            api_key: "sk-openai-test".to_string(),
            auth_method: Some("token".to_string()),
            model: "openai/gpt-5.4".to_string(),
            user_name: String::new(),
            agent_name: "n8n Nod".to_string(),
            agent_vibe: None,
            telegram_token: Some("tg-token-123".to_string()),
            gateway_port: Some(DEFAULT_NOD_PORT),
            gateway_bind: Some(DEFAULT_NOD_BIND.to_string()),
            gateway_auth_mode: Some("token".to_string()),
            tailscale_mode: Some("off".to_string()),
            node_manager: Some("docker".to_string()),
            skills: None,
            service_keys: None,
            provider_auths: None,
            sandbox_mode: Some("full".to_string()),
            tools_mode: None,
            tools_profile: None,
            allowed_tools: None,
            denied_tools: None,
            fallback_models: None,
            heartbeat_mode: None,
            idle_timeout_ms: None,
            identity_md: None,
            user_md: None,
            soul_md: None,
            agents: None,
            preserve_state: None,
            agent_type: None,
            tools_md: None,
            agents_md: None,
            heartbeat_md: None,
            memory_md: None,
            memory_enabled: Some(true),
            cron_jobs: None,
            local_base_url: None,
            thinking_level: None,
            whatsapp_enabled: Some(false),
            whatsapp_dm_policy: None,
            whatsapp_phone_number: None,
            hermes_max_turns: None,
            hermes_reasoning_effort: None,
            hermes_personality: None,
            hermes_terminal_backend: None,
            hermes_memory_enabled: None,
            hermes_verbose: None,
            hermes_smart_routing: None,
            hermes_model_base_url: None,
            hermes_api_server_enabled: None,
            hermes_api_server_key: None,
            hermes_api_server_cors_origins: None,
            hermes_raw_config_yaml: None,
            hermes_raw_env: None,
            hermes_apply_raw_files: None,
            nod_public_url: Some("http://localhost:4310".to_string()),
            nod_auth_token: None,
            nod_server_memory: Some("2g".to_string()),
            nod_browser_memory: Some("3g".to_string()),
            nod_workspace_memory: Some("2g".to_string()),
            nod_model_base_url: None,
            nod_telegram_allowed_user_id: Some("998877".to_string()),
            nod_raw_env: None,
            nod_apply_raw_env: Some(false),
        }
    }

    struct FakeExecutor {
        success_commands: HashSet<String>,
        files: HashMap<String, String>,
    }

    impl CommandExecutor for FakeExecutor {
        fn run(&self, cmd: &str) -> Result<String, ClawError> {
            if let Some(output) = self.files.get(cmd) {
                return Ok(output.clone());
            }
            if self.success_commands.contains(cmd) {
                return Ok("ok".to_string());
            }
            Err(ClawError::System(format!("missing command: {}", cmd)))
        }

        fn home_dir(&self) -> Result<String, ClawError> {
            Ok("/tmp/test-home".to_string())
        }
    }

    #[test]
    fn structured_nod_env_generates_secrets_and_routes_provider_and_channels() {
        let config = sample_nod_config();
        let rendered = build_structured_nod_env(&config, "CUSTOM_FLAG=keep\n");
        let parsed = parse_dotenv(&rendered);

        assert_eq!(parsed.get("PORT").map(String::as_str), Some("4310"));
        assert_eq!(parsed.get("LLM_PROVIDER").map(String::as_str), Some("openai"));
        assert_eq!(parsed.get("LLM_MODEL").map(String::as_str), Some("gpt-5.4"));
        assert_eq!(
            parsed.get("OPENAI_API_KEY").map(String::as_str),
            Some("sk-openai-test")
        );
        assert_eq!(
            parsed.get("TELEGRAM_ENABLED").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            parsed.get("TELEGRAM_MODE").map(String::as_str),
            Some("polling")
        );
        assert_eq!(
            parsed.get("TELEGRAM_BOT_TOKEN").map(String::as_str),
            Some("tg-token-123")
        );
        assert_eq!(
            parsed.get("TELEGRAM_ALLOWED_USER_ID").map(String::as_str),
            Some("998877")
        );
        assert_eq!(parsed.get("CUSTOM_FLAG").map(String::as_str), Some("keep"));

        let token = parsed
            .get("NOD_AUTH_TOKEN")
            .expect("NOD_AUTH_TOKEN should be generated");
        assert!(is_valid_nod_auth_token(token));
        assert!(parsed.get("NOD_VAULT_KEY").is_some_and(|v| !v.is_empty()));
        assert!(parsed
            .get("NOD_POSTGRES_PASSWORD")
            .is_some_and(|v| !v.is_empty()));
        assert!(parsed
            .get("COMPOSE_PROJECT_NAME")
            .is_some_and(|v| v.starts_with("nod-")));
    }

    #[test]
    fn structured_nod_env_preserves_existing_secrets_on_reconfigure() {
        let config = sample_nod_config();
        let existing_token = "a".repeat(64);
        let existing = format!(
            "COMPOSE_PROJECT_NAME=nod-fixed123\nNOD_AUTH_TOKEN={}\nNOD_VAULT_KEY=vault-secret\nNOD_POSTGRES_PASSWORD=pg-secret\n",
            existing_token
        );

        let rendered = build_structured_nod_env(&config, &existing);
        let parsed = parse_dotenv(&rendered);

        assert_eq!(
            parsed.get("COMPOSE_PROJECT_NAME").map(String::as_str),
            Some("nod-fixed123")
        );
        assert_eq!(
            parsed.get("NOD_AUTH_TOKEN").map(String::as_str),
            Some(existing_token.as_str())
        );
        assert_eq!(
            parsed.get("NOD_VAULT_KEY").map(String::as_str),
            Some("vault-secret")
        );
        assert_eq!(
            parsed.get("NOD_POSTGRES_PASSWORD").map(String::as_str),
            Some("pg-secret")
        );
    }

    #[test]
    fn check_prerequisites_detects_docker_git_and_nod_checkout() {
        let executor = FakeExecutor {
            success_commands: HashSet::from([
                nod_docker_prereq_check_command(),
                "git --version".to_string(),
                "node -v".to_string(),
                "test -f '/tmp/test-home/.nod/nod/deployment/self-host/compose.yaml'".to_string(),
            ]),
            files: HashMap::new(),
        };

        let result = check_prerequisites_with(&executor).expect("check should succeed");
        assert!(result.docker_running);
        assert!(result.git_installed);
        assert!(result.platform_installed);
    }

    #[test]
    fn docker_env_preamble_probes_colima_and_repairs_cli_plugins() {
        let prereq_cmd = nod_docker_prereq_check_command();
        assert!(prereq_cmd.contains(".colima/default/docker.sock"));
        assert!(prereq_cmd.contains(".orbstack/run/docker.sock"));
        assert!(prereq_cmd.contains("/opt/homebrew/lib/docker/cli-plugins/docker-compose"));
        assert!(prereq_cmd.contains("/opt/homebrew/lib/docker/cli-plugins/docker-buildx"));
        assert!(prereq_cmd.contains("docker-compose version"));

        let local_install = nod_install_command("/tmp/.nod", false);
        assert!(local_install.contains("brew install docker-compose"));
        assert!(local_install.contains("brew install docker-buildx"));
    }

    #[test]
    fn write_nod_file_command_places_heredoc_delimiter_on_its_own_line() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "clawnetes-nod-write-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let env_path = tmp_dir.join(".env");
        let env_path_str = env_path.to_string_lossy().to_string();

        let cmd = build_write_nod_file_command(&env_path_str, "PORT=4310\nLLM_PROVIDER=google\n", true);
        assert!(cmd.contains("\n__CLAWNETES_NOD_EOF__\nchmod 600 "));
        shell_command(&cmd).expect("shell heredoc write should succeed");

        let written = std::fs::read_to_string(&env_path).expect("read written .env");
        assert_eq!(written, "PORT=4310\nLLM_PROVIDER=google\n");
        assert!(!written.contains("__CLAWNETES_NOD_EOF__"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn nod_install_command_unsets_secret_overrides_and_runs_setup() {
        let local_cmd = nod_install_command("/tmp/.nod", false);
        assert!(local_cmd.contains(NOD_REPO_URL));
        assert!(local_cmd.contains("sh setup.sh"));
        assert!(local_cmd.contains("unset NOD_AUTH_TOKEN NOD_VAULT_KEY NOD_POSTGRES_PASSWORD"));
        assert!(!local_cmd.contains("https://get.docker.com"));

        let remote_cmd = nod_install_command("/home/ubuntu/.nod", true);
        assert!(remote_cmd.contains("https://get.docker.com"));
        assert!(remote_cmd.contains("sh setup.sh"));
    }

    #[test]
    fn nod_maintenance_commands_support_all_actions() {
        assert!(nod_maintenance_command("/tmp/.nod", "repair")
            .unwrap()
            .contains("up -d --wait"));
        assert!(nod_maintenance_command("/tmp/.nod", "audit")
            .unwrap()
            .contains("config --quiet"));
        assert!(nod_maintenance_command("/tmp/.nod", "update")
            .unwrap()
            .contains("pull --ff-only"));
        assert!(nod_maintenance_command("/tmp/.nod", "uninstall")
            .unwrap()
            .contains("down --volumes"));
        assert!(nod_maintenance_command("/tmp/.nod", "unknown").is_err());
    }

    #[test]
    fn apply_remote_chat_tunnel_rewrites_nod_bootstrap_url() {
        let bootstrap = GatewayChatBootstrap {
            ws_url: String::new(),
            auth_token: "a".repeat(64),
            target_environment: "local".to_string(),
            gateway_port: DEFAULT_NOD_PORT,
            tunnel_active: false,
            openclaw_version: "nod-v0.11.1".to_string(),
            platform: Some("nod".to_string()),
            chat_transport: Some("nod-api".to_string()),
            api_base_url: Some("http://127.0.0.1:4310".to_string()),
            api_key: Some("a".repeat(64)),
            supports_runs: Some(false),
            supports_agent_discovery: Some(true),
        };

        let tunneled = apply_remote_chat_tunnel(bootstrap);
        assert_eq!(tunneled.target_environment, "cloud");
        assert!(tunneled.tunnel_active);
        assert_eq!(tunneled.gateway_port, 4310);
        assert_eq!(
            tunneled.api_base_url.as_deref(),
            Some("http://127.0.0.1:28789")
        );
    }

    #[test]
    fn get_config_reads_nod_env_fields() {
        let env_cmd = format!(
            "{}cat '/tmp/test-home/.nod/nod/deployment/self-host/.env' 2>/dev/null || true",
            nod_prefix("/tmp/test-home/.nod")
        );
        let meta_cmd = format!(
            "{}cat '/tmp/test-home/.nod/clawnetes-meta.json' 2>/dev/null || true",
            nod_prefix("/tmp/test-home/.nod")
        );
        let executor = FakeExecutor {
            success_commands: HashSet::new(),
            files: HashMap::from([
                (
                    env_cmd,
                    "PORT=4315\nNOD_BIND_ADDRESS=127.0.0.1\nNOD_PUBLIC_URL=http://localhost:4315\nNOD_AUTH_TOKEN=tok123\nLLM_PROVIDER=anthropic\nLLM_MODEL=claude-opus-4-6\nANTHROPIC_API_KEY=sk-ant-nod\nTELEGRAM_BOT_TOKEN=tg-1\nTELEGRAM_ALLOWED_USER_ID=42\n"
                        .to_string(),
                ),
                (meta_cmd, String::new()),
            ]),
        };

        let cfg = get_config_with(&executor).expect("config should load");
        assert_eq!(cfg.platform, "nod");
        assert_eq!(cfg.provider, "anthropic");
        assert_eq!(cfg.model, "anthropic/claude-opus-4-6");
        assert_eq!(cfg.api_key, "sk-ant-nod");
        assert_eq!(cfg.gateway_port, 4315);
        assert_eq!(cfg.nod_public_url.as_deref(), Some("http://localhost:4315"));
        assert_eq!(cfg.nod_telegram_allowed_user_id.as_deref(), Some("42"));
    }
}
