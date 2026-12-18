use std::net::TcpStream;
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::Duration;
use tokio::time::sleep;

use crate::ssh::{connect_ssh, execute_ssh, get_env_prefix};
use crate::system::shell_command;
use crate::types::{GatewayChatBootstrap, RemoteInfo};

const REMOTE_SSH_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const REMOTE_TUNNEL_RESTART_SETTLE_TIME: Duration = Duration::from_millis(250);
const DEFAULT_GATEWAY_PORT: u16 = crate::ssh::DEFAULT_GATEWAY_PORT;

fn should_restart_remote_tunnel(tunnel_flag_running: bool, local_port_ready: bool) -> bool {
    tunnel_flag_running && !local_port_ready
}

pub fn parse_gateway_token_cli_output(output: &str) -> Option<String> {
    let token = output.trim().trim_matches('"').to_string();
    if token.is_empty()
        || token == "null"
        || token == "undefined"
        || token == "__OPENCLAW_REDACTED__"
    {
        None
    } else {
        Some(token)
    }
}

pub fn parse_dashboard_url_cli_output(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Dashboard URL: ")
            .map(|url| url.trim().to_string())
            .filter(|url| !url.is_empty())
    })
}

fn parse_port_suffix(segment: &str) -> Option<u16> {
    let digits: String = segment
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse::<u16>().ok()
}

pub fn parse_gateway_status_port(output: &str) -> Option<u16> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Listening:") {
            if let Some(port) = rest.rsplit(':').next().and_then(parse_port_suffix) {
                return Some(port);
            }
        }
    }

    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(port_idx) = trimmed.find("port=") {
            if let Some(port) = parse_port_suffix(&trimmed[port_idx + 5..]) {
                return Some(port);
            }
        }
        if let Some(flag_idx) = trimmed.find("--port ") {
            if let Some(port) = parse_port_suffix(&trimmed[flag_idx + 7..]) {
                return Some(port);
            }
        }
    }

    None
}

fn build_remote_tunnel_dashboard_url(token: &str) -> String {
    format!(
        "http://127.0.0.1:{}/#token={}",
        crate::ssh::REMOTE_TUNNEL_LOCAL_PORT,
        token
    )
}

fn build_remote_tunnel_ws_url() -> String {
    format!("ws://127.0.0.1:{}", crate::ssh::REMOTE_TUNNEL_LOCAL_PORT)
}

pub fn extract_gateway_token_from_config(
    config_str: &str,
    context: &str,
) -> Result<String, String> {
    let json: serde_json::Value = serde_json::from_str(config_str).map_err(|e| e.to_string())?;
    json.get("gateway")
        .and_then(|g| g.get("auth"))
        .and_then(|a| a.get("token"))
        .and_then(|t| t.as_str())
        .map(|token| token.to_string())
        .ok_or_else(|| format!("Could not find gateway token in {}", context))
}

pub fn get_remote_gateway_token(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let os_type = execute_ssh(&sess, "uname -s")?.trim().to_string();
    let prefix = get_env_prefix(&os_type);
    let cli_token = execute_ssh(
        &sess,
        &format!("{}openclaw config get gateway.auth.token", prefix),
    )
    .ok()
    .and_then(|output| parse_gateway_token_cli_output(&output));

    if let Some(token) = cli_token {
        return Ok(token);
    }

    let content = execute_ssh(&sess, "cat ~/.openclaw/openclaw.json")?;
    extract_gateway_token_from_config(&content, "remote config")
}

