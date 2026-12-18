use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const BUNDLED_MANIFEST_JSON: &str = include_str!("../../../src/presets/model-manifest.json");
pub const DEFAULT_MODELS_DEV_URL: &str = "https://models.dev/api.json";
pub const FALLBACK_OPENROUTER_MODELS_URL: &str = "https://openrouter.ai/api/v1/models";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifestOption {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifest {
    pub schema_version: u32,
    pub updated_at: String,
    pub default_models: HashMap<String, String>,
    #[serde(default)]
    pub platform_providers: HashMap<String, Vec<String>>,
    pub providers: HashMap<String, Vec<ModelManifestOption>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifestResponse {
    pub manifest: ModelManifest,
    pub source: String, // "bundled" | "cached" | "remote"
    pub refreshed: bool,
    pub remote_url: String,
}

fn cache_file_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("clawnetes").join("model-manifest.cache.json"))
}

pub fn bundled_manifest() -> Result<ModelManifest, String> {
    serde_json::from_str::<ModelManifest>(BUNDLED_MANIFEST_JSON)
        .map_err(|e| format!("Invalid bundled model-manifest.json: {}", e))
}

pub fn validate_manifest(manifest: &ModelManifest) -> Result<(), String> {
    if manifest.schema_version == 0 {
        return Err("Manifest schemaVersion must be >= 1".to_string());
    }
    if manifest.updated_at.trim().is_empty() {
        return Err("Manifest updatedAt must not be empty".to_string());
    }
    if manifest.providers.is_empty() {
        return Err("Manifest providers map must not be empty".to_string());
    }
    Ok(())
}

/// Strictly compares ISO-8601 UTC timestamps (`YYYY-MM-DDTHH:MM:SSZ` lexical order).
pub fn is_newer_timestamp(candidate: &str, baseline: &str) -> bool {
    candidate.trim() > baseline.trim()
}

pub fn select_best_manifest(
    bundled: ModelManifest,
    cached: Option<ModelManifest>,
) -> (ModelManifest, &'static str) {
    if let Some(c) = cached {
        if validate_manifest(&c).is_ok() && is_newer_timestamp(&c.updated_at, &bundled.updated_at) {
            return (c, "cached");
        }
    }
    (bundled, "bundled")
}

pub fn resolve_remote_manifest_url(override_url: Option<&str>) -> String {
    if let Some(url) = override_url.map(str::trim).filter(|u| !u.is_empty()) {
        return url.to_string();
    }
    if let Ok(env_url) = std::env::var("CLAWNETES_MODEL_MANIFEST_URL") {
        if !env_url.trim().is_empty() {
            return env_url.trim().to_string();
        }
    }
    DEFAULT_MODELS_DEV_URL.to_string()
}

/// Howard Hinnant's civil-from-days algorithm: formats current UTC time as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, m, d, hour, minute, second
    )
}

fn format_ctx(ctx: u64) -> Option<String> {
    if ctx == 0 {
        return None;
    }
    if ctx >= 1_000_000 {
        let m = (ctx as f64) / 1_000_000.0;
        if (m - m.round()).abs() < 0.06 {
            Some(format!("{}M ctx", m.round() as u64))
        } else {
            Some(format!("{:.1}M ctx", m))
        }
    } else if ctx >= 1_000 {
        Some(format!("{}k ctx", ctx / 1_000))
    } else {
        Some(format!("{} ctx", ctx))
    }
}

fn is_non_chat_model_id(id_lower: &str) -> bool {
    const BLOCKED_SUBSTRINGS: &[&str] = &[
        "embedding",
        "-tts",
        "tts-",
        "lyria",
        "-image",
        "gpt-image",
        "dall-e",
        "whisper",
        "moderation",
        "realtime",
        "live-translate",
        "audio-preview",
        "nano-banana",
        "imagine-video",
        "imagine-image",
        "deep-research",
        ":batch",
        ":tee",
    ];
    BLOCKED_SUBSTRINGS.iter().any(|needle| id_lower.contains(needle))
}

fn is_specialized_variant(id_lower: &str) -> bool {
    id_lower.contains("-healthcare")
        || id_lower.contains("-legal")
        || id_lower.contains("customtools")
        || id_lower.ends_with("-live-preview")
}

