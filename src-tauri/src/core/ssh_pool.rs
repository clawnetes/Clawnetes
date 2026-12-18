use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use ssh2::Session;

use crate::ssh::connect_ssh;
use crate::types::RemoteInfo;

const KEEPALIVE_PROBE_AFTER: Duration = Duration::from_secs(25);
const REMOTE_FAST_PATH: &str =
    "export PATH=\"/opt/homebrew/opt/node@24/bin:/usr/local/opt/node@24/bin:/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; \
     if [ -d \"$HOME/.nvm/versions/node\" ]; then \
       _nvm_bin=$(ls -d \"$HOME/.nvm/versions/node\"/*/bin 2>/dev/null | sort -V | tail -n 1); \
       [ -n \"$_nvm_bin\" ] && export PATH=\"$_nvm_bin:$PATH\"; \
     fi; ";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoolKey {
    ip: String,
    user: String,
    key_path: String,
    password_hash: String,
}

impl PoolKey {
    fn from_remote(remote: &RemoteInfo) -> Self {
        let mut hasher = Sha256::new();
        if let Some(ref pw) = remote.password {
            hasher.update(pw.as_bytes());
        }
        Self {
            ip: remote.ip.trim().to_string(),
            user: remote.user.trim().to_string(),
            key_path: remote
                .private_key_path
                .clone()
                .unwrap_or_default()
                .trim()
                .to_string(),
            password_hash: format!("{:x}", hasher.finalize()),
        }
    }
}

struct PooledEntry {
    session: Session,
    last_used: Instant,
}

static SSH_POOL: OnceLock<Mutex<HashMap<PoolKey, PooledEntry>>> = OnceLock::new();

fn pool() -> &'static Mutex<HashMap<PoolKey, PooledEntry>> {
    SSH_POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn evict_session(remote: &RemoteInfo) {
    let key = PoolKey::from_remote(remote);
    if let Ok(mut guard) = pool().lock() {
        guard.remove(&key);
    }
}

fn is_session_alive(sess: &Session) -> bool {
    let Ok(mut ch) = sess.channel_session() else {
        return false;
    };
    if ch.exec("true").is_err() {
        return false;
    }
    let _ = ch.wait_close();
    ch.exit_status().unwrap_or(1) == 0
}

/// Runs a closure with a pooled, authenticated SSH2 session, automatically reconnecting
/// once if the cached TCP connection went stale.
pub fn with_pooled_session<T, F>(remote: &RemoteInfo, mut f: F) -> Result<T, String>
where
    F: FnMut(&Session) -> Result<T, String>,
{
    let key = PoolKey::from_remote(remote);
    let mut cached: Option<Session> = {
        let mut guard = pool().lock().map_err(|_| "SSH pool lock poisoned".to_string())?;
        if let Some(entry) = guard.remove(&key) {
            if entry.last_used.elapsed() < KEEPALIVE_PROBE_AFTER || is_session_alive(&entry.session) {
                Some(entry.session)
            } else {
                None
            }
        } else {
            None
        }
    };

    if let Some(sess) = cached.take() {
        match f(&sess) {
            Ok(value) => {
                if let Ok(mut guard) = pool().lock() {
                    guard.insert(
                        key,
                        PooledEntry {
                            session: sess,
                            last_used: Instant::now(),
                        },
                    );
                }
                return Ok(value);
            }
            Err(_) => {
                // Fall through and reconnect once cleanly if transport dropped.
                if is_session_alive(&sess) {
                    // Session is healthy; the command itself returned an error — return it directly!
                    let err = f(&sess).err().unwrap_or_else(|| "Remote SSH command failed".to_string());
                    if let Ok(mut guard) = pool().lock() {
                        guard.insert(
                            key,
                            PooledEntry {
                                session: sess,
                                last_used: Instant::now(),
                            },
                        );
                    }
                    return Err(err);
                }
            }
        }
    }

    let fresh = connect_ssh(remote)?;
    let result = f(&fresh);
    if is_session_alive(&fresh) {
        if let Ok(mut guard) = pool().lock() {
            guard.insert(
                key,
                PooledEntry {
                    session: fresh,
                    last_used: Instant::now(),
                },
            );
        }
    }
    result
}