fn execute_remote_ssh_command_with_timeout(
    remote: &RemoteInfo,
    cmd: &str,
    timeout: Duration,
    context: &str,
) -> Result<String, String> {
    let remote = remote.clone();
    let cmd = cmd.to_string();
    let context = context.to_string();
    let (sender, receiver) = std::sync::mpsc::channel();

    thread::spawn(move || {
        let result = (|| {
            let sess = connect_ssh(&remote)?;
            execute_ssh(&sess, &cmd)
        })();
        let _ = sender.send(result);
    });

    match receiver.recv_timeout(timeout) {
        Ok(result) => result.map_err(|err| format!("{}: {}", context, err)),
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

fn get_remote_env_prefix_with_timeout(
    remote: &RemoteInfo,
    timeout: Duration,
) -> Result<String, String> {
    let os_type = execute_remote_ssh_command_with_timeout(
        remote,
        "uname -s",
        timeout,
        "detecting remote OS",
    )?;
    Ok(get_env_prefix(os_type.trim()))
}

fn get_remote_gateway_token_with_timeout(
    remote: &RemoteInfo,
    timeout: Duration,
) -> Result<String, String> {
    let prefix = get_remote_env_prefix_with_timeout(remote, timeout)?;
    let cli_token = execute_remote_ssh_command_with_timeout(
        remote,
        &format!("{}openclaw config get gateway.auth.token", prefix),
        timeout,
        "reading remote gateway token via OpenClaw CLI",
    )
    .ok()
    .and_then(|output| parse_gateway_token_cli_output(&output));

    if let Some(token) = cli_token {
        return Ok(token);
    }

    let content = execute_remote_ssh_command_with_timeout(
        remote,
        "cat ~/.openclaw/openclaw.json",
        timeout,
        "reading remote OpenClaw config",
    )?;
    extract_gateway_token_from_config(&content, "remote config")
}

fn extract_gateway_port_from_config(config_str: &str, context: &str) -> Result<u16, String> {
    let json: serde_json::Value = serde_json::from_str(config_str).map_err(|e| e.to_string())?;
    json.get("gateway")
        .and_then(|gateway| gateway.get("port"))
        .and_then(|port| port.as_u64())
        .and_then(|port| u16::try_from(port).ok())
        .ok_or_else(|| format!("Could not find gateway port in {}", context))
}

fn resolve_local_gateway_port(preferred_port: u16) -> u16 {
    if TcpStream::connect(("127.0.0.1", preferred_port)).is_ok() {
        return preferred_port;
    }

    if let Some(status_port) = shell_command("openclaw gateway status")
        .ok()
        .and_then(|output| parse_gateway_status_port(&output))
    {
        return status_port;
    }

    #[cfg(target_os = "windows")]
    {
        use crate::system::{wsl_home_dir, wsl_read_file};

        if let Ok(home) = wsl_home_dir() {
            let config_path = format!("{}/.openclaw/openclaw.json", home.trim());
            if let Ok(config_str) = wsl_read_file(&config_path) {
                if let Ok(port) = extract_gateway_port_from_config(&config_str, "config") {
                    return port;
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(home) = dirs::home_dir() {
            let config_path = home.join(".openclaw").join("openclaw.json");
            if let Ok(config_str) = std::fs::read_to_string(config_path) {
                if let Ok(port) = extract_gateway_port_from_config(&config_str, "config") {
                    return port;
                }
            }
        }
    }

    if preferred_port != DEFAULT_GATEWAY_PORT
        && TcpStream::connect(("127.0.0.1", DEFAULT_GATEWAY_PORT)).is_ok()
    {
        return DEFAULT_GATEWAY_PORT;
    }

    preferred_port.max(1)
}

fn resolve_remote_gateway_port(remote: &RemoteInfo, preferred_port: u16) -> Result<u16, String> {
    let prefix = get_remote_env_prefix_with_timeout(remote, REMOTE_SSH_COMMAND_TIMEOUT)?;

    if let Ok(status_output) = execute_remote_ssh_command_with_timeout(
        remote,
        &format!("{}openclaw gateway status", prefix),
        REMOTE_SSH_COMMAND_TIMEOUT,
        "checking remote gateway status",
    ) {
        if let Some(port) = parse_gateway_status_port(&status_output) {
            return Ok(port);
        }
    }

    if let Ok(config_output) = execute_remote_ssh_command_with_timeout(
        remote,
        "cat ~/.openclaw/openclaw.json",
        REMOTE_SSH_COMMAND_TIMEOUT,
        "reading remote OpenClaw config",
    ) {
        if let Ok(port) = extract_gateway_port_from_config(&config_output, "remote config") {
            return Ok(port);
        }
    }

    Ok(preferred_port.max(1))
}

pub fn ensure_remote_gateway_tunnel(
    remote: &RemoteInfo,
    remote_gateway_port: u16,
) -> Result<(), String> {
    let local_port_ready =
        crate::ssh::is_tunnel_listener_reachable(crate::ssh::REMOTE_TUNNEL_LOCAL_PORT);
    let tunnel_flag_running = crate::ssh::TUNNEL_RUNNING.load(std::sync::atomic::Ordering::Relaxed);

    if should_restart_remote_tunnel(tunnel_flag_running, local_port_ready) {
        crate::ssh::stop_ssh_tunnel();
        std::thread::sleep(REMOTE_TUNNEL_RESTART_SETTLE_TIME);
    }

    if crate::ssh::is_tunnel_listener_reachable(crate::ssh::REMOTE_TUNNEL_LOCAL_PORT) {
        return Ok(());
    }

    match crate::ssh::start_ssh_tunnel(remote, remote_gateway_port) {
        Ok(_) => Ok(()),
        Err(err)
            if err.contains("already running")
                && crate::ssh::is_tunnel_listener_reachable(
                    crate::ssh::REMOTE_TUNNEL_LOCAL_PORT,
                ) =>
        {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

pub fn get_local_gateway_token() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use crate::system::{wsl_home_dir, wsl_read_file, wsl_root_command};

        if let Some(token) = wsl_root_command("openclaw config get gateway.auth.token")
            .ok()
            .and_then(|output| parse_gateway_token_cli_output(&output))
        {
            return Ok(token);
        }

        let home = wsl_home_dir()?.trim().to_string();
        let config_path = format!("{}/.openclaw/openclaw.json", home);
        let config_str = wsl_read_file(&config_path)?;
        return extract_gateway_token_from_config(&config_str, "config");
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(token) = shell_command("openclaw config get gateway.auth.token")
            .ok()
            .and_then(|output| parse_gateway_token_cli_output(&output))
        {
            return Ok(token);
        }

        let home = dirs::home_dir().ok_or("Could not find home directory")?;
        let config_path = home.join(".openclaw").join("openclaw.json");
        let config_str = std::fs::read_to_string(&config_path).map_err(|e| e.to_string())?;
        extract_gateway_token_from_config(&config_str, "config")
    }
}

pub async fn start_gateway() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    let home = dirs::home_dir().ok_or("Could not find home directory")?;

    let _ = shell_command("openclaw gateway stop --force || openclaw gateway stop || true");
    sleep(Duration::from_secs(2)).await;

    #[cfg(target_os = "macos")]
    {
        let plist_path = home.join("Library/LaunchAgents/ai.openclaw.gateway.plist");
        if plist_path.exists() {
            let _ = shell_command(&format!(
                "launchctl bootstrap gui/$(id -u) \"{}\"",
                plist_path.to_string_lossy()
            ));
        }
    }

    let _ = shell_command("openclaw doctor --fix --yes || true");

    let start_output = shell_command("openclaw gateway start")?;

    if start_output.to_lowercase().contains("error")
        || start_output.to_lowercase().contains("failed")
    {
        return Err(format!("Gateway start may have failed: {}", start_output));
    }

    sleep(Duration::from_secs(5)).await;

    let mut last_error = String::new();
    for attempt in 1..=8 {
        if TcpStream::connect("127.0.0.1:18789").is_ok() {
            return Ok("Gateway started successfully and is accessible on port 18789.".to_string());
        }

        if let Ok(status) = shell_command("openclaw gateway status") {
            let status_lower = status.to_lowercase();
            last_error = format!("Status: {} | Port 18789: not accessible", status.trim());

            if status_lower.contains("starting") || status_lower.contains("initializing") {
                last_error = format!("Gateway is starting... (attempt {}/8)", attempt);
            }
        } else {
            last_error = format!("Gateway status check failed (attempt {}/8)", attempt);
        }

        if attempt < 8 {
            sleep(Duration::from_secs(3)).await;
        }
    }

    let final_status = shell_command("openclaw gateway status")
        .unwrap_or_else(|_| "Unable to get status".to_string());

    Err(format!(
        "Gateway did not become accessible on port 18789 after 24+ seconds.\n\
        Last status: {}\n\
        Final gateway status:\n{}\n\n\
        Troubleshooting:\n\
        1. Check gateway logs: 'openclaw gateway logs'\n\
        2. Check gateway status: 'openclaw gateway status'\n\
        3. Try manual start: 'openclaw gateway stop && openclaw gateway start'\n\
        4. Check if port 18789 is in use: 'lsof -i :18789'",
        last_error, final_status
    ))
}

pub async fn initialize_agent_sessions(agent_ids: &[String]) -> Result<String, String> {
    let mut initialized = 0;
    for id in agent_ids {
        if id == "main" {
            continue;
        }
        let _ = shell_command(&crate::config::build_agent_session_init_command(id));
        sleep(Duration::from_millis(500)).await;
        initialized += 1;
    }
    Ok(format!("Initialized {} agent sessions", initialized))
}

pub async fn generate_pairing_code() -> Result<String, String> {
    sleep(Duration::from_secs(2)).await;
    let _ = shell_command("openclaw gateway status");
    Ok("Ready! Send any message to your Telegram bot to start pairing. The bot will respond automatically with a code.".to_string())
}

pub fn approve_pairing(code: &str, remote: Option<&RemoteInfo>) -> Result<String, String> {
    let cmd_raw = format!("openclaw pairing approve {} --channel telegram", code);

    let output = if let Some(r) = remote {
        let sess = connect_ssh(r)?;
        let os_type = execute_ssh(&sess, "uname -s")?.trim().to_string();
        let prefix = get_env_prefix(&os_type);
        execute_ssh(&sess, &format!("{}{}", prefix, cmd_raw))
    } else {
        shell_command(&cmd_raw)
    };

    match output {
        Ok(out) => {
            let out_lower = out.to_lowercase();
            if out_lower.contains("error") {
                if out_lower.contains("no pending pairing request found") {
                    return Err("Invalid pairing code. Please make sure you sent a message to the bot and try again.".to_string());
                }
                return Err(out);
            }
            Ok("Pairing successful!".to_string())
        }
        Err(err) => {
            let err_lower = err.to_lowercase();
            if err_lower.contains("no pending pairing request found") {
                return Err("Invalid pairing code. Please make sure you sent a message to the bot and try again.".to_string());
            }
            Err(err)
        }
    }
}

pub fn get_dashboard_url(
    is_remote: bool,
    remote: Option<&RemoteInfo>,
    gateway_port: Option<u16>,
) -> Result<String, String> {
    let gateway_port = gateway_port.unwrap_or(crate::ssh::DEFAULT_GATEWAY_PORT);
    let token = if is_remote && remote.is_some() {
        let r = remote.unwrap();
        let sess = connect_ssh(r)?;
        let os_type = execute_ssh(&sess, "uname -s")?.trim().to_string();
        let prefix = get_env_prefix(&os_type);

        if let Some(token) = execute_ssh(
            &sess,
            &format!("{}openclaw config get gateway.auth.token", prefix),
        )
        .ok()
        .and_then(|output| parse_gateway_token_cli_output(&output))
        {
            token
        } else {
            let content = execute_ssh(&sess, "cat ~/.openclaw/openclaw.json")?;
            extract_gateway_token_from_config(&content, "remote config")?
        }
    } else {
        #[cfg(target_os = "windows")]
        {
            use crate::system::{wsl_home_dir, wsl_read_file, wsl_root_command};
            if let Some(url) = wsl_root_command("openclaw dashboard --no-open")
                .ok()
                .and_then(|output| parse_dashboard_url_cli_output(&output))
            {
                return Ok(url);
            }

            if let Some(token) = wsl_root_command("openclaw config get gateway.auth.token")
                .ok()
                .and_then(|output| parse_gateway_token_cli_output(&output))
            {
                token
            } else {
                let home = wsl_home_dir()?.trim().to_string();
                let config_path = format!("{}/.openclaw/openclaw.json", home);
                let config_str = wsl_read_file(&config_path)?;
                extract_gateway_token_from_config(&config_str, "config")?
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            if let Some(url) = shell_command("openclaw dashboard --no-open")
                .ok()
                .and_then(|output| parse_dashboard_url_cli_output(&output))
            {
                return Ok(url);
            }

            get_local_gateway_token()?
        }
    };

    if is_remote && remote.is_some() {
        return Ok(build_remote_tunnel_dashboard_url(&token));
    }

    Ok(format!(
        "http://127.0.0.1:{}/#token={}",
        gateway_port, token
    ))
}

pub async fn prepare_gateway_chat_connection(
    gateway_port: u16,
    remote: Option<&RemoteInfo>,
) -> Result<GatewayChatBootstrap, String> {
    if let Some(remote) = remote {
        let remote = remote.clone();

        return tauri::async_runtime::spawn_blocking(
            move || -> Result<GatewayChatBootstrap, String> {
                let remote_gateway_port = resolve_remote_gateway_port(&remote, gateway_port)?;
                ensure_remote_gateway_tunnel(&remote, remote_gateway_port)?;
                if let Err(first_error) = verify_tunnel_connectivity(&remote, remote_gateway_port, Some(crate::platforms::types::AgentPlatform::Openclaw)) {
                    crate::ssh::stop_ssh_tunnel();
                    std::thread::sleep(REMOTE_TUNNEL_RESTART_SETTLE_TIME);
                    ensure_remote_gateway_tunnel(&remote, remote_gateway_port)?;
                    verify_tunnel_connectivity(&remote, remote_gateway_port, Some(crate::platforms::types::AgentPlatform::Openclaw)).map_err(
                        |retry_error| {
                            format!(
                                "{} Remote port resolved to {}.",
                                retry_error, remote_gateway_port
                            )
                        },
                    )?;
                    let _ = first_error;
                }

                Ok(GatewayChatBootstrap {
                    ws_url: build_remote_tunnel_ws_url(),
                    auth_token: get_remote_gateway_token_with_timeout(
                        &remote,
                        REMOTE_SSH_COMMAND_TIMEOUT,
                    )?,
                    target_environment: "cloud".to_string(),
                    gateway_port: crate::ssh::REMOTE_TUNNEL_LOCAL_PORT,
                    tunnel_active: true,
                    openclaw_version: crate::maintenance::get_remote_openclaw_version(&remote)?,
                    platform: Some("openclaw".to_string()),
                    chat_transport: Some("openclaw-gateway".to_string()),
                    api_base_url: None,
                    api_key: None,
                    supports_runs: Some(false),
                    supports_agent_discovery: Some(true),
                })
            },
        )
        .await
        .map_err(|err| err.to_string())?;
    }

    let mut effective_gateway_port = resolve_local_gateway_port(gateway_port);
    if TcpStream::connect(("127.0.0.1", effective_gateway_port)).is_err() {
        start_gateway().await?;
        effective_gateway_port = resolve_local_gateway_port(DEFAULT_GATEWAY_PORT);
    }

    Ok(GatewayChatBootstrap {
        ws_url: format!("ws://127.0.0.1:{}", effective_gateway_port),
        auth_token: get_local_gateway_token()?,
        target_environment: "local".to_string(),
        gateway_port: effective_gateway_port,
        tunnel_active: false,
        openclaw_version: crate::maintenance::get_openclaw_version(),
        platform: Some("openclaw".to_string()),
        chat_transport: Some("openclaw-gateway".to_string()),
        api_base_url: None,
        api_key: None,
        supports_runs: Some(false),
        supports_agent_discovery: Some(true),
    })
}

pub fn verify_tunnel_connectivity(
    remote: &RemoteInfo,
    remote_gateway_port: u16,
    platform: Option<crate::platforms::types::AgentPlatform>,
) -> Result<bool, String> {
    let mut last_error = String::from("No attempts made");

    for i in 0..30 {
        if i > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }

        if !crate::ssh::is_tunnel_listener_reachable(crate::ssh::REMOTE_TUNNEL_LOCAL_PORT) {
            last_error = format!(
                "Local tunnel port {} not reachable while forwarding to remote gateway port {}",
                crate::ssh::REMOTE_TUNNEL_LOCAL_PORT,
                remote_gateway_port
            );
            continue;
        }

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(5))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());

        if matches!(platform, Some(crate::platforms::types::AgentPlatform::Hermes)) {
            let url = format!(
                "http://127.0.0.1:{}/health",
                crate::ssh::REMOTE_TUNNEL_LOCAL_PORT
            );
            match client.get(&url).send() {
                Ok(resp) => {
                    if resp.status().is_success() {
                        return Ok(true);
                    } else {
                        last_error = format!("HTTP Error: Status {}", resp.status());
                    }
                }
                Err(e) => {
                    last_error = format!("HTTP Connection failed: {}", e);
                }
            }
            continue;
        }

        if matches!(platform, Some(crate::platforms::types::AgentPlatform::Nod)) {
            let token = match crate::platforms::nod::read_remote_nod_auth_token(remote) {
                Ok(token) => token,
                Err(e) => {
                    last_error = format!("Failed to read remote Nod auth token: {}", e);
                    continue;
                }
            };
            let url = format!(
                "http://127.0.0.1:{}/api/health",
                crate::ssh::REMOTE_TUNNEL_LOCAL_PORT
            );
            let mut req = client
                .get(&url)
                .header(reqwest::header::HOST, format!("localhost:{}", remote_gateway_port));
            if !token.trim().is_empty() {
                req = req.header(
                    reqwest::header::AUTHORIZATION,
                    format!("Bearer {}", token.trim()),
                );
            }
            match req.send() {
                Ok(resp) => {
                    if resp.status().is_success() {
                        return Ok(true);
                    } else {
                        last_error = format!("Nod HTTP Error: Status {}", resp.status());
                    }
                }
                Err(e) => {
                    last_error = format!("Nod HTTP Connection failed: {}", e);
                }
            }
            continue;
        }

        let prefix = match get_remote_env_prefix_with_timeout(remote, REMOTE_SSH_COMMAND_TIMEOUT) {
            Ok(prefix) => prefix,
            Err(e) => {
                last_error = e;
                continue;
            }
        };

        let check_process = execute_remote_ssh_command_with_timeout(
            remote,
            "ps aux | grep openclaw | grep -v grep",
            REMOTE_SSH_COMMAND_TIMEOUT,
            "checking remote OpenClaw processes",
        );
        if let Ok(output) = check_process {
            if output.trim().is_empty() {
                let status_cmd = execute_remote_ssh_command_with_timeout(
                    remote,
                    &format!("{}openclaw gateway status", prefix),
                    REMOTE_SSH_COMMAND_TIMEOUT,
                    "checking remote gateway status",
                );
                if let Ok(status) = status_cmd {
                    if status.to_lowercase().contains("stopped")
                        || status.to_lowercase().contains("error")
                    {
                        last_error =
                            format!("Remote gateway is not running. Status: {}", status.trim());
                        continue;
                    }
                } else {
                    last_error = "Remote openclaw process not found".to_string();
                    continue;
                }
            }
        } else if let Err(e) = check_process {
            last_error = e;
            continue;
        }

        let token = match get_remote_gateway_token_with_timeout(remote, REMOTE_SSH_COMMAND_TIMEOUT)
        {
            Ok(token) => token,
            Err(e) => {
                last_error = format!("Failed to read remote gateway token: {}", e);
                continue;
            }
        };

        let url = format!(
            "http://127.0.0.1:{}/?token={}",
            crate::ssh::REMOTE_TUNNEL_LOCAL_PORT,
            token
        );

        match client.head(&url).send() {
            Ok(resp) => {
                if resp.status().is_success() || resp.status().is_redirection() {
                    return Ok(true);
                } else {
                    last_error = format!("HTTP Error: Status {}", resp.status());
                }
            }
            Err(e) => {
                last_error = format!("HTTP Connection failed: {}", e);
            }
        }
    }

    Err(format!(
        "Tunnel verification failed after 60s. Last error: {}",
        last_error
    ))
}

pub async fn restart_openclaw_gateway(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let os_type = execute_ssh(&sess, "uname -s")?.trim().to_string();
    let prefix = get_env_prefix(&os_type);
    let _ = execute_ssh(
        &sess,
        &format!(
            "{}openclaw gateway stop --force || {}openclaw gateway stop || true",
            prefix, prefix
        ),
    );
    sleep(Duration::from_secs(2)).await;
    execute_ssh(&sess, &format!("{}openclaw gateway start", prefix))?;
    Ok("Gateway restarted successfully.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_gateway_token_cli_output_valid() {
        assert_eq!(
            parse_gateway_token_cli_output("\"abc123\"\n"),
            Some("abc123".to_string())
        );
    }

    #[test]
    fn test_parse_gateway_token_cli_output_null() {
        assert_eq!(parse_gateway_token_cli_output("null\n"), None);
    }

    #[test]
    fn test_build_remote_tunnel_dashboard_url_uses_local_tunnel_port() {
        assert_eq!(
            build_remote_tunnel_dashboard_url("abc123"),
            "http://127.0.0.1:28789/#token=abc123"
        );
    }

    #[test]
    fn test_build_remote_tunnel_ws_url_uses_local_tunnel_port() {
        assert_eq!(build_remote_tunnel_ws_url(), "ws://127.0.0.1:28789");
    }

    #[test]
    fn test_parse_gateway_token_cli_output_empty() {
        assert_eq!(parse_gateway_token_cli_output(""), None);
    }

    #[test]
    fn test_parse_dashboard_url_cli_output_found() {
        let output = "Starting server...\nDashboard URL: http://localhost:18789/#token=abc\n";
        assert_eq!(
            parse_dashboard_url_cli_output(output),
            Some("http://localhost:18789/#token=abc".to_string())
        );
    }

    #[test]
    fn test_parse_dashboard_url_cli_output_not_found() {
        assert_eq!(parse_dashboard_url_cli_output("no url here"), None);
    }

    #[test]
    fn test_parse_gateway_status_port_prefers_listening_line() {
        let output = "Gateway: bind=loopback (127.0.0.1), port=9999 (service args)\nListening: 127.0.0.1:18789\n";
        assert_eq!(parse_gateway_status_port(output), Some(18789));
    }

    #[test]
    fn test_parse_gateway_status_port_reads_service_port_when_listening_missing() {
        let output = "Command: /usr/bin/node ... gateway --port 28789\nGateway: bind=loopback (127.0.0.1), port=28789 (service args)\n";
        assert_eq!(parse_gateway_status_port(output), Some(28789));
    }

    #[test]
    fn test_extract_gateway_token_from_config_valid() {
        let config = r#"{"gateway":{"auth":{"token":"my-token"}}}"#;
        assert_eq!(
            extract_gateway_token_from_config(config, "test").unwrap(),
            "my-token"
        );
    }

    #[test]
    fn test_extract_gateway_token_from_config_missing() {
        let config = r#"{"gateway":{}}"#;
        assert!(extract_gateway_token_from_config(config, "test").is_err());
    }

    #[test]
    fn test_extract_gateway_port_from_config_valid() {
        let config = r#"{"gateway":{"port":18789}}"#;
        assert_eq!(
            extract_gateway_port_from_config(config, "test").unwrap(),
            18789
        );
    }

    #[test]
    fn test_should_restart_remote_tunnel_only_for_stale_flag_state() {
        assert!(should_restart_remote_tunnel(true, false));
        assert!(!should_restart_remote_tunnel(true, true));
        assert!(!should_restart_remote_tunnel(false, false));
    }
}
