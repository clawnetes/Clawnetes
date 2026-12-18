use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use crate::core::env::{fast_local_exec, fast_local_exec_streaming, get_local_env};
use crate::core::ssh_pool::{
    exec_pooled, exec_pooled_streaming, sftp_file_exists, sftp_read_file, sftp_write_file,
};
use crate::error::ClawError;
use crate::system::shell_single_quote;
use crate::types::RemoteInfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Local,
    Remote,
}

pub trait ExecutionHost: Send + Sync {
    fn target_kind(&self) -> TargetKind;
    fn exec(&self, cmd: &str) -> Result<String, ClawError>;
    fn exec_streaming(
        &self,
        cmd: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        let out = self.exec(cmd)?;
        for line in out.lines() {
            on_line(line);
        }
        Ok(out)
    }
    fn read_file(&self, path: &str) -> Result<String, ClawError>;
    fn write_file(&self, path: &str, content: &str, private_mode: bool) -> Result<(), ClawError>;
    fn file_exists(&self, path: &str) -> bool;
    fn mkdir_p(&self, path: &str) -> Result<(), ClawError>;
    fn home_dir(&self) -> Result<String, ClawError>;
    #[allow(dead_code)]
    fn os_kind(&self) -> String;
    fn tcp_port_open(&self, host: &str, port: u16) -> bool;
}

pub struct LocalHost;

impl ExecutionHost for LocalHost {
    fn target_kind(&self) -> TargetKind {
        TargetKind::Local
    }

    fn exec(&self, cmd: &str) -> Result<String, ClawError> {
        fast_local_exec(cmd).map_err(ClawError::System)
    }

    fn exec_streaming(
        &self,
        cmd: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        fast_local_exec_streaming(cmd, on_line).map_err(ClawError::System)
    }

    fn read_file(&self, path: &str) -> Result<String, ClawError> {
        #[cfg(target_os = "windows")]
        {
            return crate::system::wsl_read_file(path).map_err(ClawError::System);
        }
        #[cfg(not(target_os = "windows"))]
        {
            fs::read_to_string(path).map_err(ClawError::from)
        }
    }

    fn write_file(&self, path: &str, content: &str, private_mode: bool) -> Result<(), ClawError> {
        #[cfg(target_os = "windows")]
        {
            let _ = private_mode;
            return crate::system::wsl_write_file(path, content).map_err(ClawError::System);
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(parent) = Path::new(path).parent() {
                fs::create_dir_all(parent).map_err(ClawError::from)?;
            }
            fs::write(path, content).map_err(ClawError::from)?;
            #[cfg(unix)]
            if private_mode {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            }
            Ok(())
        }
    }

    fn file_exists(&self, path: &str) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.exec(&format!("test -e {}", shell_single_quote(path)))
                .is_ok()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Path::new(path).exists()
        }
    }

    fn mkdir_p(&self, path: &str) -> Result<(), ClawError> {
        #[cfg(target_os = "windows")]
        {
            return crate::system::wsl_mkdir_p(path).map_err(ClawError::System);
        }
        #[cfg(not(target_os = "windows"))]
        {
            fs::create_dir_all(path).map_err(ClawError::from)
        }
    }

    fn home_dir(&self) -> Result<String, ClawError> {
        #[cfg(target_os = "windows")]
        {
            return crate::system::wsl_home_dir().map_err(ClawError::System);
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(get_local_env().home_dir)
        }
    }

    fn os_kind(&self) -> String {
        #[cfg(target_os = "macos")]
        {
            "Darwin".to_string()
        }
        #[cfg(target_os = "windows")]
        {
            "Windows".to_string()
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            "Linux".to_string()
        }
    }

    fn tcp_port_open(&self, host: &str, port: u16) -> bool {
        let ip = if host == "localhost" || host == "0.0.0.0" || host.is_empty() {
            "127.0.0.1"
        } else {
            host
        };
        let Ok(addr) = format!("{}:{}", ip, port).parse::<SocketAddr>() else {
            return false;
        };
        TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
    }
}

