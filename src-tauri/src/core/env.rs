use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{OnceLock, RwLock};
use std::thread;

#[derive(Clone, Debug)]
pub struct LocalEnvSnapshot {
    pub path: String,
    pub docker_host: Option<String>,
    pub home_dir: String,
}

static LOCAL_ENV_CACHE: OnceLock<RwLock<Option<LocalEnvSnapshot>>> = OnceLock::new();

fn cache_lock() -> &'static RwLock<Option<LocalEnvSnapshot>> {
    LOCAL_ENV_CACHE.get_or_init(|| RwLock::new(None))
}

pub fn invalidate_local_env_cache() {
    if let Ok(mut guard) = cache_lock().write() {
        *guard = None;
    }
}

pub fn get_local_env() -> LocalEnvSnapshot {
    if let Ok(guard) = cache_lock().read() {
        if let Some(ref snap) = *guard {
            return snap.clone();
        }
    }
    let snap = compute_local_env();
    if let Ok(mut guard) = cache_lock().write() {
        *guard = Some(snap.clone());
    }
    snap
}

fn parse_nvm_version_tuple(name: &str) -> Option<(u64, u64, u64)> {
    let trimmed = name.trim().trim_start_matches('v');
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_supported_openclaw_node(major: u64, minor: u64, _patch: u64) -> bool {
    (major == 24 && minor >= 16) || (major == 26 && minor >= 1) || major > 26
}

fn discover_nvm_node_bins(home: &Path) -> Vec<PathBuf> {
    let nvm_root = home.join(".nvm").join("versions").join("node");
    let Ok(entries) = fs::read_dir(nvm_root) else {
        return Vec::new();
    };
    let mut parsed: Vec<((bool, u64, u64, u64), PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let (maj, min, pat) = parse_nvm_version_tuple(&name)?;
            let bin_dir = entry.path().join("bin");
            if bin_dir.is_dir() {
                let supported = is_supported_openclaw_node(maj, min, pat);
                Some(((supported, maj, min, pat), bin_dir))
            } else {
                None
            }
        })
        .collect();

    // Prefer OpenClaw-supported Node 24.16+/26.1+ first, then highest semver.
    parsed.sort_by(|a, b| b.0.cmp(&a.0));
    parsed.into_iter().map(|(_, path)| path).collect()
}

fn is_unix_socket(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        fs::metadata(path)
            .map(|m| m.file_type().is_socket())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

fn resolve_docker_host(home: &Path) -> Option<String> {
    if let Ok(existing) = std::env::var("DOCKER_HOST") {
        if !existing.trim().is_empty() {
            return Some(existing);
        }
    }

    // Check active docker context hint in ~/.docker/config.json first.
    let config_path = home.join(".docker").join("config.json");
    let current_ctx = fs::read_to_string(&config_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            v.get("currentContext")
                .and_then(|c| c.as_str())
                .map(ToString::to_string)
        })
        .unwrap_or_default();

    let mut candidates: Vec<PathBuf> = Vec::new();
    if current_ctx.eq_ignore_ascii_case("colima") {
        candidates.push(home.join(".colima/default/docker.sock"));
        candidates.push(home.join(".colima/docker.sock"));
    } else if current_ctx.eq_ignore_ascii_case("orbstack") {
        candidates.push(home.join(".orbstack/run/docker.sock"));
    } else if current_ctx.contains("desktop") {
        candidates.push(home.join(".docker/run/docker.sock"));
    }

    candidates.extend([
        home.join(".colima/default/docker.sock"),
        home.join(".colima/docker.sock"),
        home.join(".orbstack/run/docker.sock"),
        home.join(".docker/run/docker.sock"),
        home.join(".rd/docker.sock"),
        PathBuf::from("/var/run/docker.sock"),
    ]);

    for sock in candidates {
        if is_unix_socket(&sock) {
            return Some(format!("unix://{}", sock.to_string_lossy()));
        }
    }
    None
}

