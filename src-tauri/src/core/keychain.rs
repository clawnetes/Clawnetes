use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::manifest::utc_now_iso8601;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedProviderKey {
    pub provider: String,
    pub api_key: String,
    pub masked: String,
    pub source: String,
    pub updated_at: String,
}

pub fn normalize_provider_key(provider: &str) -> String {
    match provider.trim().to_ascii_lowercase().as_str() {
        "gemini" | "google-gemini" | "google-vertex" => "google".to_string(),
        "openai-codex" => "openai".to_string(),
        "x-ai" => "xai".to_string(),
        other => other.to_string(),
    }
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{}••••{}", prefix, suffix)
}

fn is_usable_secret(key: &str) -> bool {
    let trimmed = key.trim();
    if trimmed.len() < 8 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !(lower.starts_with("your_")
        || lower.starts_with("your-")
        || lower.contains("placeholder")
        || lower == "changeme")
}

fn vault_file_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("clawnetes").join("provider-keys.json"))
}

fn read_vault_entries_from(path: &Path) -> Vec<SavedProviderKey> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<SavedProviderKey>>(&raw).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| is_usable_secret(&e.api_key))
        .map(|mut e| {
            e.provider = normalize_provider_key(&e.provider);
            e.masked = mask_api_key(&e.api_key);
            e
        })
        .collect()
}

fn write_vault_entries_to(path: &Path, entries: &[SavedProviderKey]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create Clawnetes config dir: {}", e))?;
    }
    let serialized = serde_json::to_string_pretty(entries)
        .map_err(|e| format!("Failed to serialize provider key vault: {}", e))?;
    fs::write(path, serialized).map_err(|e| format!("Failed to write provider key vault: {}", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn extract_dotenv_keys(path: &Path, source: &str) -> Vec<SavedProviderKey> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key_name = k.trim();
        let val = v.trim().trim_matches('"').trim_matches('\'').trim();
        if !is_usable_secret(val) {
            continue;
        }
        let provider = match key_name {
            "GEMINI_API_KEY" | "GOOGLE_API_KEY" => Some("google"),
            "ANTHROPIC_API_KEY" => Some("anthropic"),
            "OPENAI_API_KEY" => Some("openai"),
            "OPENROUTER_API_KEY" => Some("openrouter"),
            "XAI_API_KEY" => Some("xai"),
            _ => None,
        };
        if let Some(prov) = provider {
            out.push(SavedProviderKey {
                provider: prov.to_string(),
                api_key: val.to_string(),
                masked: mask_api_key(val),
                source: source.to_string(),
                updated_at: String::new(),
            });
        }
    }
    out
}

fn extract_openclaw_keys(home: &Path) -> Vec<SavedProviderKey> {
    let mut out = Vec::new();
    let oc_root = home.join(".openclaw");

    // 1. Scan ~/.openclaw/agents/*/agent/auth-profiles.json
    let agents_dir = oc_root.join("agents");
    if let Ok(entries) = fs::read_dir(&agents_dir) {
        for entry in entries.flatten() {
            let auth_path = entry.path().join("agent").join("auth-profiles.json");
            let Ok(raw) = fs::read_to_string(&auth_path) else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if let Some(profiles) = json.get("profiles").and_then(Value::as_object) {
                for (profile_key, prof) in profiles {
                    let prov_raw = prof
                        .get("provider")
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| profile_key.split(':').next().unwrap_or(""));
                    let prov = normalize_provider_key(prov_raw);
                    let secret = prof
                        .get("key")
                        .or_else(|| prof.get("token"))
                        .or_else(|| prof.get("apiKey"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !prov.is_empty() && is_usable_secret(secret) {
                        out.push(SavedProviderKey {
                            provider: prov,
                            api_key: secret.trim().to_string(),
                            masked: mask_api_key(secret),
                            source: "OpenClaw".to_string(),
                            updated_at: String::new(),
                        });
                    }
                }
            }
        }
    }

    // 2. Scan ~/.openclaw/openclaw.json `env` / `env.vars` and `models.providers.*.apiKey`
    if let Ok(raw) = fs::read_to_string(oc_root.join("openclaw.json")) {
        if let Ok(json) = serde_json::from_str::<Value>(&raw) {
            let env_maps = [
                json.get("env").and_then(|e| e.get("vars")).and_then(Value::as_object),
                json.get("env").and_then(Value::as_object),
            ];
            for env_map in env_maps.into_iter().flatten() {
                for (k, v) in env_map {
                    let Some(val) = v.as_str() else { continue };
                    if !is_usable_secret(val) {
                        continue;
                    }
                    let provider = match k.as_str() {
                        "GEMINI_API_KEY" | "GOOGLE_API_KEY" => Some("google"),
                        "ANTHROPIC_API_KEY" => Some("anthropic"),
                        "OPENAI_API_KEY" => Some("openai"),
                        "OPENROUTER_API_KEY" => Some("openrouter"),
                        "XAI_API_KEY" => Some("xai"),
                        _ => None,
                    };
                    if let Some(prov) = provider {
                        out.push(SavedProviderKey {
                            provider: prov.to_string(),
                            api_key: val.trim().to_string(),
                            masked: mask_api_key(val),
                            source: "OpenClaw".to_string(),
                            updated_at: String::new(),
                        });
                    }
                }
            }
            if let Some(providers) = json
                .get("models")
                .and_then(|m| m.get("providers"))
                .and_then(Value::as_object)
            {
                for (prov_name, cfg) in providers {
                    if let Some(secret) = cfg.get("apiKey").and_then(Value::as_str) {
                        if is_usable_secret(secret) {
                            out.push(SavedProviderKey {
                                provider: normalize_provider_key(prov_name),
                                api_key: secret.trim().to_string(),
                                masked: mask_api_key(secret),
                                source: "OpenClaw".to_string(),
                                updated_at: String::new(),
                            });
                        }
                    }
                }
            }
        }
    }

    out
}

pub fn discover_agent_keys_in_home(home: &Path) -> Vec<SavedProviderKey> {
    let mut discovered = Vec::new();
    discovered.extend(extract_openclaw_keys(home));
    discovered.extend(extract_dotenv_keys(
        &home.join(".nod/nod/deployment/self-host/.env"),
        "n8n Nod",
    ));
    discovered.extend(extract_dotenv_keys(
        &home.join(".hermes/.env"),
        "Hermes Agent",
    ));
    discovered
}

fn merge_and_dedup(vault: Vec<SavedProviderKey>, discovered: Vec<SavedProviderKey>) -> Vec<SavedProviderKey> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut merged = Vec::new();

    // Vault entries take priority (newest updated_at first)
    let mut sorted_vault = vault;
    sorted_vault.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

    for entry in sorted_vault.into_iter().chain(discovered.into_iter()) {
        let key = (entry.provider.clone(), entry.api_key.clone());
        if seen.insert(key) {
            merged.push(entry);
        }
    }
    merged
}