fn build_description(
    release_date: &str,
    ctx: u64,
    reasoning: bool,
    tool_call: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if release_date.len() >= 7 {
        parts.push(release_date[..7].to_string());
    }
    if let Some(c) = format_ctx(ctx) {
        parts.push(c);
    }
    if reasoning {
        parts.push("reasoning".to_string());
    }
    if tool_call {
        parts.push("tools".to_string());
    }
    parts.join(" · ")
}

fn pick_default_model(provider: &str, options: &[ModelManifestOption], fallback: Option<&String>) -> Option<String> {
    if provider == "openrouter" {
        for preferred in [
            "openrouter/anthropic/claude-sonnet-5.5",
            "openrouter/anthropic/claude-opus-5.5",
            "openrouter/openai/gpt-6.3-astra",
            "openrouter/google/gemini-4-neon",
        ] {
            if options.iter().any(|o| o.value == preferred) {
                return Some(preferred.to_string());
            }
        }
    }
    if provider == "anthropic" {
        for preferred in [
            "anthropic/claude-sonnet-5-5",
            "anthropic/claude-opus-5-5",
            "anthropic/claude-fable-5-2",
        ] {
            if options.iter().any(|o| o.value == preferred) {
                return Some(preferred.to_string());
            }
        }
    }
    options
        .first()
        .map(|o| o.value.clone())
        .or_else(|| fallback.cloned())
}

/// Parses `https://models.dev/api.json` into a normalized, newest-first Clawnetes `ModelManifest`.
pub fn parse_models_dev_catalog(
    raw: &Value,
    baseline: &ModelManifest,
    updated_at: String,
) -> Result<ModelManifest, String> {
    let root = raw
        .as_object()
        .ok_or_else(|| "models.dev payload is not a JSON object".to_string())?;

    let mut providers = baseline.providers.clone();
    let mut default_models = baseline.default_models.clone();

    let supported_cloud = ["anthropic", "openai", "google", "xai", "openrouter"];
    let mut updated_any = false;

    for provider_key in supported_cloud {
        let Some(models_obj) = root
            .get(provider_key)
            .and_then(|p| p.get("models"))
            .and_then(|m| m.as_object())
        else {
            continue;
        };

        let mut active_rows: Vec<(bool, String, String, ModelManifestOption)> = Vec::new();
        let mut deprecated_rows: Vec<(bool, String, String, ModelManifestOption)> = Vec::new();

        for (raw_id, entry) in models_obj {
            let id = entry
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(raw_id.as_str())
                .trim();
            if id.is_empty() {
                continue;
            }
            let id_lower = id.to_ascii_lowercase();
            if is_non_chat_model_id(&id_lower) {
                continue;
            }

            // Require text output when modalities are specified.
            if let Some(outputs) = entry
                .get("modalities")
                .and_then(|m| m.get("output"))
                .and_then(Value::as_array)
            {
                let has_text = outputs.iter().any(|v| v.as_str() == Some("text"));
                if !has_text {
                    continue;
                }
            }

            let status = entry.get("status").and_then(Value::as_str).unwrap_or("");
            let is_deprecated = status.eq_ignore_ascii_case("deprecated");

            let label = entry
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_string();

            let release_date = entry
                .get("release_date")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();

            let ctx = entry
                .get("limit")
                .and_then(|l| l.get("context"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let reasoning = entry.get("reasoning").and_then(Value::as_bool).unwrap_or(false);
            let tool_call = entry.get("tool_call").and_then(Value::as_bool).unwrap_or(false);

            let value = format!("{}/{}", provider_key, id);
            let description = build_description(&release_date, ctx, reasoning, tool_call);
            let specialized = is_specialized_variant(&id_lower);

            let row = (
                specialized,
                release_date,
                id.to_string(),
                ModelManifestOption {
                    value,
                    label,
                    description,
                },
            );

            if is_deprecated {
                deprecated_rows.push(row);
            } else {
                active_rows.push(row);
            }
        }

        // Sort: general-purpose models before specialized variants, then newest release_date first.
        let sort_rows = |rows: &mut Vec<(bool, String, String, ModelManifestOption)>| {
            rows.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.cmp(&a.2))
            });
        };
        sort_rows(&mut active_rows);

        let mut final_list: Vec<ModelManifestOption> =
            active_rows.into_iter().map(|r| r.3).collect();

        // Only backfill deprecated models if active list is very sparse.
        if final_list.len() < 4 && !deprecated_rows.is_empty() {
            sort_rows(&mut deprecated_rows);
            let mut seen: HashSet<String> = final_list.iter().map(|o| o.value.clone()).collect();
            for (_, _, _, opt) in deprecated_rows {
                if seen.insert(opt.value.clone()) {
                    final_list.push(opt);
                }
            }
        }

        if provider_key == "openrouter" && final_list.len() > 200 {
            final_list.truncate(200);
        }

        if !final_list.is_empty() {
            if let Some(def) = pick_default_model(provider_key, &final_list, default_models.get(provider_key)) {
                default_models.insert(provider_key.to_string(), def);
            }
            providers.insert(provider_key.to_string(), final_list);
            updated_any = true;
        }
    }

    if !updated_any {
        return Err("models.dev catalog contained no recognized providers".to_string());
    }

    Ok(ModelManifest {
        schema_version: baseline.schema_version.max(1),
        updated_at,
        default_models,
        platform_providers: baseline.platform_providers.clone(),
        providers,
    })
}

