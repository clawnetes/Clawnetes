use rand::Rng;
use tokio::time::{sleep, Duration};

use crate::config::{apply_agent_overrides, build_agent_session_init_command};
use crate::error::ClawError;
use crate::executor::{CommandExecutor, SshExecutor};
use crate::oauth::{
    apply_model_provider_auth, auth_provider_id_for_config, build_auth_profiles_doc,
    build_effective_models_catalog, collect_required_plugin_ids, default_provider_auth,
    get_provider_auth_map, merge_enabled_plugin_entries, normalize_auth_mode, resolve_profile_name,
};
use crate::ssh::get_env_prefix;
use crate::system::shell_single_quote;
use crate::types::AgentConfig;

fn random_token() -> String {
    rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

fn read_remote_json(executor: &impl CommandExecutor, openclaw_root: &str) -> serde_json::Value {
    executor
        .read_file(&format!("{}/openclaw.json", openclaw_root))
        .ok()
        .and_then(|contents| serde_json::from_str::<serde_json::Value>(&contents).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn write_markdown_file(
    executor: &impl CommandExecutor,
    path: &str,
    content: Option<&String>,
    fallback: impl FnOnce() -> String,
) -> Result<(), ClawError> {
    let value = content.cloned().unwrap_or_else(fallback);
    executor.write_file(path, &value)
}

fn normalize_openai_base_url(base_url: &str) -> String {
    if base_url.ends_with("/v1") {
        base_url.to_string()
    } else {
        format!("{}/v1", base_url.trim_end_matches('/'))
    }
}

fn persist_local_model_ref(model_ref: &str) -> String {
    if let Some(stripped) = model_ref.strip_prefix("local/") {
        format!("llamacpp/{}", stripped)
    } else {
        model_ref.to_string()
    }
}

fn local_catalog_model_id(model_ref: &str) -> String {
    model_ref
        .strip_prefix("local/")
        .or_else(|| model_ref.strip_prefix("llamacpp/"))
        .unwrap_or(model_ref)
        .to_string()
}

pub async fn setup_remote_openclaw(
    remote: &crate::types::RemoteInfo,
    config: AgentConfig,
) -> Result<String, ClawError> {
    let executor = SshExecutor::connect(remote)?;

    let os_type = executor.run("uname -s")?.trim().to_string();
    let is_root = executor.run("id -u")?.trim() == "0";
    let sudo_prefix = if is_root { "" } else { "sudo " };
    let nvm_prefix = get_env_prefix(&os_type);

    let node_supported = executor
        .run(&format!("{}node -v", nvm_prefix))
        .map(|output| crate::install::is_supported_openclaw_node_version(&output))
        .unwrap_or(false);

    if os_type == "Linux" && !node_supported {
        let install_curl = format!(
            "{}apt-get update && {}apt-get install -y curl",
            sudo_prefix, sudo_prefix
        );
        executor
            .run(&install_curl)
            .map_err(|e| ClawError::System(format!("Failed to install curl: {}", e)))?;

        let setup_cmd = if is_root {
            format!("curl -fsSL {} | bash -", crate::install::NODESOURCE_SETUP_24_URL)
        } else {
            format!(
                "curl -fsSL {} | sudo -E bash -",
                crate::install::NODESOURCE_SETUP_24_URL
            )
        };
        executor
            .run(&setup_cmd)
            .map_err(|e| ClawError::System(format!("Failed to setup NodeSource Node 24: {}", e)))?;

        let install_node = format!("{}apt-get install -y nodejs", sudo_prefix);
        executor
            .run(&install_node)
            .map_err(|e| ClawError::System(format!("Failed to install Node.js 24: {}", e)))?;
    } else if os_type == "Darwin" && !node_supported {
        if executor.run("command -v brew").is_err() {
            let install_brew = "NONINTERACTIVE=1 /bin/bash -c \"$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)\"";
            executor
                .run(install_brew)
                .map_err(|e| ClawError::System(format!("Failed to install Homebrew: {}", e)))?;

            let configure_shell = r#"
                (echo; echo 'eval "$(/opt/homebrew/bin/brew shellenv 2>/dev/null || /usr/local/bin/brew shellenv 2>/dev/null)"') >> $HOME/.zprofile
                (echo; echo 'eval "$(/opt/homebrew/bin/brew shellenv 2>/dev/null || /usr/local/bin/brew shellenv 2>/dev/null)"') >> $HOME/.bash_profile
             "#;
            let _ = executor.run(configure_shell);
        }

        let install_node = format!(
            "eval \"$(/opt/homebrew/bin/brew shellenv 2>/dev/null || /usr/local/bin/brew shellenv 2>/dev/null)\"; brew install node@{major} && brew link --overwrite --force node@{major}",
            major = crate::install::OPENCLAW_NODE_MAJOR_LINE
        );
        executor.run(&install_node).map_err(|e| {
            ClawError::System(format!("Failed to install Node.js 24 via Homebrew: {}", e))
        })?;
    }

    let check_claw_cmd = format!("{}openclaw --version", nvm_prefix);

    if executor.run(&check_claw_cmd).is_err() {
        let install_claw_cmd = if os_type == "Linux" {
            format!(
                "{}{}",
                nvm_prefix,
                crate::install::openclaw_npm_install_command(sudo_prefix)
            )
        } else {
            format!(
                "{}{}",
                nvm_prefix,
                crate::install::openclaw_npm_install_command("")
            )
        };
        executor
            .run(&install_claw_cmd)
            .map_err(|e| ClawError::System(format!("Failed to install OpenClaw: {}", e)))?;
    }

    executor.run(&check_claw_cmd)?;

    let remote_home = executor.home_dir()?;
    let openclaw_root = format!("{}/.openclaw", remote_home);
    let workspace = format!("{}/workspace", openclaw_root);
    let agents_dir = format!("{}/agents/main/agent", openclaw_root);

    if config.preserve_state != Some(true) {
        let _ = executor.run(&format!(
            "{}openclaw gateway stop --force || {}openclaw gateway stop || true",
            nvm_prefix, nvm_prefix
        ));
        let _ = executor.run(&format!(
            "{}openclaw gateway install --force --allow-unconfigured || {}openclaw gateway install --force",
            nvm_prefix, nvm_prefix
        ));
        let _ = executor.run(&format!(
            "{}openclaw gateway stop --force || {}openclaw gateway stop || true",
            nvm_prefix, nvm_prefix
        ));
    }

    executor.mkdir_p(&workspace)?;
    executor.mkdir_p(&agents_dir)?;

    let existing_config = read_remote_json(&executor, &openclaw_root);
    let gateway_token = existing_config
        .get("gateway")
        .and_then(|g| g.get("auth"))
        .and_then(|a| a.get("token"))
        .and_then(|t| t.as_str())
        .map(str::to_string)
        .unwrap_or_else(random_token);

    let telegram_default = existing_config
        .get("channels")
        .and_then(|c| c.get("telegram"))
        .and_then(|t| t.get("accounts"))
        .and_then(|a| a.get("default"))
        .cloned();
    let whatsapp_default = existing_config
        .get("channels")
        .and_then(|c| c.get("whatsapp"))
        .and_then(|t| t.get("accounts"))
        .and_then(|a| a.get("default"))
        .cloned();

    let telegram_allow_from = telegram_default
        .as_ref()
        .and_then(|d| d.get("allowFrom"))
        .cloned();
    let telegram_dm_policy = telegram_default
        .as_ref()
        .and_then(|d| d.get("dmPolicy"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let whatsapp_allow_from = whatsapp_default
        .as_ref()
        .and_then(|d| d.get("allowFrom"))
        .cloned();

    let provider_auths = get_provider_auth_map(&config);
    let primary_provider_auth = provider_auths
        .get(&config.provider)
        .cloned()
        .unwrap_or_else(|| {
            default_provider_auth(
                &config.provider,
                &config.api_key,
                config.auth_method.as_deref().unwrap_or("token"),
                config.local_base_url.as_ref(),
            )
        });
    let effective_primary_model = apply_model_provider_auth(&config.model, &provider_auths);
    let persisted_primary_model = persist_local_model_ref(&effective_primary_model);
    let effective_fallback_models = config
        .fallback_models
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|model| apply_model_provider_auth(&model, &provider_auths))
        .collect::<Vec<_>>();
    let persisted_fallback_models = effective_fallback_models
        .iter()
        .map(|model| persist_local_model_ref(model))
        .collect::<Vec<_>>();
    let primary_auth_provider =
        auth_provider_id_for_config(&config.provider, &primary_provider_auth, &provider_auths);
    let profile_name = resolve_profile_name(&config.provider, &primary_provider_auth);
    let auth_mode = normalize_auth_mode(&primary_provider_auth.auth_method);
    let required_plugin_ids = collect_required_plugin_ids(&provider_auths, config.skills.as_ref());

    let gateway_port = config.gateway_port.unwrap_or(18789);
    let gateway_bind = config
        .gateway_bind
        .unwrap_or_else(|| "loopback".to_string());
    let gateway_auth_mode = config
        .gateway_auth_mode
        .unwrap_or_else(|| "token".to_string());
    let tailscale_mode = config.tailscale_mode.unwrap_or_else(|| "off".to_string());

    let allowed_models: Vec<String> =
        build_effective_models_catalog(&persisted_primary_model, &persisted_fallback_models)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
    let mut defaults_obj = serde_json::json!({
        "maxConcurrent": 4,
        "subagents": { "maxConcurrent": 8 },
        "workspace": workspace,
        "model": { "primary": persisted_primary_model },
        "modelPolicy": { "allow": allowed_models }
    });

    if !persisted_fallback_models.is_empty() {
        if let Some(primary) = defaults_obj
            .get_mut("model")
            .and_then(|m| m.as_object_mut())
        {
            primary.insert(
                "fallbacks".to_string(),
                serde_json::to_value(&persisted_fallback_models)?,
            );
        }
    }

    if let Some(sb_mode) = config.sandbox_mode.as_deref() {
        let mapped = match sb_mode {
            "full" => "all",
            "partial" => "non-main",
            "none" => "off",
            _ => sb_mode,
        };
        if let Some(obj) = defaults_obj.as_object_mut() {
            obj.insert("sandbox".to_string(), serde_json::json!({ "mode": mapped }));
        }
    }

    let mut agents_entries = serde_json::Map::new();
    let mut has_main = false;

    if let Some(agents) = &config.agents {
        for agent in agents {
            if agent.id == "main" {
                has_main = true;
            }

            let mut agent_obj = serde_json::json!({
                "name": agent.name,
                "workspace": format!("{}/.openclaw/agents/{}/workspace", remote_home, agent.id),
                "agentDir": format!("{}/.openclaw/agents/{}/agent", remote_home, agent.id),
                "model": {
                    "primary": persist_local_model_ref(&apply_model_provider_auth(&agent.model, &provider_auths))
                }
            });

            if let Some(fb) = &agent.fallback_models {
                let effective_agent_fallbacks = fb
                    .iter()
                    .map(|model| apply_model_provider_auth(model, &provider_auths))
                    .map(|model| persist_local_model_ref(&model))
                    .collect::<Vec<_>>();
                if !fb.is_empty() {
                    if let Some(model_obj) =
                        agent_obj.get_mut("model").and_then(|m| m.as_object_mut())
                    {
                        model_obj.insert(
                            "fallbacks".to_string(),
                            serde_json::to_value(effective_agent_fallbacks)?,
                        );
                    }
                }
            }

            apply_agent_overrides(&mut agent_obj, agent);
            agents_entries.insert(agent.id.clone(), agent_obj);
        }
    }

    if !has_main {
        let mut main_obj = serde_json::json!({
            "default": true,
            "name": config.agent_name,
            "workspace": workspace,
            "agentDir": agents_dir,
            "model": {
                "primary": persisted_primary_model
            }
        });

        if !persisted_fallback_models.is_empty() {
            if let Some(model_obj) = main_obj.get_mut("model").and_then(|m| m.as_object_mut()) {
                model_obj.insert(
                    "fallbacks".to_string(),
                    serde_json::to_value(&persisted_fallback_models)?,
                );
            }
        }

        agents_entries.insert("main".to_string(), main_obj);
    }

    let mut auth_profiles = serde_json::Map::new();
    auth_profiles.insert(
        profile_name.clone(),
        serde_json::json!({
            "provider": primary_auth_provider,
            "mode": auth_mode
        }),
    );

    let mut env_vars = serde_json::Map::new();
    for (prov, auth) in &provider_auths {
        let tok = auth.token.trim();
        if tok.is_empty() {
            continue;
        }
        let env_name = match prov.as_str() {
            "google" | "google-vertex" => Some("GEMINI_API_KEY"),
            "anthropic" => Some("ANTHROPIC_API_KEY"),
            "openai" | "openai-codex" => Some("OPENAI_API_KEY"),
            "openrouter" => Some("OPENROUTER_API_KEY"),
            "xai" => Some("XAI_API_KEY"),
            _ => None,
        };
        if let Some(name) = env_name {
            env_vars.insert(name.to_string(), serde_json::json!(tok));
        }
    }

    let mut config_val = serde_json::json!({
        "messages": { "ackReactionScope": "group-mentions" },
        "agents": {
            "defaults": defaults_obj,
            "entries": agents_entries
        },
        "gateway": {
            "mode": "local",
            "port": gateway_port,
            "bind": gateway_bind,
            "auth": { "mode": gateway_auth_mode, "token": gateway_token },
            "tailscale": { "mode": tailscale_mode }
        },
        "auth": {
            "profiles": auth_profiles
        }
    });
    if !env_vars.is_empty() {
        if let Some(obj) = config_val.as_object_mut() {
            obj.insert("env".to_string(), serde_json::json!({ "vars": env_vars }));
        }
    }

    merge_enabled_plugin_entries(&mut config_val, &required_plugin_ids);

    if let Some(ref token) = config.telegram_token {
        if !token.is_empty() {
            merge_enabled_plugin_entries(&mut config_val, &["telegram".to_string()]);
            if let Some(obj) = config_val.as_object_mut() {
                let mut channel_config = serde_json::json!({
                    "botToken": token,
                    "name": "Primary Bot"
                });

                let dm_policy = if config.preserve_state == Some(true) {
                    telegram_dm_policy.unwrap_or_else(|| "allowlist".to_string())
                } else {
                    "pairing".to_string()
                };

                if let Some(c) = channel_config.as_object_mut() {
                    c.insert(
                        "dmPolicy".to_string(),
                        serde_json::Value::String(dm_policy.clone()),
                    );
                    if dm_policy == "allowlist" {
                        if let Some(existing_allow) = telegram_allow_from.clone() {
                            c.insert("allowFrom".to_string(), existing_allow);
                        }
                    }
                }

                obj.insert(
                    "channels".to_string(),
                    serde_json::json!({
                        "telegram": {
                            "accounts": {
                                "default": channel_config
                            }
                        }
                    }),
                );
            }
        }
    }

    if config.whatsapp_enabled.unwrap_or(false) {
        let dm_policy = config.whatsapp_dm_policy.as_deref().unwrap_or("open");
        merge_enabled_plugin_entries(&mut config_val, &["whatsapp".to_string()]);
        if let Some(obj) = config_val.as_object_mut() {
            let channels_entry = obj
                .entry("channels".to_string())
                .or_insert(serde_json::json!({}));
            if let Some(channels_obj) = channels_entry.as_object_mut() {
                let mut whatsapp_obj = serde_json::json!({
                    "enabled": true,
                    "selfChatMode": true,
                    "dmPolicy": dm_policy,
                    "groupPolicy": "allowlist",
                    "debounceMs": 0,
                    "mediaMaxMb": 50
                });

                if dm_policy == "open" {
                    if let Some(w) = whatsapp_obj.as_object_mut() {
                        w.insert("allowFrom".to_string(), serde_json::json!(["*"]));
                    }
                } else if dm_policy == "allowlist" {
                    if let Some(mut existing) = whatsapp_allow_from.clone() {
                        if let Some(ref phone) = config.whatsapp_phone_number {
                            let formatted_phone = if phone.starts_with('+') {
                                phone.clone()
                            } else {
                                format!("+{}", phone)
                            };
                            existing = serde_json::json!([formatted_phone]);
                        }
                        if let Some(w) = whatsapp_obj.as_object_mut() {
                            w.insert("allowFrom".to_string(), existing);
                        }
                    } else if let Some(ref phone) = config.whatsapp_phone_number {
                        let formatted_phone = if phone.starts_with('+') {
                            phone.clone()
                        } else {
                            format!("+{}", phone)
                        };
                        if let Some(w) = whatsapp_obj.as_object_mut() {
                            w.insert(
                                "allowFrom".to_string(),
                                serde_json::json!([formatted_phone]),
                            );
                        }
                    }
                }

                channels_obj.insert("whatsapp".to_string(), whatsapp_obj);
            }
        }
    }

    if config.tools_mode.is_some() || config.tools_profile.is_some() {
        let mut tools_obj = serde_json::Map::new();
        if let Some(profile) = config.tools_profile.as_ref() {
            tools_obj.insert("profile".to_string(), serde_json::json!(profile));
        }
        if let Some(tools) = config.allowed_tools.as_ref() {
            tools_obj.insert("allow".to_string(), serde_json::to_value(tools)?);
        }
        if let Some(tools) = config.denied_tools.as_ref() {
            tools_obj.insert("deny".to_string(), serde_json::to_value(tools)?);
        }
        if !tools_obj.is_empty() {
            if let Some(obj) = config_val.as_object_mut() {
                obj.insert("tools".to_string(), serde_json::Value::Object(tools_obj));
            }
        }
    }

    if config.memory_enabled.unwrap_or(false) {
        if let Some(defaults) = config_val
            .get_mut("agents")
            .and_then(|a| a.get_mut("defaults"))
            .and_then(|d| d.as_object_mut())
        {
            if let Some(compaction) = defaults
                .get_mut("compaction")
                .and_then(|c| c.as_object_mut())
            {
                compaction.insert(
                    "memoryFlush".to_string(),
                    serde_json::json!({ "enabled": true }),
                );
            }
        }
    }

    if let Some(cron_jobs) = &config.cron_jobs {
        if !cron_jobs.is_empty() {
            if let Some(obj) = config_val.as_object_mut() {
                obj.insert("cron".to_string(), serde_json::json!({ "enabled": true }));
            }
        }
    }

    if config.provider == "lmstudio" {
        let base_url = config
            .local_base_url
            .as_deref()
            .unwrap_or("http://localhost:1234");
        let base_url_v1 = normalize_openai_base_url(base_url);
        let model_id = if config.model.starts_with("lmstudio/") {
            config.model.strip_prefix("lmstudio/").unwrap().to_string()
        } else {
            config.model.clone()
        };
        let mut model_ids = vec![model_id];
        if let Some(fb) = &config.fallback_models {
            for fb_model in fb {
                if let Some(stripped) = fb_model.strip_prefix("lmstudio/") {
                    let stripped_model = stripped.to_string();
                    if !model_ids.contains(&stripped_model) {
                        model_ids.push(stripped_model);
                    }
                }
            }
        }
        let lmstudio_models: Vec<serde_json::Value> = model_ids
            .iter()
            .map(|id| {
                serde_json::json!({
                    "id": id,
                    "name": id,
                    "reasoning": false,
                    "input": ["text"],
                    "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
                    "contextWindow": 131072,
                    "maxTokens": 8192
                })
            })
            .collect();
        if let Some(obj) = config_val.as_object_mut() {
            obj.insert(
                "models".to_string(),
                serde_json::json!({
                    "mode": "merge",
                    "providers": {
                        "lmstudio": {
                            "baseUrl": base_url_v1,
                            "apiKey": "lmstudio",
                            "api": "openai-completions",
                            "models": lmstudio_models
                        }
                    }
                }),
            );
        }
    }

    if config.provider == "local" {
        let base_url = config
            .local_base_url
            .as_deref()
            .unwrap_or("http://localhost:8080");
        let mut model_ids = Vec::new();
        if matches!(
            effective_primary_model.split('/').next(),
            Some("local" | "llamacpp")
        ) {
            let catalog_model = local_catalog_model_id(&effective_primary_model);
            if !catalog_model.is_empty() {
                model_ids.push(catalog_model);
            }
        }
        for model in &effective_fallback_models {
            if matches!(model.split('/').next(), Some("local" | "llamacpp")) {
                let catalog_model = local_catalog_model_id(model);
                if !model_ids.contains(&catalog_model) {
                    model_ids.push(catalog_model);
                }
            }
        }
        if let Some(agents) = &config.agents {
            for agent in agents {
                let effective_agent_model =
                    apply_model_provider_auth(&agent.model, &provider_auths);
                if matches!(
                    effective_agent_model.split('/').next(),
                    Some("local" | "llamacpp")
                ) {
                    let catalog_model = local_catalog_model_id(&effective_agent_model);
                    if !model_ids.contains(&catalog_model) {
                        model_ids.push(catalog_model);
                    }
                }
                if let Some(fallbacks) = &agent.fallback_models {
                    for fallback in fallbacks {
                        let effective_fallback =
                            apply_model_provider_auth(fallback, &provider_auths);
                        if matches!(
                            effective_fallback.split('/').next(),
                            Some("local" | "llamacpp")
                        ) {
                            let catalog_model = local_catalog_model_id(&effective_fallback);
                            if !model_ids.contains(&catalog_model) {
                                model_ids.push(catalog_model);
                            }
                        }
                    }
                }
            }
        }
        let local_models: Vec<serde_json::Value> = model_ids
            .iter()
            .map(|id| {
                serde_json::json!({
                    "id": id,
                    "name": id,
                    "api": "openai-completions",
                    "reasoning": false,
                    "input": ["text"],
                    "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
                    "contextWindow": 131072,
                    "maxTokens": 8192
                })
            })
            .collect();
        if let Some(obj) = config_val.as_object_mut() {
            obj.insert(
                "models".to_string(),
                serde_json::json!({
                    "mode": "merge",
                    "providers": {
                        "llamacpp": {
                            "baseUrl": normalize_openai_base_url(base_url),
                            "api": "openai-completions",
                            "models": local_models
                        }
                    }
                }),
            );
        }
    }

    executor.write_file(
        &format!("{}/openclaw.json", openclaw_root),
        &serde_json::to_string_pretty(&config_val)?,
    )?;

    let mut meta = serde_json::Map::new();
    if let Some(agent_type) = &config.agent_type {
        meta.insert(
            "agent_type".to_string(),
            serde_json::Value::String(agent_type.clone()),
        );
    }
    if let Some(cron_jobs) = &config.cron_jobs {
        if !cron_jobs.is_empty() {
            meta.insert("cron_jobs".to_string(), serde_json::to_value(cron_jobs)?);
        }
    }
    if config.memory_enabled.unwrap_or(false) {
        meta.insert("memory_enabled".to_string(), serde_json::Value::Bool(true));
    }
    executor.write_file(
        &format!("{}/clawnetes-meta.json", openclaw_root),
        &serde_json::to_string_pretty(&meta)?,
    )?;

    let auth_profiles_val = build_auth_profiles_doc(
        &provider_auths,
        config.fallback_models.as_ref(),
        config.local_base_url.as_ref(),
        &config.provider,
    );
    executor.write_file(
        &format!("{}/auth-profiles.json", agents_dir),
        &serde_json::to_string_pretty(&auth_profiles_val)?,
    )?;

    write_markdown_file(
        &executor,
        &format!("{}/IDENTITY.md", workspace),
        config.identity_md.as_ref(),
        || {
            format!(
                "# IDENTITY.md - Who Am I?\n- **Name:** {}\n- **Emoji:** 🦞\n---\nManaged by Clawnetes.",
                config.agent_name
            )
        },
    )?;
    write_markdown_file(
        &executor,
        &format!("{}/USER.md", workspace),
        config.user_md.as_ref(),
        || {
            format!(
                "# USER.md - About Your Human\n- **Name:** {}\n---",
                config.user_name
            )
        },
    )?;
    write_markdown_file(
        &executor,
        &format!("{}/SOUL.md", workspace),
        config.soul_md.as_ref(),
        || format!("# SOUL.md\n## Mission\nServe {}.", config.user_name),
    )?;

    if let Some(ref tools_md) = config.tools_md {
        executor.write_file(&format!("{}/TOOLS.md", workspace), tools_md)?;
    }
    if let Some(ref agents_md) = config.agents_md {
        executor.write_file(&format!("{}/AGENTS.md", workspace), agents_md)?;
    }
    if let Some(ref heartbeat_md) = config.heartbeat_md {
        executor.write_file(&format!("{}/HEARTBEAT.md", workspace), heartbeat_md)?;
    }
    if let Some(ref memory_md) = config.memory_md {
        executor.write_file(&format!("{}/MEMORY.md", workspace), memory_md)?;
    }

    if let Some(nm) = config.node_manager {
        let _ = executor.run(&format!(
            "{}openclaw config set skills.nodeManager {}",
            nvm_prefix, nm
        ));
    }

    if let Some(ref token) = config.telegram_token {
        if !token.is_empty() {
            let _ = executor.run(&format!("{}openclaw plugins enable telegram", nvm_prefix));
        }
    }

    for plugin_id in &required_plugin_ids {
        let _ = executor.run(&format!(
            "{}openclaw plugins enable {}",
            nvm_prefix,
            shell_single_quote(plugin_id)
        ));
    }

    if let Some(skills) = &config.skills {
        for skill in skills {
            let _ = executor.run(&format!(
                "{}npx clawhub install {}",
                nvm_prefix,
                shell_single_quote(skill)
            ));
        }
    }

    if let Some(agents) = &config.agents {
        for agent in agents {
            let agent_workspace = format!("{}/agents/{}/workspace", openclaw_root, agent.id);
            let agent_config_dir = format!("{}/agents/{}/agent", openclaw_root, agent.id);

            executor.mkdir_p(&agent_workspace)?;
            executor.mkdir_p(&agent_config_dir)?;

            write_markdown_file(
                &executor,
                &format!("{}/IDENTITY.md", agent_workspace),
                agent.identity_md.as_ref(),
                || {
                    format!(
                        "# IDENTITY.md - Who Am I?\n- **Name:** {}\n- **Emoji:** 🦞\n---\nManaged by Clawnetes.",
                        agent.name
                    )
                },
            )?;
            write_markdown_file(
                &executor,
                &format!("{}/USER.md", agent_workspace),
                agent.user_md.as_ref(),
                || {
                    format!(
                        "# USER.md - About Your Human\n- **Name:** {}\n---",
                        config.user_name
                    )
                },
            )?;
            write_markdown_file(
                &executor,
                &format!("{}/SOUL.md", agent_workspace),
                agent.soul_md.as_ref(),
                || format!("# SOUL.md\n## Mission\nServe {}.", config.user_name),
            )?;
            executor.run(&format!(
                "cp {}/auth-profiles.json {}/auth-profiles.json",
                agents_dir, agent_config_dir
            ))?;
        }
    }

    let _ = executor.run(&format!(
        "{}openclaw doctor --fix --yes || true",
        nvm_prefix
    ));
    let _ =
        executor.run("systemctl --user reset-failed openclaw-gateway.service 2>/dev/null || true");
    executor.run(&format!(
        "{}openclaw gateway stop --force || {}openclaw gateway stop || true",
        nvm_prefix, nvm_prefix
    ))?;
    executor.run(&format!("{}openclaw gateway start", nvm_prefix))?;

    if let Some(agents) = &config.agents {
        sleep(Duration::from_secs(3)).await;
        for agent in agents {
            if agent.id == "main" {
                continue;
            }
            let cmd = format!(
                "{}{}",
                nvm_prefix,
                build_agent_session_init_command(&agent.id)
            );
            let _ = executor.run(&cmd);
            sleep(Duration::from_secs(1)).await;
        }
    }

    Ok(gateway_token)
}

pub async fn apply_agent_config(
    remote: &crate::types::RemoteInfo,
    config: AgentConfig,
) -> Result<String, ClawError> {
    let executor = SshExecutor::connect(remote)?;
    let home = executor.run("echo $HOME")?.trim().to_string();
    let openclaw_root = format!("{}/.openclaw", home);
    let agents_dir = format!("{}/agents/main/agent", openclaw_root);

    let provider_auths = get_provider_auth_map(&config);
    let effective_primary_model = apply_model_provider_auth(&config.model, &provider_auths);
    let persisted_primary_model = persist_local_model_ref(&effective_primary_model);
    let effective_fallback_models = config
        .fallback_models
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|model| apply_model_provider_auth(&model, &provider_auths))
        .collect::<Vec<_>>();
    let persisted_fallback_models = effective_fallback_models
        .iter()
        .map(|model| persist_local_model_ref(model))
        .collect::<Vec<_>>();

    // Read existing openclaw.json
    let mut config_json = read_remote_json(&executor, &openclaw_root);

    // If config has agents, update agents entries in openclaw.json
    let mut agents_entries = serde_json::Map::new();
    let mut has_main = false;

    if let Some(agents) = &config.agents {
        for agent in agents {
            if agent.id == "main" {
                has_main = true;
            }

            let mut agent_obj = serde_json::json!({
                "name": agent.name,
                "workspace": format!("{}/.openclaw/agents/{}/workspace", home, agent.id),
                "agentDir": format!("{}/.openclaw/agents/{}/agent", home, agent.id),
                "model": {
                    "primary": persist_local_model_ref(&apply_model_provider_auth(&agent.model, &provider_auths))
                }
            });

            if let Some(fb) = &agent.fallback_models {
                if !fb.is_empty() {
                    let persisted_fallbacks = fb
                        .iter()
                        .map(|model| apply_model_provider_auth(model, &provider_auths))
                        .map(|model| persist_local_model_ref(&model))
                        .collect::<Vec<_>>();
                    if let Some(model_obj) =
                        agent_obj.get_mut("model").and_then(|m| m.as_object_mut())
                    {
                        model_obj.insert(
                            "fallbacks".to_string(),
                            serde_json::to_value(persisted_fallbacks).unwrap(),
                        );
                    }
                }
            }

            // Apply per-agent overrides (tools, subagents)
            apply_agent_overrides(&mut agent_obj, agent);
            agents_entries.insert(agent.id.clone(), agent_obj);
        }
    }

    if !has_main {
        let mut main_obj = serde_json::json!({
            "name": config.agent_name,
            "workspace": format!("{}/.openclaw/workspace", home),
            "agentDir": format!("{}/.openclaw/agents/main/agent", home),
            "model": {
                "primary": persisted_primary_model
            }
        });

        if !persisted_fallback_models.is_empty() {
            if let Some(model_obj) = main_obj.get_mut("model").and_then(|m| m.as_object_mut()) {
                model_obj.insert(
                    "fallbacks".to_string(),
                    serde_json::to_value(&persisted_fallback_models).unwrap(),
                );
            }
        }

        agents_entries.insert("main".to_string(), main_obj);
    }

    if let Some(obj) = config_json.as_object_mut() {
        let agents_entry = obj
            .entry("agents".to_string())
            .or_insert(serde_json::json!({
                "defaults": {}
            }));
        if let Some(agents_obj) = agents_entry.as_object_mut() {
            agents_obj.remove("list");
            agents_obj.insert(
                "entries".to_string(),
                serde_json::Value::Object(agents_entries),
            );
        }
        let mut env_vars = obj
            .get("env")
            .and_then(|e| e.get("vars"))
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        for (prov, auth) in &provider_auths {
            let tok = auth.token.trim();
            if tok.is_empty() {
                continue;
            }
            let env_name = match prov.as_str() {
                "google" | "google-vertex" => Some("GEMINI_API_KEY"),
                "anthropic" => Some("ANTHROPIC_API_KEY"),
                "openai" | "openai-codex" => Some("OPENAI_API_KEY"),
                "openrouter" => Some("OPENROUTER_API_KEY"),
                "xai" => Some("XAI_API_KEY"),
                _ => None,
            };
            if let Some(name) = env_name {
                env_vars.insert(name.to_string(), serde_json::json!(tok));
            }
        }
        if !env_vars.is_empty() {
            let env_entry = obj.entry("env".to_string()).or_insert(serde_json::json!({}));
            if let Some(env_obj) = env_entry.as_object_mut() {
                env_obj.insert("vars".to_string(), serde_json::Value::Object(env_vars));
            }
        }
    }

    if let Some(defaults) = config_json
        .get_mut("agents")
        .and_then(|a| a.get_mut("defaults"))
        .and_then(|d| d.as_object_mut())
    {
        defaults.remove("models");
        defaults.remove("heartbeat");
        defaults.remove("compaction");
        defaults.insert(
            "model".to_string(),
            serde_json::json!({ "primary": persisted_primary_model }),
        );
        let allow: Vec<String> = build_effective_models_catalog(
            &persisted_primary_model,
            &persisted_fallback_models,
        )
        .into_iter()
        .map(|(k, _)| k)
        .collect();
        if !allow.is_empty() {
            defaults.insert("modelPolicy".to_string(), serde_json::json!({ "allow": allow }));
        }
        if let Some(primary_model) = defaults.get_mut("model").and_then(|m| m.as_object_mut()) {
            if persisted_fallback_models.is_empty() {
                primary_model.remove("fallbacks");
            } else {
                primary_model.insert(
                    "fallbacks".to_string(),
                    serde_json::to_value(&persisted_fallback_models).unwrap(),
                );
            }
        }
    }

    if config.provider == "lmstudio" {
        let base_url = config
            .local_base_url
            .as_deref()
            .unwrap_or("http://localhost:1234");
        let model_id = if config.model.starts_with("lmstudio/") {
            config.model.strip_prefix("lmstudio/").unwrap().to_string()
        } else {
            config.model.clone()
        };
        let mut model_ids = vec![model_id];
        for fb_model in &config.fallback_models.clone().unwrap_or_default() {
            if let Some(stripped) = fb_model.strip_prefix("lmstudio/") {
                let stripped_model = stripped.to_string();
                if !model_ids.contains(&stripped_model) {
                    model_ids.push(stripped_model);
                }
            }
        }
        if let Some(obj) = config_json.as_object_mut() {
            obj.insert(
                "models".to_string(),
                serde_json::json!({
                    "mode": "merge",
                    "providers": {
                        "lmstudio": {
                            "baseUrl": normalize_openai_base_url(base_url),
                            "apiKey": "lmstudio",
                            "api": "openai-completions",
                            "models": model_ids.iter().map(|id| serde_json::json!({
                                "id": id,
                                "name": id,
                                "reasoning": false,
                                "input": ["text"],
                                "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
                                "contextWindow": 131072,
                                "maxTokens": 8192
                            })).collect::<Vec<_>>()
                        }
                    }
                }),
            );
        }
    }

    if config.provider == "local" {
        let base_url = config
            .local_base_url
            .as_deref()
            .unwrap_or("http://localhost:8080");
        let mut model_ids = Vec::new();
        if matches!(
            effective_primary_model.split('/').next(),
            Some("local" | "llamacpp")
        ) {
            let catalog_model = local_catalog_model_id(&effective_primary_model);
            if !catalog_model.is_empty() {
                model_ids.push(catalog_model);
            }
        }
        for model in &effective_fallback_models {
            if matches!(model.split('/').next(), Some("local" | "llamacpp")) {
                let catalog_model = local_catalog_model_id(model);
                if !model_ids.contains(&catalog_model) {
                    model_ids.push(catalog_model);
                }
            }
        }
        if let Some(agents) = &config.agents {
            for agent in agents {
                let effective_agent_model =
                    apply_model_provider_auth(&agent.model, &provider_auths);
                if matches!(
                    effective_agent_model.split('/').next(),
                    Some("local" | "llamacpp")
                ) {
                    let catalog_model = local_catalog_model_id(&effective_agent_model);
                    if !model_ids.contains(&catalog_model) {
                        model_ids.push(catalog_model);
                    }
                }
                if let Some(fallbacks) = &agent.fallback_models {
                    for fallback in fallbacks {
                        let effective_fallback =
                            apply_model_provider_auth(fallback, &provider_auths);
                        if matches!(
                            effective_fallback.split('/').next(),
                            Some("local" | "llamacpp")
                        ) {
                            let catalog_model = local_catalog_model_id(&effective_fallback);
                            if !model_ids.contains(&catalog_model) {
                                model_ids.push(catalog_model);
                            }
                        }
                    }
                }
            }
        }
        if let Some(obj) = config_json.as_object_mut() {
            obj.insert(
                "models".to_string(),
                serde_json::json!({
                    "mode": "merge",
                    "providers": {
                        "llamacpp": {
                            "baseUrl": normalize_openai_base_url(base_url),
                            "api": "openai-completions",
                            "models": model_ids.iter().map(|id| serde_json::json!({
                                "id": id,
                                "name": id,
                                "api": "openai-completions",
                                "reasoning": false,
                                "input": ["text"],
                                "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
                                "contextWindow": 131072,
                                "maxTokens": 8192
                            })).collect::<Vec<_>>()
                        }
                    }
                }),
            );
        }
    }

    // Write updated openclaw.json back to remote
    let config_json_str = serde_json::to_string_pretty(&config_json)
        .map_err(|e| ClawError::System(format!("Failed to serialize config: {}", e)))?;
    executor.write_file(
        &format!("{}/openclaw.json", openclaw_root),
        &config_json_str,
    )?;

    let auth_profiles_val = build_auth_profiles_doc(
        &provider_auths,
        config.fallback_models.as_ref(),
        config.local_base_url.as_ref(),
        &config.provider,
    );
    executor.write_file(
        &format!("{}/auth-profiles.json", agents_dir),
        &serde_json::to_string_pretty(&auth_profiles_val)?,
    )?;

    let main_workspace = format!("{}/workspace", openclaw_root);
    executor.mkdir_p(&main_workspace)?;

    write_markdown_file(
        &executor,
        &format!("{}/IDENTITY.md", main_workspace),
        config.identity_md.as_ref(),
        || {
            format!(
                "# IDENTITY.md - Who Am I?\n- **Name:** {}\n- **Emoji:** 🦞\n---\nManaged by Clawnetes.",
                config.agent_name
            )
        },
    )?;

    if let Some(tools_md) = &config.tools_md {
        executor.write_file(&format!("{}/TOOLS.md", main_workspace), tools_md)?;
    }
    if let Some(agents_md) = &config.agents_md {
        executor.write_file(&format!("{}/AGENTS.md", main_workspace), agents_md)?;
    }
    if let Some(heartbeat_md) = &config.heartbeat_md {
        executor.write_file(&format!("{}/HEARTBEAT.md", main_workspace), heartbeat_md)?;
    }
    if let Some(memory_md) = &config.memory_md {
        executor.write_file(&format!("{}/MEMORY.md", main_workspace), memory_md)?;
    }

    write_markdown_file(
        &executor,
        &format!("{}/USER.md", main_workspace),
        config.user_md.as_ref(),
        || {
            format!(
                "# USER.md - About Your Human\n- **Name:** {}\n---",
                config.user_name
            )
        },
    )?;

    write_markdown_file(
        &executor,
        &format!("{}/SOUL.md", main_workspace),
        config.soul_md.as_ref(),
        || format!("# SOUL.md\n## Mission\nServe {}.", config.user_name),
    )?;

    // Create agent workspace directories and write workspace files
    if let Some(agents) = &config.agents {
        for agent in agents {
            if agent.id == "main" {
                continue;
            }
            let agent_workspace = format!("{}/agents/{}/workspace", openclaw_root, agent.id);
            let agent_config_dir = format!("{}/agents/{}/agent", openclaw_root, agent.id);

            executor.mkdir_p(&agent_workspace)?;
            executor.mkdir_p(&agent_config_dir)?;

            write_markdown_file(
                &executor,
                &format!("{}/IDENTITY.md", agent_workspace),
                agent.identity_md.as_ref(),
                || {
                    format!(
                        "# IDENTITY.md - Who Am I?\n- **Name:** {}\n- **Emoji:** 🦞\n---\nManaged by Clawnetes.",
                        agent.name
                    )
                },
            )?;
            write_markdown_file(
                &executor,
                &format!("{}/USER.md", agent_workspace),
                agent.user_md.as_ref(),
                || {
                    format!(
                        "# USER.md - About Your Human\n- **Name:** {}\n---",
                        config.user_name
                    )
                },
            )?;
            write_markdown_file(
                &executor,
                &format!("{}/SOUL.md", agent_workspace),
                agent.soul_md.as_ref(),
                || format!("# SOUL.md\n## Mission\nServe {}.", config.user_name),
            )?;

            // Copy auth-profiles from main agent dir if it exists
            let _ = executor.run(&format!(
                "cp {}/auth-profiles.json {}/auth-profiles.json 2>/dev/null || true",
                agents_dir, agent_config_dir
            ));
        }
    }

    Ok("Agent configuration updated on remote.".into())
}