/// Repairs missing or dangling `~/.docker/cli-plugins/{docker-compose,docker-buildx}`
/// symlinks in pure Rust (<1ms) when Homebrew or standard system binaries exist.
pub fn heal_local_docker_cli_plugins(home: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let plugins_dir = home.join(".docker").join("cli-plugins");

        let plugin_candidates: [(&str, &[&str]); 2] = [
            (
                "docker-compose",
                &[
                    "/opt/homebrew/lib/docker/cli-plugins/docker-compose",
                    "/opt/homebrew/bin/docker-compose",
                    "/usr/local/lib/docker/cli-plugins/docker-compose",
                    "/usr/local/bin/docker-compose",
                    "/usr/libexec/docker/cli-plugins/docker-compose",
                ],
            ),
            (
                "docker-buildx",
                &[
                    "/opt/homebrew/lib/docker/cli-plugins/docker-buildx",
                    "/opt/homebrew/bin/docker-buildx",
                    "/usr/local/lib/docker/cli-plugins/docker-buildx",
                    "/usr/local/bin/docker-buildx",
                    "/usr/libexec/docker/cli-plugins/docker-buildx",
                ],
            ),
        ];

        for (name, candidates) in plugin_candidates {
            let target_link = plugins_dir.join(name);
            // `exists()` follows symlinks, so it returns `false` for both missing AND dangling symlinks!
            if target_link.exists() {
                continue;
            }
            if let Some(src) = candidates.iter().map(Path::new).find(|p| p.exists()) {
                let _ = fs::create_dir_all(&plugins_dir);
                if target_link.symlink_metadata().is_ok() {
                    let _ = fs::remove_file(&target_link);
                }
                let _ = symlink(src, &target_link);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = home;
    }
}

fn compute_local_env() -> LocalEnvSnapshot {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    let home_str = home.to_string_lossy().to_string();

    heal_local_docker_cli_plugins(&home);
    let docker_host = resolve_docker_host(&home);

    let mut path_parts: Vec<String> = Vec::new();
    // Prioritize OpenClaw-compatible Node 24+/26+ (Homebrew node@24 and nvm versions)
    // AHEAD of /opt/homebrew/bin so broken or unsupported system Node formulas cannot shadow nvm.
    let priority_node_dirs = [
        "/opt/homebrew/opt/node@24/bin".to_string(),
        "/usr/local/opt/node@24/bin".to_string(),
    ];
    for dir in priority_node_dirs {
        if Path::new(&dir).is_dir() && !path_parts.contains(&dir) {
            path_parts.push(dir);
        }
    }
    for nvm_bin in discover_nvm_node_bins(&home) {
        let s = nvm_bin.to_string_lossy().to_string();
        if !path_parts.contains(&s) {
            path_parts.push(s);
        }
    }
    let static_dirs = [
        format!("{}/.npm-global/bin", home_str),
        format!("{}/.local/bin", home_str),
        format!("{}/.cargo/bin", home_str),
        "/opt/homebrew/bin".to_string(),
        "/opt/homebrew/sbin".to_string(),
        "/usr/local/bin".to_string(),
        format!("{}/.orbstack/bin", home_str),
    ];

    for dir in static_dirs {
        if Path::new(&dir).is_dir() && !path_parts.contains(&dir) {
            path_parts.push(dir);
        }
    }
    if let Ok(existing) = std::env::var("PATH") {
        for part in existing.split(':') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !path_parts.iter().any(|p| p == trimmed) {
                path_parts.push(trimmed.to_string());
            }
        }
    }

    LocalEnvSnapshot {
        path: path_parts.join(":"),
        docker_host,
        home_dir: home_str,
    }
}