/// Fallback parser for `https://openrouter.ai/api/v1/models` when models.dev is unreachable.
pub fn parse_openrouter_catalog(
    raw: &Value,
    baseline: &ModelManifest,
    updated_at: String,
) -> Result<ModelManifest, String> {
    let data = raw
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "OpenRouter payload missing `data` array".to_string())?;

    let mut by_provider: HashMap<&str, Vec<(i64, String, ModelManifestOption)>> = HashMap::new();

    for entry in data {
        let Some(id) = entry.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let id_lower = id.to_ascii_lowercase();
        if is_non_chat_model_id(&id_lower) {
            continue;
        }
        let created = entry.get("created").and_then(Value::as_i64).unwrap_or(0);
        let ctx = entry
            .get("context_length")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let raw_name = entry.get("name").and_then(Value::as_str).unwrap_or(id).trim();
        let clean_name = raw_name
            .split_once(": ")
            .map(|(_, rest)| rest.trim())
            .unwrap_or(raw_name)
            .to_string();
        let desc = format_ctx(ctx).unwrap_or_default();

        // Add to OpenRouter list
        by_provider.entry("openrouter").or_default().push((
            created,
            id.to_string(),
            ModelManifestOption {
                value: format!("openrouter/{}", id),
                label: clean_name.clone(),
                description: desc.clone(),
            },
        ));

        // Also map native vendor prefixes when there is no `:variant` suffix.
        if !id.contains(':') {
            if let Some((prefix, bare)) = id.split_once('/') {
                let target_provider = match prefix {
                    "anthropic" => Some("anthropic"),
                    "openai" => Some("openai"),
                    "google" => Some("google"),
                    "x-ai" => Some("xai"),
                    _ => None,
                };
                if let Some(prov) = target_provider {
                    // OpenRouter uses dots in Claude IDs (claude-sonnet-5.5), Anthropic uses dashes.
                    let native_id = if prov == "anthropic" {
                        bare.replace('.', "-")
                    } else {
                        bare.to_string()
                    };
                    by_provider.entry(prov).or_default().push((
                        created,
                        native_id.clone(),
                        ModelManifestOption {
                            value: format!("{}/{}", prov, native_id),
                            label: clean_name,
                            description: desc,
                        },
                    ));
                }
            }
        }
    }

    let mut providers = baseline.providers.clone();
    let mut default_models = baseline.default_models.clone();
    let mut updated_any = false;

    for (prov, mut rows) in by_provider {
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let mut seen = HashSet::new();
        let mut opts = Vec::new();
        for (_, _, opt) in rows {
            if seen.insert(opt.value.clone()) {
                opts.push(opt);
            }
        }
        if prov == "openrouter" && opts.len() > 200 {
            opts.truncate(200);
        }
        if !opts.is_empty() {
            if let Some(def) = pick_default_model(prov, &opts, default_models.get(prov)) {
                default_models.insert(prov.to_string(), def);
            }
            providers.insert(prov.to_string(), opts);
            updated_any = true;
        }
    }

    if !updated_any {
        return Err("OpenRouter catalog contained no usable models".to_string());
    }

    Ok(ModelManifest {
        schema_version: baseline.schema_version.max(1),
        updated_at,
        default_models,
        platform_providers: baseline.platform_providers.clone(),
        providers,
    })
}

