//! 仓库管理 Tauri IPC 命令与异步进度事件。

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::db::connection::{get_connection, init_database, DbConnection};
use crate::models::repo::{
    CreateRepoRequest, Repo, RepoCloneProgress, RepoSyncEvent, UpdateRepoRequest,
};
use crate::services::{repo_service, LogService};

const REPO_SYNC_PROGRESS_EVENT: &str = "repo-sync-progress";
const REPO_CLONE_PROGRESS_EVENT: &str = "repo-clone-progress";

#[derive(Debug, Serialize, Deserialize)]
pub struct ImportableSkill {
    pub name: String,
    pub path: String,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RepoSkillCount {
    pub repo_id: String,
    pub count: usize,
}

fn log_action(app: &AppHandle, level: &str, source: &str, message: &str) {
    if let Some(log_service) = app.try_state::<LogService>() {
        log_service.log(Some(app), level, source, message, None);
    }
}

#[tauri::command]
pub fn get_repos(db: State<'_, DbConnection>) -> Result<Vec<Repo>, String> {
    let conn = get_connection(&db).map_err(|e| e.to_string())?;
    repo_service::get_repos(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
/// 添加远程仓库或直接纳管已有本地仓库。
pub async fn add_repo(app: AppHandle, request: CreateRepoRequest) -> Result<Repo, String> {
    let repo_target = request
        .url
        .clone()
        .or_else(|| request.local_path.clone())
        .unwrap_or_else(|| request.name.clone());
    log_action(
        &app,
        "INFO",
        "repo",
        &format!("开始添加仓库: {}", repo_target),
    );

    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();

    let app_for_progress = app.clone();

    let result = tauri::async_runtime::spawn_blocking(move || {
        let conn = init_database(&app_data_dir).map_err(|e| e.to_string())?;
        repo_service::add_repo_with_progress(&conn, request, |message: String| {
            let _ = app_for_progress.emit(REPO_CLONE_PROGRESS_EVENT, RepoCloneProgress { message });
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| format!("添加仓库任务执行失败: {}", error))?;

    match &result {
        Ok(repo) => log_action(
            &app,
            "INFO",
            "repo",
            &format!("成功添加仓库: {} ({})", repo.name, repo.url),
        ),
        Err(e) => log_action(&app, "ERROR", "repo", &format!("添加仓库失败: {}", e)),
    }

    result
}

#[tauri::command]
pub fn update_repo(
    db: State<'_, DbConnection>,
    request: UpdateRepoRequest,
) -> Result<Repo, String> {
    let conn = get_connection(&db).map_err(|e| e.to_string())?;
    repo_service::update_repo(&conn, request).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_repo(db: State<'_, DbConnection>, id: String) -> Result<(), String> {
    let conn = get_connection(&db).map_err(|e| e.to_string())?;
    repo_service::delete_repo(&conn, &id).map_err(|e| e.to_string())
}

#[tauri::command]
/// 异步刷新仓库并通过事件返回实际同步动作。
pub fn refresh_repo(app: AppHandle, id: String, request_id: String) -> Result<(), String> {
    log_action(&app, "INFO", "repo", &format!("开始刷新仓库: {}", id));

    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();

    let app_for_log = app.clone();

    tauri::async_runtime::spawn(async move {
        let request_id_for_task = request_id.clone();
        let repo_id_for_task = id.clone();

        let result = tauri::async_runtime::spawn_blocking(move || {
            let conn = init_database(&app_data_dir).map_err(|e| e.to_string())?;
            repo_service::refresh_repo(&conn, &id).map_err(|e| e.to_string())
        })
        .await;

        let payload = match result {
            Ok(Ok(result)) => {
                log_action(
                    &app_for_log,
                    "INFO",
                    "repo",
                    &format!("成功刷新仓库: {}", result.repo.name),
                );
                RepoSyncEvent {
                    request_id: request_id_for_task,
                    repo_id: repo_id_for_task,
                    status: "success".to_string(),
                    repo: Some(result.repo),
                    error: None,
                    recovery_action: if result.recovered_by_reclone {
                        Some("reclone".to_string())
                    } else {
                        None
                    },
                    sync_action: Some(result.sync_action),
                }
            }
            Ok(Err(error)) => {
                log_action(
                    &app_for_log,
                    "ERROR",
                    "repo",
                    &format!("刷新仓库失败: {}", error),
                );
                RepoSyncEvent {
                    request_id: request_id_for_task,
                    repo_id: repo_id_for_task,
                    status: "error".to_string(),
                    repo: None,
                    error: Some(error),
                    recovery_action: None,
                    sync_action: None,
                }
            }
            Err(error) => {
                log_action(
                    &app_for_log,
                    "ERROR",
                    "repo",
                    &format!("刷新仓库任务执行失败: {}", error),
                );
                RepoSyncEvent {
                    request_id: request_id_for_task,
                    repo_id: repo_id_for_task,
                    status: "error".to_string(),
                    repo: None,
                    error: Some(format!("同步仓库任务执行失败: {}", error)),
                    recovery_action: None,
                    sync_action: None,
                }
            }
        };

        let _ = app.emit(REPO_SYNC_PROGRESS_EVENT, payload);
    });

    Ok(())
}

#[tauri::command]
pub fn list_repo_skills(
    db: State<'_, DbConnection>,
    repo_id: String,
) -> Result<Vec<ImportableSkill>, String> {
    let conn = get_connection(&db).map_err(|e| e.to_string())?;
    repo_service::list_importable_skills(&conn, &repo_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_repo_skill_count(db: State<'_, DbConnection>, repo_id: String) -> Result<usize, String> {
    let conn = get_connection(&db).map_err(|e| e.to_string())?;
    repo_service::get_repo_skill_count(&conn, &repo_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_repo_skill_counts(
    db: State<'_, DbConnection>,
    repo_ids: Vec<String>,
) -> Result<Vec<RepoSkillCount>, String> {
    let conn = get_connection(&db).map_err(|e| e.to_string())?;
    repo_service::get_repo_skill_counts(&conn, &repo_ids)
        .map(|items| {
            items
                .into_iter()
                .map(|(repo_id, count)| RepoSkillCount { repo_id, count })
                .collect()
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
/// 修复远程管理副本，或对本地仓库执行安全刷新。
pub fn repair_repo(app: AppHandle, id: String, request_id: String) -> Result<(), String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();

    tauri::async_runtime::spawn(async move {
        let request_id_for_task = request_id.clone();
        let repo_id_for_task = id.clone();

        let result = tauri::async_runtime::spawn_blocking(move || {
            let conn = init_database(&app_data_dir).map_err(|e| e.to_string())?;
            repo_service::repair_repo(&conn, &id).map_err(|e| e.to_string())
        })
        .await;

        let payload = match result {
            Ok(Ok(result)) => RepoSyncEvent {
                request_id: request_id_for_task,
                repo_id: repo_id_for_task,
                status: "success".to_string(),
                repo: Some(result.repo),
                error: None,
                recovery_action: if result.recovered_by_reclone {
                    Some("reclone".to_string())
                } else {
                    None
                },
                sync_action: Some(result.sync_action),
            },
            Ok(Err(error)) => RepoSyncEvent {
                request_id: request_id_for_task,
                repo_id: repo_id_for_task,
                status: "error".to_string(),
                repo: None,
                error: Some(error),
                recovery_action: None,
                sync_action: None,
            },
            Err(error) => RepoSyncEvent {
                request_id: request_id_for_task,
                repo_id: repo_id_for_task,
                status: "error".to_string(),
                repo: None,
                error: Some(format!("修复仓库任务执行失败: {}", error)),
                recovery_action: None,
                sync_action: None,
            },
        };

        let _ = app.emit(REPO_SYNC_PROGRESS_EVENT, payload);
    });

    Ok(())
}
