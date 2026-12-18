use crate::install::{is_supported_openclaw_node_version, openclaw_npm_install_command, NODESOURCE_SETUP_24_URL, OPENCLAW_NODE_MAJOR_LINE};
use crate::ssh::{connect_ssh, execute_ssh, get_env_prefix};
use crate::system::shell_command;
use crate::types::RemoteInfo;

fn remote_env_prefix(sess: &ssh2::Session) -> (String, String) {
    let os_type = execute_ssh(sess, "uname -s")
        .unwrap_or_else(|_| "Linux".to_string())
        .trim()
        .to_string();
    let prefix = get_env_prefix(&os_type);
    (os_type, prefix)
}

pub fn get_openclaw_version() -> String {
    match shell_command("openclaw --version") {
        Ok(v) => v.trim().to_string(),
        Err(_) => "Not installed".to_string(),
    }
}

pub fn uninstall_openclaw() -> Result<String, String> {
    let _ = shell_command("openclaw gateway stop --force || openclaw gateway stop || true");

    #[cfg(target_os = "windows")]
    {
        use crate::system::{wsl_remove_dir, wsl_root_command};
        wsl_root_command("npm uninstall -g openclaw")?;
        wsl_remove_dir("~/.openclaw")?;
    }

    #[cfg(not(target_os = "windows"))]
    {
        shell_command("npm uninstall -g openclaw")?;
        let home = dirs::home_dir().ok_or("Could not find home directory")?;
        let openclaw_root = home.join(".openclaw");
        if openclaw_root.exists() {
            std::fs::remove_dir_all(openclaw_root).map_err(|e| e.to_string())?;
        }
    }

    Ok("OpenClaw has been completely uninstalled.".to_string())
}

pub fn run_doctor_repair() -> Result<String, String> {
    shell_command("openclaw doctor --repair --yes")
}

pub fn run_security_audit_fix() -> Result<String, String> {
    shell_command("openclaw security audit --fix")
}

pub fn get_remote_openclaw_version(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let (_, prefix) = remote_env_prefix(&sess);
    match execute_ssh(&sess, &format!("{}openclaw --version", prefix)) {
        Ok(v) => Ok(v.trim().to_string()),
        Err(_) => Ok("Not installed".to_string()),
    }
}

pub fn run_remote_doctor_repair(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let (_, prefix) = remote_env_prefix(&sess);
    execute_ssh(&sess, &format!("{}openclaw doctor --repair --yes", prefix))
}

pub fn run_remote_security_audit_fix(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let (_, prefix) = remote_env_prefix(&sess);
    execute_ssh(&sess, &format!("{}openclaw security audit --fix", prefix))
}

pub fn uninstall_remote_openclaw(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let (_, prefix) = remote_env_prefix(&sess);
    let is_root = execute_ssh(&sess, "id -u").map(|u| u.trim() == "0").unwrap_or(false);
    let sudo_prefix = if is_root { "" } else { "sudo " };
    let _ = execute_ssh(
        &sess,
        &format!("{}openclaw gateway stop --force || {}openclaw gateway stop || true", prefix, prefix),
    );
    execute_ssh(&sess, &format!("{}{}npm uninstall -g openclaw", prefix, sudo_prefix))?;
    execute_ssh(&sess, "rm -rf ~/.openclaw")?;
    Ok("OpenClaw has been completely uninstalled from the remote server.".to_string())
}

pub fn update_remote_openclaw(remote: &RemoteInfo) -> Result<String, String> {
    let sess = connect_ssh(remote)?;
    let (os_type, prefix) = remote_env_prefix(&sess);
    let is_root = execute_ssh(&sess, "id -u").map(|u| u.trim() == "0").unwrap_or(false);
    let sudo_prefix = if is_root { "" } else { "sudo " };

    let node_supported = execute_ssh(&sess, &format!("{}node -v", prefix))
        .map(|output| is_supported_openclaw_node_version(&output))
        .unwrap_or(false);

    if !node_supported {
        if os_type == "Linux" {
            let setup_cmd = if is_root {
                format!("curl -fsSL {} | bash -", NODESOURCE_SETUP_24_URL)
            } else {
                format!("curl -fsSL {} | sudo -E bash -", NODESOURCE_SETUP_24_URL)
            };
            execute_ssh(&sess, &setup_cmd)?;
            execute_ssh(&sess, &format!("{}apt-get install -y nodejs", sudo_prefix))?;
        } else if os_type == "Darwin" {
            execute_ssh(
                &sess,
                &format!(
                    "{}brew install node@{major} && brew link --overwrite --force node@{major}",
                    prefix,
                    major = OPENCLAW_NODE_MAJOR_LINE
                ),
            )?;
        }
    }

    let npm_install = if os_type == "Linux" {
        format!("{}{}", prefix, openclaw_npm_install_command(sudo_prefix))
    } else {
        format!("{}{}", prefix, openclaw_npm_install_command(""))
    };
    execute_ssh(&sess, &npm_install)?;
    let _ = execute_ssh(&sess, &format!("{}openclaw doctor --fix --yes || true", prefix));
    execute_ssh(&sess, &format!("{}openclaw gateway restart", prefix))?;
    Ok("OpenClaw has been updated to the latest version on the remote server.".to_string())
}
