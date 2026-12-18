use serde::{Deserialize, Serialize};

use crate::core::host::ExecutionHost;
use crate::error::ClawError;
use crate::platforms::types::AgentPlatform;
use crate::types::{AgentConfig, GatewayChatBootstrap};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    NotInstalled,
    Stopped,
    Starting,
    Running,
    Error,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MaintenanceAction {
    Repair,
    Audit,
    Update,
    Uninstall,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrereqItem {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub severity: String, // "required" | "recommended"
    pub detail: String,
    pub fix_action: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentInspection {
    pub platform: AgentPlatform,
    pub target: String, // "local" | "cloud"
    pub service_status: ServiceStatus,
    pub installed: bool,
    pub version: String,
    pub prereqs: Vec<PrereqItem>,
    pub ready_to_install: bool,
    pub config: Option<serde_json::Value>,
    pub dashboard_url: Option<String>,
    pub tunnel_active: bool,
    pub status_detail: Option<String>,
    pub inspect_duration_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskLogEvent {
    pub task_id: String,
    pub platform: AgentPlatform,
    pub stage: String,
    pub line: String,
    pub done: bool,
    pub error: Option<String>,
}

pub trait PlatformAdapter: Send + Sync {
    #[allow(dead_code)]
    fn platform(&self) -> AgentPlatform;

    fn inspect(
        &self,
        host: &dyn ExecutionHost,
        tunnel_active: bool,
    ) -> Result<EnvironmentInspection, ClawError>;

    fn install(
        &self,
        host: &dyn ExecutionHost,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError>;

    fn configure(&self, host: &dyn ExecutionHost, config: &AgentConfig) -> Result<String, ClawError>;

    fn service(
        &self,
        host: &dyn ExecutionHost,
        action: ServiceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError>;

    fn maintenance(
        &self,
        host: &dyn ExecutionHost,
        action: MaintenanceAction,
        on_log: &mut dyn FnMut(&str),
    ) -> Result<String, ClawError>;

    #[allow(dead_code)]
    fn chat_bootstrap(
        &self,
        host: &dyn ExecutionHost,
        tunnel_port: Option<u16>,
    ) -> Result<GatewayChatBootstrap, ClawError>;
}