pub fn list_saved_provider_keys() -> Result<Vec<SavedProviderKey>, String> {
    let vault = vault_file_path()
        .map(|p| read_vault_entries_from(&p))
        .unwrap_or_default();
    let discovered = dirs::home_dir()
        .map(|h| discover_agent_keys_in_home(&h))
        .unwrap_or_default();
    Ok(merge_and_dedup(vault, discovered))
}

pub fn save_provider_key(
    provider: &str,
    api_key: &str,
    source: &str,
) -> Result<Vec<SavedProviderKey>, String> {
    let normalized = normalize_provider_key(provider);
    let secret = api_key.trim();
    if normalized.is_empty() || !is_usable_secret(secret) {
        return list_saved_provider_keys();
    }

    if let Some(path) = vault_file_path() {
        let mut existing = read_vault_entries_from(&path);
        existing.retain(|e| !(e.provider == normalized && e.api_key == secret));
        existing.insert(
            0,
            SavedProviderKey {
                provider: normalized,
                api_key: secret.to_string(),
                masked: mask_api_key(secret),
                source: if source.trim().is_empty() {
                    "Clawnetes".to_string()
                } else {
                    source.trim().to_string()
                },
                updated_at: utc_now_iso8601(),
            },
        );
        write_vault_entries_to(&path, &existing)?;
    }

    list_saved_provider_keys()
}

pub fn delete_saved_provider_key(provider: &str, api_key: &str) -> Result<Vec<SavedProviderKey>, String> {
    let normalized = normalize_provider_key(provider);
    if let Some(path) = vault_file_path() {
        let mut existing = read_vault_entries_from(&path);
        existing.retain(|e| !(e.provider == normalized && e.api_key == api_key.trim()));
        write_vault_entries_to(&path, &existing)?;
    }
    list_saved_provider_keys()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_api_keys_safely() {
        assert_eq!(mask_api_key("AIzaSyABC123456789xyz"), "AIza••••9xyz");
        assert_eq!(mask_api_key("short"), "••••••••");
    }

    #[test]
    fn discovers_keys_across_openclaw_nod_and_hermes_and_deduplicates() {
        let tmp = std::env::temp_dir().join(format!("clawnetes_keyvault_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(tmp.join(".nod/nod/deployment/self-host")).unwrap();
        fs::create_dir_all(tmp.join(".hermes")).unwrap();
        fs::create_dir_all(tmp.join(".openclaw/agents/main/agent")).unwrap();

        fs::write(
            tmp.join(".hermes/.env"),
            "GEMINI_API_KEY=AIzaSyTestSharedKey12345\n",
        )
        .unwrap();
        fs::write(
            tmp.join(".nod/nod/deployment/self-host/.env"),
            "GEMINI_API_KEY=AIzaSyTestSharedKey12345\nOPENAI_API_KEY=sk-proj-nodkey99999999\n",
        )
        .unwrap();
        fs::write(
            tmp.join(".openclaw/agents/main/agent/auth-profiles.json"),
            r#"{"profiles":{"anthropic:default":{"provider":"anthropic","key":"sk-ant-openclaw12345"}}}"#,
        )
        .unwrap();

        let discovered = discover_agent_keys_in_home(&tmp);
        let merged = merge_and_dedup(vec![], discovered);

        assert_eq!(merged.iter().filter(|k| k.provider == "google").count(), 1);
        assert!(merged.iter().any(|k| k.provider == "anthropic" && k.source == "OpenClaw"));
        assert!(merged.iter().any(|k| k.provider == "openai" && k.source == "n8n Nod"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