/// Fast non-login shell execution using cached PATH and Docker socket (~4ms vs ~500ms zsh -l).
pub fn fast_local_exec(cmd: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        return crate::system::shell_command(cmd);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let env = get_local_env();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", cmd]);
        command.env("PATH", &env.path);
        command.env("HOME", &env.home_dir);
        if let Some(ref dh) = env.docker_host {
            command.env("DOCKER_HOST", dh);
        }
        let output = command
            .output()
            .map_err(|e| format!("Failed to spawn command: {}", e))?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if output.status.success() {
            Ok(stdout)
        } else if !stderr.trim().is_empty() {
            Err(stderr)
        } else if !stdout.trim().is_empty() {
            Err(stdout)
        } else {
            Err(format!(
                "Command failed with exit code {}",
                output.status.code().unwrap_or(-1)
            ))
        }
    }
}

/// Streaming local execution emitting stdout & stderr lines in real time.
pub fn fast_local_exec_streaming(
    cmd: &str,
    on_line: &mut dyn FnMut(&str),
) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let out = crate::system::shell_command(cmd)?;
        for line in out.lines() {
            on_line(line);
        }
        return Ok(out);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let env = get_local_env();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", cmd]);
        command.env("PATH", &env.path);
        command.env("HOME", &env.home_dir);
        if let Some(ref dh) = env.docker_host {
            command.env("DOCKER_HOST", dh);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = command
            .spawn()
            .map_err(|e| format!("Failed to spawn command: {}", e))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = std::sync::mpsc::channel::<(bool, String)>();

        let tx_out = tx.clone();
        let out_handle = thread::spawn(move || {
            if let Some(reader) = stdout.map(BufReader::new) {
                for line in reader.lines().map_while(Result::ok) {
                    let _ = tx_out.send((false, line));
                }
            }
        });

        let err_handle = thread::spawn(move || {
            if let Some(reader) = stderr.map(BufReader::new) {
                for line in reader.lines().map_while(Result::ok) {
                    let _ = tx.send((true, line));
                }
            }
        });

        let mut combined_out = String::new();
        let mut combined_err = String::new();

        for (is_err, line) in rx {
            on_line(&line);
            if is_err {
                combined_err.push_str(&line);
                combined_err.push('\n');
            } else {
                combined_out.push_str(&line);
                combined_out.push('\n');
            }
        }

        let _ = out_handle.join();
        let _ = err_handle.join();
        let status = child
            .wait()
            .map_err(|e| format!("Failed waiting for command: {}", e))?;

        if status.success() {
            Ok(combined_out)
        } else if !combined_err.trim().is_empty() {
            Err(combined_err)
        } else if !combined_out.trim().is_empty() {
            Err(combined_out)
        } else {
            Err(format!(
                "Command failed with exit code {}",
                status.code().unwrap_or(-1)
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_local_exec_runs_and_caches_env() {
        let out = fast_local_exec("echo clawnetes-v2-fast").expect("echo should succeed");
        assert_eq!(out.trim(), "clawnetes-v2-fast");

        let env = get_local_env();
        assert!(!env.path.is_empty());
        assert!(!env.home_dir.is_empty());
    }

    #[test]
    fn fast_local_exec_streaming_emits_lines() {
        let mut lines = Vec::new();
        let out = fast_local_exec_streaming("printf 'line1\\nline2\\n'", &mut |line| {
            lines.push(line.to_string());
        })
        .expect("streaming should succeed");

        assert_eq!(lines, vec!["line1", "line2"]);
        assert!(out.contains("line1"));
    }

    #[test]
    fn openclaw_node_range_matches_engine_requirement() {
        assert!(!is_supported_openclaw_node(22, 22, 1));
        assert!(!is_supported_openclaw_node(24, 15, 0));
        assert!(is_supported_openclaw_node(24, 16, 0));
        assert!(!is_supported_openclaw_node(25, 0, 0));
        assert!(!is_supported_openclaw_node(26, 0, 0));
        assert!(is_supported_openclaw_node(26, 1, 0));
    }
}
