use std::fs;

use crate::core::env::fast_local_exec;
use crate::core::ssh_pool::{exec_pooled, sftp_read_file, sftp_write_file};
use crate::error::ClawError;
use crate::system::shell_single_quote;
use crate::types::RemoteInfo;

pub trait CommandExecutor {
    fn run(&self, cmd: &str) -> Result<String, ClawError>;

    fn read_file(&self, path: &str) -> Result<String, ClawError> {
        self.run(&format!("cat \"{}\"", path))
    }

    fn write_file(&self, path: &str, content: &str) -> Result<(), ClawError> {
        #[cfg(target_os = "windows")]
        {
            crate::system::wsl_write_file(path, content).map_err(ClawError::System)?;
            return Ok(());
        }

        #[cfg(not(target_os = "windows"))]
        {
            fs::write(path, content).map_err(ClawError::from)?;
            Ok(())
        }
    }

    fn mkdir_p(&self, path: &str) -> Result<(), ClawError> {
        self.run(&format!("mkdir -p \"{}\"", path)).map(|_| ())
    }

    fn home_dir(&self) -> Result<String, ClawError>;
}

pub struct LocalExecutor;

impl CommandExecutor for LocalExecutor {
    fn run(&self, cmd: &str) -> Result<String, ClawError> {
        fast_local_exec(cmd).map_err(ClawError::System)
    }

    fn read_file(&self, path: &str) -> Result<String, ClawError> {
        #[cfg(target_os = "windows")]
        {
            crate::system::wsl_read_file(path).map_err(ClawError::System)
        }

        #[cfg(not(target_os = "windows"))]
        {
            fs::read_to_string(path).map_err(ClawError::from)
        }
    }

    fn write_file(&self, path: &str, content: &str) -> Result<(), ClawError> {
        #[cfg(target_os = "windows")]
        {
            crate::system::wsl_write_file(path, content).map_err(ClawError::System)?;
            return Ok(());
        }

        #[cfg(not(target_os = "windows"))]
        {
            if let Some(parent) = std::path::Path::new(path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            fs::write(path, content).map_err(ClawError::from)?;
            Ok(())
        }
    }

    fn mkdir_p(&self, path: &str) -> Result<(), ClawError> {
        #[cfg(target_os = "windows")]
        {
            crate::system::wsl_mkdir_p(path).map_err(ClawError::System)?;
            return Ok(());
        }

        #[cfg(not(target_os = "windows"))]
        {
            fs::create_dir_all(path).map_err(ClawError::from)?;
            Ok(())
        }
    }

    fn home_dir(&self) -> Result<String, ClawError> {
        #[cfg(target_os = "windows")]
        {
            return crate::system::wsl_home_dir().map_err(ClawError::System);
        }

        #[cfg(not(target_os = "windows"))]
        {
            dirs::home_dir()
                .map(|path| path.to_string_lossy().to_string())
                .ok_or_else(|| ClawError::System("Could not find home directory".to_string()))
        }
    }
}

pub struct SshExecutor {
    remote: RemoteInfo,
}

impl SshExecutor {
    pub fn connect(remote: &RemoteInfo) -> Result<Self, ClawError> {
        // Warm/validate pooled SSH session.
        crate::core::ssh_pool::with_pooled_session(remote, |_| Ok(()))
            .map_err(ClawError::Ssh)?;
        Ok(Self {
            remote: remote.clone(),
        })
    }
}

impl CommandExecutor for SshExecutor {
    fn run(&self, cmd: &str) -> Result<String, ClawError> {
        exec_pooled(&self.remote, cmd).map_err(ClawError::Ssh)
    }

    fn read_file(&self, path: &str) -> Result<String, ClawError> {
        sftp_read_file(&self.remote, path).map_err(ClawError::Ssh)
    }

    fn write_file(&self, path: &str, content: &str) -> Result<(), ClawError> {
        sftp_write_file(&self.remote, path, content, false).map_err(ClawError::Ssh)
    }

    fn mkdir_p(&self, path: &str) -> Result<(), ClawError> {
        self.run(&format!("mkdir -p {}", shell_single_quote(path)))
            .map(|_| ())
    }

    fn home_dir(&self) -> Result<String, ClawError> {
        self.run("printf '%s' \"$HOME\"")
            .map(|value| value.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeExecutor {
        outputs: std::collections::HashMap<String, String>,
    }

    impl CommandExecutor for FakeExecutor {
        fn run(&self, cmd: &str) -> Result<String, ClawError> {
            self.outputs
                .get(cmd)
                .cloned()
                .ok_or_else(|| ClawError::System(format!("missing command: {}", cmd)))
        }

        fn home_dir(&self) -> Result<String, ClawError> {
            Ok("/tmp/fake".to_string())
        }
    }

    #[test]
    fn fake_executor_read_file_uses_run() {
        let executor = FakeExecutor {
            outputs: std::collections::HashMap::from([(
                "cat \"/tmp/file.txt\"".to_string(),
                "hello".to_string(),
            )]),
        };

        assert_eq!(
            executor
                .read_file("/tmp/file.txt")
                .expect("should read file"),
            "hello"
        );
    }
}
