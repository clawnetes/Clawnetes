use crate::error::ClawError;
use crate::executor::{CommandExecutor, LocalExecutor, SshExecutor};
use crate::system::shell_command;
use crate::types::{PrereqCheck, RemoteInfo};

pub const OPENCLAW_NPM_PACKAGE: &str = "openclaw@latest";
pub const OPENCLAW_NODE_MAJOR_LINE: &str = "24";
pub const NODESOURCE_SETUP_24_URL: &str = "https://deb.nodesource.com/setup_24.x";

/// OpenClaw 2026.12+ requires Node.js `>=24.16.0 <25 || >=26.1.0`.
pub fn parse_node_semver(version_output: &str) -> Option<(u64, u64, u64)> {
    let token = version_output
        .lines()
        .find_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        })?
        .trim_start_matches('v')
        .split(['-', '+', ' '])
        .next()?;

    let mut parts = token.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_supported_openclaw_node_version(version_output: &str) -> bool {
    match parse_node_semver(version_output) {
        Some((24, minor, _)) => minor >= 16,
        Some((26, minor, _)) => minor >= 1,
        Some((major, _, _)) => major > 26,
        None => false,
    }
}

pub fn openclaw_npm_install_command(sudo_prefix: &str) -> String {
    format!("{}npm install -g {}", sudo_prefix, OPENCLAW_NPM_PACKAGE)
}

fn check_prerequisites_with<E: CommandExecutor>(executor: &E) -> Result<PrereqCheck, ClawError> {
    let node_installed = executor
        .run("node -v")
        .map(|output| is_supported_openclaw_node_version(&output))
        .unwrap_or(false);
    let openclaw_installed = executor.run("openclaw --version").is_ok();

    Ok(PrereqCheck {
        node_installed,
        docker_running: true,
        openclaw_installed,
    })
}

pub fn check_prerequisites() -> PrereqCheck {
    #[cfg(target_os = "windows")]
    {
        use crate::system::check_wsl2_installed;
        let wsl2_ok = check_wsl2_installed();
        if !wsl2_ok {
            return PrereqCheck {
                node_installed: false,
                docker_running: true,
                openclaw_installed: false,
            };
        }
    }

    check_prerequisites_with(&LocalExecutor).unwrap_or(PrereqCheck {
        node_installed: false,
        docker_running: true,
        openclaw_installed: false,
    })
}

pub fn install_openclaw() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use crate::system::{ensure_wsl2_installed, wsl_root_command};
        ensure_wsl2_installed()?;
        wsl_root_command(&openclaw_npm_install_command(""))?;
        shell_command("openclaw --version")?;
        Ok("OpenClaw installed successfully in WSL2.".to_string())
    }

    #[cfg(not(target_os = "windows"))]
    {
        shell_command(&openclaw_npm_install_command(""))?;
        shell_command("openclaw --version")?;
        Ok("OpenClaw installed successfully.".to_string())
    }
}

pub fn install_local_nodejs() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use crate::system::{ensure_wsl2_installed, wait_for_wsl_ready, wsl_root_command};
        ensure_wsl2_installed()?;
        wait_for_wsl_ready(30)
            .map_err(|e| format!("WSL not ready for Node.js installation: {}", e))?;
        wsl_root_command(&format!(
            "curl -fsSL {} | bash -",
            NODESOURCE_SETUP_24_URL
        ))
        .map_err(|e| format!("Failed to add NodeSource Node 24 repository: {}", e))?;
        wsl_root_command("apt-get install -y nodejs")
            .map_err(|e| format!("Failed to install Node.js 24 in WSL2: {}", e))?;
        return Ok("Node.js 24 LTS installed successfully in WSL2.".to_string());
    }

    #[cfg(not(target_os = "windows"))]
    {
        if shell_command("[ -s \"$HOME/.nvm/nvm.sh\" ]").is_ok() {
            let nvm_cmd = format!(
                "/bin/bash -c 'export NVM_DIR=\"$HOME/.nvm\"; \
                 [ -s \"$NVM_DIR/nvm.sh\" ] && . \"$NVM_DIR/nvm.sh\"; \
                 nvm install {major} && nvm use {major} && nvm alias default {major}'",
                major = OPENCLAW_NODE_MAJOR_LINE
            );
            if let Ok(output) = shell_command(&nvm_cmd) {
                return Ok(output);
            }
        }

        if shell_command("brew --version").is_ok() {
            let brew_cmd = format!(
                "brew install node@{major} && brew link --overwrite --force node@{major}",
                major = OPENCLAW_NODE_MAJOR_LINE
            );
            return shell_command(&brew_cmd)
                .map_err(|e| format!("Failed to install Node.js {} via Homebrew: {}", OPENCLAW_NODE_MAJOR_LINE, e));
        }

        let install_nvm_cmd =
            "curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.1/install.sh | bash";
        shell_command(install_nvm_cmd).map_err(|e| format!("Failed to install nvm: {}", e))?;

        let install_node_cmd = format!(
            "/bin/bash -c 'export NVM_DIR=\"$HOME/.nvm\"; \
             [ -s \"$NVM_DIR/nvm.sh\" ] && . \"$NVM_DIR/nvm.sh\"; \
             nvm install {major} && nvm use {major} && nvm alias default {major}'",
            major = OPENCLAW_NODE_MAJOR_LINE
        );

        shell_command(&install_node_cmd)
            .map_err(|e| format!("Failed to install Node.js {} via nvm: {}", OPENCLAW_NODE_MAJOR_LINE, e))
    }
}

