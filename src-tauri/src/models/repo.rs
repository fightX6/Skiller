//! 仓库领域模型及 Tauri IPC 数据契约。

use serde::{Deserialize, Serialize};

/// 仓库来源类型，旧数据默认按远程仓库处理。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoType {
    #[default]
    Remote,
    Local,
}

/// 仓库刷新实际执行的动作，用于前端展示同步结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoSyncAction {
    PulledAndScanned,
    ScannedOnlyNoUpstream,
    ScannedOnlyDirtyWorktree,
}

/// 仓库持久化实体。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Repo {
    pub id: String,
    pub name: String,
    pub url: String,
    pub local_path: Option<String>,
    pub branch: String,
    pub last_sync: Option<String>,
    pub is_builtin: bool,
    pub created_at: String,
    pub updated_at: String,
    pub description: Option<String>,
    pub skill_relative_path: Option<String>,
    pub auth_method: Option<String>,
    pub username: Option<String>,
    pub token: Option<String>,
    pub ssh_key: Option<String>,
    pub repo_type: RepoType,
}

/// 创建仓库请求；根据 `repo_type` 校验远程地址或本地路径。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRepoRequest {
    pub name: String,
    #[serde(default)]
    pub repo_type: RepoType,
    pub url: Option<String>,
    pub local_path: Option<String>,
    pub branch: Option<String>,
    pub description: Option<String>,
    pub skill_relative_path: Option<String>,
    pub auth_method: Option<String>,
    pub username: Option<String>,
    pub token: Option<String>,
    pub ssh_key: Option<String>,
}

/// 更新仓库请求，不允许变更仓库来源与本地路径。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateRepoRequest {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub skill_relative_path: Option<String>,
    pub branch: Option<String>,
    pub auth_method: Option<String>,
    pub username: Option<String>,
    pub token: Option<String>,
    pub ssh_key: Option<String>,
}

/// 仓库异步刷新事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoSyncEvent {
    pub request_id: String,
    pub repo_id: String,
    pub status: String,
    pub repo: Option<Repo>,
    pub error: Option<String>,
    pub recovery_action: Option<String>,
    pub sync_action: Option<RepoSyncAction>,
}

/// 远程仓库克隆进度事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoCloneProgress {
    pub message: String,
}