pub fn exec_pooled(remote: &RemoteInfo, cmd: &str) -> Result<String, String> {
    let wrapped = format!("{}{}", REMOTE_FAST_PATH, cmd);
    with_pooled_session(remote, |sess| {
        let mut channel = sess.channel_session().map_err(|e| e.to_string())?;
        channel.exec(&wrapped).map_err(|e| e.to_string())?;
        let mut stdout = String::new();
        channel.read_to_string(&mut stdout).map_err(|e| e.to_string())?;
        let mut stderr = String::new();
        channel
            .stderr()
            .read_to_string(&mut stderr)
            .map_err(|e| e.to_string())?;
        let _ = channel.wait_close();

        if channel.exit_status().unwrap_or(0) != 0 {
            let msg = if !stderr.trim().is_empty() {
                stderr
            } else if !stdout.trim().is_empty() {
                stdout
            } else {
                format!("Remote command exited with status {}", channel.exit_status().unwrap_or(-1))
            };
            return Err(msg);
        }
        Ok(stdout)
    })
}

pub fn exec_pooled_streaming(
    remote: &RemoteInfo,
    cmd: &str,
    on_line: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let wrapped = format!("{}{}", REMOTE_FAST_PATH, cmd);
    with_pooled_session(remote, |sess| {
        let mut channel = sess.channel_session().map_err(|e| e.to_string())?;
        // Merge stderr into stdout via shell redirection so one streaming reader delivers ordered lines.
        let merged_cmd = format!("{{ {} ; }} 2>&1", wrapped);
        channel.exec(&merged_cmd).map_err(|e| e.to_string())?;

        let mut combined = String::new();
        {
            let mut reader = BufReader::new(&mut channel);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                        on_line(trimmed);
                        combined.push_str(trimmed);
                        combined.push('\n');
                    }
                    Err(e) => return Err(format!("SSH stream read failed: {}", e)),
                }
            }
        }

        let _ = channel.wait_close();
        if channel.exit_status().unwrap_or(0) != 0 {
            return Err(combined);
        }
        Ok(combined)
    })
}

pub fn sftp_read_file(remote: &RemoteInfo, path: &str) -> Result<String, String> {
    with_pooled_session(remote, |sess| {
        let sftp = sess.sftp().map_err(|e| format!("SFTP open failed: {}", e))?;
        let mut file = sftp
            .open(Path::new(path))
            .map_err(|e| format!("Failed to read remote file {}: {}", path, e))?;
        let mut content = String::new();
        file.read_to_string(&mut content)
            .map_err(|e| format!("Failed reading {}: {}", path, e))?;
        Ok(content)
    })
}

pub fn sftp_write_file(
    remote: &RemoteInfo,
    path: &str,
    content: &str,
    private_mode: bool,
) -> Result<(), String> {
    with_pooled_session(remote, |sess| {
        let sftp = sess.sftp().map_err(|e| format!("SFTP open failed: {}", e))?;
        let target = Path::new(path);
        let mut file = sftp
            .create(target)
            .map_err(|e| format!("Failed to create remote file {}: {}", path, e))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("Failed writing {}: {}", path, e))?;
        drop(file);
        if private_mode {
            let mut stat = sftp.stat(target).unwrap_or(ssh2::FileStat {
                size: None,
                uid: None,
                gid: None,
                perm: Some(0o600),
                atime: None,
                mtime: None,
            });
            stat.perm = Some(0o600);
            let _ = sftp.setstat(target, stat);
        }
        Ok(())
    })
}

pub fn sftp_file_exists(remote: &RemoteInfo, path: &str) -> bool {
    with_pooled_session(remote, |sess| {
        let sftp = sess.sftp().map_err(|e| e.to_string())?;
        Ok(sftp.stat(Path::new(path)).is_ok())
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_key_distinguishes_credentials_without_storing_plaintext_password() {
        let r1 = RemoteInfo {
            ip: "10.0.0.1".into(),
            user: "ubuntu".into(),
            password: Some("secret-a".into()),
            private_key_path: None,
        };
        let r2 = RemoteInfo {
            ip: "10.0.0.1".into(),
            user: "ubuntu".into(),
            password: Some("secret-b".into()),
            private_key_path: None,
        };
        let k1 = PoolKey::from_remote(&r1);
        let k2 = PoolKey::from_remote(&r2);
        assert_ne!(k1, k2);
        assert!(!k1.password_hash.contains("secret-a"));
    }
}