pub fn install_skill(name: &str) -> Result<String, String> {
    install_skill_with(&LocalExecutor, name).map_err(String::from)
}

pub fn install_remote_skill(remote: &RemoteInfo, name: &str) -> Result<String, String> {
    let executor = SshExecutor::connect(remote).map_err(String::from)?;
    install_skill_with(&executor, name).map_err(String::from)
}

pub fn check_remote_prerequisites(remote: &RemoteInfo) -> Result<PrereqCheck, String> {
    let executor = SshExecutor::connect(remote).map_err(String::from)?;
    check_prerequisites_with(&executor).map_err(String::from)
}

fn install_skill_with<E: CommandExecutor>(executor: &E, name: &str) -> Result<String, ClawError> {
    executor.run(&format!("npx clawhub install {}", name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeExecutor {
        outputs: HashMap<String, String>,
    }

    impl CommandExecutor for FakeExecutor {
        fn run(&self, cmd: &str) -> Result<String, ClawError> {
            self.outputs
                .get(cmd)
                .cloned()
                .ok_or_else(|| ClawError::System("command failed".to_string()))
        }

        fn home_dir(&self) -> Result<String, ClawError> {
            Ok("/tmp/fake".to_string())
        }
    }

    #[test]
    fn supported_node_version_matches_openclaw_engine_range() {
        assert!(is_supported_openclaw_node_version("v24.16.0\n"));
        assert!(is_supported_openclaw_node_version("v24.24.0"));
        assert!(is_supported_openclaw_node_version("v26.1.0"));
        assert!(is_supported_openclaw_node_version("v26.15.1"));
        assert!(is_supported_openclaw_node_version("v27.0.0"));

        assert!(!is_supported_openclaw_node_version("v20.19.0"));
        assert!(!is_supported_openclaw_node_version("v22.22.1"));
        assert!(!is_supported_openclaw_node_version("v24.15.9"));
        assert!(!is_supported_openclaw_node_version("v25.0.0"));
        assert!(!is_supported_openclaw_node_version("v26.0.9"));
        assert!(!is_supported_openclaw_node_version("not-a-version"));
    }

    #[test]
    fn openclaw_npm_install_uses_latest_channel() {
        assert_eq!(openclaw_npm_install_command(""), "npm install -g openclaw@latest");
        assert_eq!(
            openclaw_npm_install_command("sudo "),
            "sudo npm install -g openclaw@latest"
        );
    }

    #[test]
    fn check_prerequisites_with_detects_supported_node_and_openclaw() {
        let executor = FakeExecutor {
            outputs: HashMap::from([
                ("node -v".to_string(), "v24.24.0\n".to_string()),
                ("openclaw --version".to_string(), "2026.12.15\n".to_string()),
            ]),
        };

        let prereqs = check_prerequisites_with(&executor).expect("should build prereqs");
        assert!(prereqs.node_installed);
        assert!(prereqs.openclaw_installed);
    }

    #[test]
    fn check_prerequisites_with_rejects_legacy_node_22() {
        let executor = FakeExecutor {
            outputs: HashMap::from([
                ("node -v".to_string(), "v22.22.1\n".to_string()),
                ("openclaw --version".to_string(), "2026.4.8\n".to_string()),
            ]),
        };

        let prereqs = check_prerequisites_with(&executor).expect("should build prereqs");
        assert!(!prereqs.node_installed);
        assert!(prereqs.openclaw_installed);
    }

    #[test]
    fn install_skill_with_runs_clawhub_install() {
        let executor = FakeExecutor {
            outputs: HashMap::from([(
                "npx clawhub install web-search".to_string(),
                "ok".to_string(),
            )]),
        };

        assert!(install_skill_with(&executor, "web-search").is_ok());
    }
}