pub struct RemoteSshHost {
    remote: RemoteInfo,
    cached_home: std::sync::OnceLock<String>,
    #[allow(dead_code)]
    cached_os: std::sync::OnceLock<String>,
}

impl RemoteSshHost {
    pub fn new(remote: RemoteInfo) -> Self {
        Self {
            remote,
            cached_home: std::sync::OnceLock::new(),
            cached_os: std::sync::OnceLock::new(),
        }
    }

    #[allow(dead_code)]
    pub fn remote(&self) -> &RemoteInfo {
        &self.remote
    }
}

impl ExecutionHost for RemoteSshHost {
    fn target_kind(&self) -> TargetKind {
        TargetKind::Remote
    }

    fn exec(&self, cmd: &str) -> Result<String, ClawError> {
        exec_pooled(&self.remote, cmd).map_err(ClawError::Ssh)
    }

    fn exec_streaming(
        &self,
        cmd: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError> {
        exec_pooled_streaming(&self.remote, cmd, on_line).map_err(ClawError::Ssh)
    }

    fn read_file(&self, path: &str) -> Result<String, ClawError> {
        sftp_read_file(&self.remote, path).map_err(ClawError::Ssh)
    }

    fn write_file(&self, path: &str, content: &str, private_mode: bool) -> Result<(), ClawError> {
        if let Some(parent) = Path::new(path).parent() {
            let parent_str = parent.to_string_lossy();
            if !parent_str.is_empty() && parent_str != "/" {
                let _ = self.mkdir_p(&parent_str);
            }
        }
        sftp_write_file(&self.remote, path, content, private_mode).map_err(ClawError::Ssh)
    }

    fn file_exists(&self, path: &str) -> bool {
        sftp_file_exists(&self.remote, path)
    }

    fn mkdir_p(&self, path: &str) -> Result<(), ClawError> {
        self.exec(&format!("mkdir -p {}", shell_single_quote(path)))
            .map(|_| ())
    }

    fn home_dir(&self) -> Result<String, ClawError> {
        if let Some(home) = self.cached_home.get() {
            return Ok(home.clone());
        }
        let home = self.exec("printf '%s' \"$HOME\"")?.trim().to_string();
        if home.is_empty() {
            return Err(ClawError::Ssh("Remote $HOME is empty".to_string()));
        }
        let _ = self.cached_home.set(home.clone());
        Ok(home)
    }

    fn os_kind(&self) -> String {
        if let Some(os) = self.cached_os.get() {
            return os.clone();
        }
        let os = self
            .exec("uname -s")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Linux".to_string());
        let _ = self.cached_os.set(os.clone());
        os
    }

    fn tcp_port_open(&self, host: &str, port: u16) -> bool {
        let target = if host.is_empty() || host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            host
        };
        let cmd = format!(
            "(command -v nc >/dev/null 2>&1 && nc -z -w 1 {h} {p}) || \
             (command -v curl >/dev/null 2>&1 && curl -sS --max-time 1 http://{h}:{p}/ >/dev/null 2>&1) || \
             (bash -c 'exec 3<>/dev/tcp/{h}/{p}' 2>/dev/null)",
            h = shell_single_quote(target),
            p = port
        );
        self.exec(&cmd).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_host_writes_reads_and_sets_private_permissions_without_shell() {
        let host = LocalHost;
        let tmp = std::env::temp_dir().join(format!("clawnetes-v2-host-{}", std::process::id()));
        let file = tmp.join("nested").join("secret.env");
        let file_str = file.to_string_lossy().to_string();

        host.write_file(&file_str, "TOKEN=abc'\"$123\nLINE2=ok\n", true)
            .expect("write should succeed");
        assert!(host.file_exists(&file_str));
        let read = host.read_file(&file_str).expect("read should succeed");
        assert_eq!(read, "TOKEN=abc'\"$123\nLINE2=ok\n");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_dir_all(&tmp);
    }
}