fn fetch_and_parse_url(
    client: &reqwest::blocking::Client,
    url: &str,
    baseline: &ModelManifest,
) -> Result<ModelManifest, String> {
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("Failed to fetch model catalog from {}: {}", url, e))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Model catalog server returned HTTP {} for {}",
            resp.status(),
            url
        ));
    }

    let raw: Value = resp
        .json()
        .map_err(|e| format!("Failed to parse JSON from {}: {}", url, e))?;

    // 1. Direct Clawnetes ModelManifest schema
    if raw.get("schemaVersion").is_some() && raw.get("providers").is_some() {
        let parsed: ModelManifest = serde_json::from_value(raw)
            .map_err(|e| format!("Invalid ModelManifest JSON from {}: {}", url, e))?;
        validate_manifest(&parsed)?;
        return Ok(parsed);
    }

    let now = utc_now_iso8601();

    // 2. OpenRouter `/api/v1/models` schema (`{ data: [...] }`)
    if raw.get("data").and_then(Value::as_array).is_some() {
        return parse_openrouter_catalog(&raw, baseline, now);
    }

    // 3. models.dev `/api.json` schema (`{ google: { models: {...} }, ... }`)
    parse_models_dev_catalog(&raw, baseline, now)
}

fn persist_cache(manifest: &ModelManifest) {
    if let Some(path) = cache_file_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(serialized) = serde_json::to_string_pretty(manifest) {
            let _ = fs::write(path, serialized);
        }
    }
}

pub fn get_local_manifest() -> Result<ModelManifestResponse, String> {
    let bundled = bundled_manifest()?;
    let cached = cache_file_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|raw| serde_json::from_str::<ModelManifest>(&raw).ok());
    let (manifest, source) = select_best_manifest(bundled, cached);
    Ok(ModelManifestResponse {
        manifest,
        source: source.to_string(),
        refreshed: false,
        remote_url: resolve_remote_manifest_url(None),
    })
}

pub fn refresh_remote_manifest(
    override_url: Option<&str>,
) -> Result<ModelManifestResponse, String> {
    let current = get_local_manifest()?;
    let bundled = bundled_manifest()?;

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("Clawnetes/2.0")
        .build()
        .map_err(|e| format!("Failed to construct HTTP client: {}", e))?;

    let explicit_override = override_url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(String::from)
        .or_else(|| {
            std::env::var("CLAWNETES_MODEL_MANIFEST_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let candidate_urls: Vec<String> = if let Some(custom) = explicit_override {
        vec![custom]
    } else {
        vec![
            DEFAULT_MODELS_DEV_URL.to_string(),
            FALLBACK_OPENROUTER_MODELS_URL.to_string(),
        ]
    };

    let mut last_err = String::new();
    for url in &candidate_urls {
        match fetch_and_parse_url(&client, url, &bundled) {
            Ok(remote_manifest) => {
                // Respect strict updatedAt precedence for custom static manifests, while
                // live catalog refreshes always carry `utc_now_iso8601()` (>= baseline).
                let is_live_catalog =
                    url == DEFAULT_MODELS_DEV_URL || url == FALLBACK_OPENROUTER_MODELS_URL;
                if is_live_catalog
                    || is_newer_timestamp(&remote_manifest.updated_at, &current.manifest.updated_at)
                {
                    persist_cache(&remote_manifest);
                    return Ok(ModelManifestResponse {
                        manifest: remote_manifest,
                        source: "remote".to_string(),
                        refreshed: true,
                        remote_url: url.clone(),
                    });
                } else {
                    return Ok(ModelManifestResponse {
                        manifest: current.manifest,
                        source: current.source,
                        refreshed: false,
                        remote_url: url.clone(),
                    });
                }
            }
            Err(e) => {
                last_err = e;
            }
        }
    }

    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bundled_manifest_loads_and_validates() {
        let m = bundled_manifest().expect("bundled manifest must parse");
        validate_manifest(&m).expect("bundled manifest must validate");
        assert!(m.providers.contains_key("anthropic"));
        assert!(m.providers.contains_key("openai"));
        assert!(m.providers.contains_key("google"));
        assert!(m.platform_providers.contains_key("nod"));
    }

    #[test]
    fn select_best_manifest_uses_strict_updated_at_precedence() {
        let bundled = bundled_manifest().unwrap();
        let mut older = bundled.clone();
        older.updated_at = "2025-01-01T00:00:00Z".to_string();
        let (picked, src) = select_best_manifest(bundled.clone(), Some(older));
        assert_eq!(src, "bundled");
        assert_eq!(picked.updated_at, bundled.updated_at);

        let mut newer = bundled.clone();
        newer.updated_at = "2027-06-01T00:00:00Z".to_string();
        let (picked2, src2) = select_best_manifest(bundled, Some(newer.clone()));
        assert_eq!(src2, "cached");
        assert_eq!(picked2.updated_at, "2027-06-01T00:00:00Z");
    }

    #[test]
    fn parses_models_dev_catalog_newest_first_and_filters_non_chat() {
        let baseline = bundled_manifest().unwrap();
        let sample = json!({
            "google": {
                "models": {
                    "gemini-4-neon": {
                        "id": "gemini-4-neon",
                        "name": "Gemini 4 Neon",
                        "release_date": "2026-11-18",
                        "reasoning": true,
                        "tool_call": true,
                        "modalities": { "input": ["text"], "output": ["text"] },
                        "limit": { "context": 1048576 }
                    },
                    "gemini-3.8-flash": {
                        "id": "gemini-3.8-flash",
                        "name": "Gemini 3.8 Flash",
                        "release_date": "2026-09-02",
                        "reasoning": true,
                        "tool_call": true,
                        "modalities": { "input": ["text"], "output": ["text"] },
                        "limit": { "context": 1048576 }
                    },
                    "gemini-embedding-2": {
                        "id": "gemini-embedding-2",
                        "name": "Gemini Embedding 2",
                        "release_date": "2026-04-22",
                        "modalities": { "input": ["text"], "output": ["text"] }
                    },
                    "gemini-2.5-pro": {
                        "id": "gemini-2.5-pro",
                        "name": "Gemini 2.5 Pro",
                        "release_date": "2025-06-17",
                        "status": "deprecated",
                        "modalities": { "input": ["text"], "output": ["text"] }
                    }
                }
            },
            "openai": {
                "models": {
                    "gpt-6.3-astra-healthcare": {
                        "id": "gpt-6.3-astra-healthcare",
                        "name": "GPT-6.3 Astra Healthcare",
                        "release_date": "2026-12-11",
                        "modalities": { "output": ["text"] }
                    },
                    "gpt-6.3-astra": {
                        "id": "gpt-6.3-astra",
                        "name": "GPT-6.3 Astra",
                        "release_date": "2026-12-11",
                        "reasoning": true,
                        "tool_call": true,
                        "modalities": { "output": ["text"] },
                        "limit": { "context": 1050000 }
                    }
                }
            }
        });

        let parsed =
            parse_models_dev_catalog(&sample, &baseline, "2026-12-18T14:30:00Z".into()).unwrap();
        let google = &parsed.providers["google"];
        assert_eq!(google[0].value, "google/gemini-4-neon");
        assert_eq!(google[1].value, "google/gemini-3.8-flash");
        assert!(!google.iter().any(|m| m.value.contains("embedding")));
        assert_eq!(
            parsed.default_models.get("google").map(String::as_str),
            Some("google/gemini-4-neon")
        );

        // General-purpose GPT-6.3 Astra must rank ahead of Healthcare variant
        let openai = &parsed.providers["openai"];
        assert_eq!(openai[0].value, "openai/gpt-6.3-astra");
        assert_eq!(openai[1].value, "openai/gpt-6.3-astra-healthcare");

        // Local providers from baseline remain preserved
        assert!(parsed.providers.contains_key("ollama"));
        assert!(parsed.providers.contains_key("lmstudio"));
    }

    #[test]
    fn utc_now_iso8601_formats_valid_timestamp() {
        let ts = utc_now_iso8601();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert!(ts.starts_with("202"));
    }

    #[test]
    #[ignore = "live network check against models.dev"]
    fn live_refresh_fetches_models_dev_catalog() {
        let res = refresh_remote_manifest(None).expect("live refresh must succeed");
        assert!(res.refreshed);
        assert_eq!(res.source, "remote");
        let google = res.manifest.providers.get("google").expect("google provider");
        let anthropic = res.manifest.providers.get("anthropic").expect("anthropic provider");
        let openai = res.manifest.providers.get("openai").expect("openai provider");
        assert!(google.len() >= 10, "expected >=10 google models, got {}", google.len());
        assert!(anthropic.len() >= 8, "expected >=8 anthropic models, got {}", anthropic.len());
        assert!(openai.len() >= 15, "expected >=15 openai models, got {}", openai.len());
        eprintln!(
            "LIVE REFRESH OK from {}: google[0]={:?}, anthropic[0]={:?}, openai[0]={:?}",
            res.remote_url,
            google[0].label,
            anthropic[0].label,
            openai[0].label
        );
    }
}
