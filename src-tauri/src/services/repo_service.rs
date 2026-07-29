//! 仓库管理服务，负责远程副本与用户本地仓库的安全生命周期。

use rusqlite::Connection;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::commands::repo::ImportableSkill;
use crate::error::SkillerError;
use crate::models::repo::{CreateRepoRequest, Repo, RepoSyncAction, RepoType, UpdateRepoRequest};
use crate::models::skill::{CreateSkillRequest, SourceMetadata};
use crate::services::skill_service;
use crate::utils::markdown::parse_skill_markdown;

/// 仓库刷新结果，包含远程修复动作与实际同步分支。
#[derive(Debug, Clone)]
pub struct RepoRefreshResult {
    pub repo: Repo,
    pub recovered_by_reclone: bool,
    pub sync_action: RepoSyncAction,
}

fn build_git_auth_config(
    auth_method: Option<&str>,
    username: Option<&str>,
    token: Option<&str>,
    ssh_key: Option<&str>,
) -> crate::utils::git::GitAuthConfig {
    crate::utils::git::GitAuthConfig {
        auth_method: auth_method.map(str::to_string),
        username: username.map(str::to_string),
        token: token.map(str::to_string),
        ssh_key: ssh_key.map(str::to_string),
    }
}

fn normalize_skill_relative_path(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.trim_matches('/').to_string())
        .filter(|value| !value.is_empty())
}

/// 将数据库文本映射为仓库来源，未知旧值按远程仓库兼容处理。
fn repo_type_from_db(value: String) -> RepoType {
    if value == "local" {
        RepoType::Local
    } else {
        RepoType::Remote
    }
}

/// 将本地仓库路径转换为平台稳定的绝对唯一值。
fn normalize_local_repo_path(local_path: &Path) -> Result<String, SkillerError> {
    let canonical = local_path.canonicalize().map_err(|error| {
        SkillerError::ValidationError(format!(
            "Local repository path is unavailable: {} ({error})",
            local_path.display()
        ))
    })?;
    let normalized = canonical.to_string_lossy().replace('\\', "/");

    #[cfg(windows)]
    let normalized = normalized.to_lowercase();

    Ok(normalized)
}

/// 校验本地路径并读取不会修改工作区的 Git 状态。
fn validate_local_repo(
    local_path: &Path,
) -> Result<crate::utils::git::GitRepositoryState, SkillerError> {
    let metadata = fs::metadata(local_path).map_err(|error| {
        let message = match error.kind() {
            std::io::ErrorKind::NotFound => "Local repository directory does not exist",
            std::io::ErrorKind::PermissionDenied => "Local repository directory is not accessible",
            _ => "Local repository directory is unavailable",
        };
        SkillerError::ValidationError(format!("{message}: {} ({error})", local_path.display()))
    })?;
    if !metadata.is_dir() {
        return Err(SkillerError::ValidationError(format!(
            "Selected local repository path is not a directory: {}",
            local_path.display()
        )));
    }

    // 单独读取 Git 元数据，以区分不存在与权限不足。
    let git_metadata_path = local_path.join(".git");
    fs::metadata(&git_metadata_path).map_err(|error| {
        let message = match error.kind() {
            std::io::ErrorKind::NotFound => "Selected path is not a Git repository",
            std::io::ErrorKind::PermissionDenied => "Git metadata is not accessible",
            _ => "Git metadata is unavailable",
        };
        SkillerError::ValidationError(format!("{message}: {} ({error})", local_path.display()))
    })?;

    crate::utils::git::inspect_repository_state(local_path)
}

fn is_repo_checkout_usable(local_path: &Path) -> bool {
    local_path.exists() && local_path.is_dir() && local_path.join(".git").exists()
}

fn remove_path_if_exists(path: &Path) -> Result<(), SkillerError> {
    if !path.exists() {
        return Ok(());
    }

    if path.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }

    Ok(())
}

fn recreate_repo_checkout(
    repo: &Repo,
    local_path: &Path,
    auth_config: &crate::utils::git::GitAuthConfig,
) -> Result<(), SkillerError> {
    // 用户本地目录永远不能进入删除并重新克隆的远程修复流程。
    if repo.repo_type == RepoType::Local {
        return Err(SkillerError::ValidationError(
            "Local repositories cannot be re-cloned by Skiller".to_string(),
        ));
    }
    remove_path_if_exists(local_path)?;

    if let Some(parent) = local_path.parent() {
        fs::create_dir_all(parent)?;
    }

    crate::utils::git::clone_repo_with_auth(
        &repo.url,
        Some(&repo.branch),
        local_path,
        auth_config,
        None,
    )
}

/// 查询全部仓库并映射来源类型。
pub fn get_repos(conn: &Connection) -> Result<Vec<Repo>, SkillerError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, url, local_path, branch, last_sync, is_builtin, created_at, updated_at,
                description, skill_relative_path, auth_method, username, token, ssh_key, repo_type
         FROM repos",
    )?;

    let repos = stmt.query_map([], |row| {
        Ok(Repo {
            id: row.get(0)?,
            name: row.get(1)?,
            url: row.get(2)?,
            local_path: row.get(3)?,
            branch: row.get(4)?,
            last_sync: row.get(5)?,
            is_builtin: row.get::<_, i32>(6)? != 0,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
            description: row.get(9)?,
            skill_relative_path: row.get(10)?,
            auth_method: row.get(11)?,
            username: row.get(12)?,
            token: row.get(13)?,
            ssh_key: row.get(14)?,
            repo_type: repo_type_from_db(row.get(15)?),
        })
    })?;

    let mut result = Vec::new();
    for repo in repos {
        result.push(repo?);
    }

    Ok(result)
}

/// 按仓库来源添加远程副本或直接纳管本地目录，并持续上报进度。
pub fn add_repo_with_progress<F: FnMut(String)>(
    conn: &Connection,
    request: CreateRepoRequest,
    mut on_progress: F,
) -> Result<Repo, SkillerError> {
    match request.repo_type {
        RepoType::Remote => add_remote_repo_with_progress(conn, request, &mut on_progress),
        RepoType::Local => add_local_repo_with_progress(conn, request, &mut on_progress),
    }
}

/// 克隆远程仓库并建立初始 Skill 索引。
fn add_remote_repo_with_progress<F: FnMut(String)>(
    conn: &Connection,
    request: CreateRepoRequest,
    on_progress: &mut F,
) -> Result<Repo, SkillerError> {
    let id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let local_path = get_repo_storage_path(&id);
    let url = request
        .url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| SkillerError::ValidationError("Repository URL is required".to_string()))?
        .to_string();
    let branch = request
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("main")
        .to_string();

    if let Some(parent) = local_path.parent() {
        fs::create_dir_all(parent)?;
    }

    on_progress(format!("Cloning {url} ..."));

    let auth_config = build_git_auth_config(
        request.auth_method.as_deref(),
        request.username.as_deref(),
        request.token.as_deref(),
        request.ssh_key.as_deref(),
    );

    let mut progress_callback = |line: String| {
        on_progress(line);
    };

    crate::utils::git::clone_repo_with_auth(
        &url,
        Some(&branch),
        &local_path,
        &auth_config,
        Some(&mut progress_callback),
    )?;

    on_progress("Clone complete, saving to database...".to_string());

    let description = request.description.clone();
    let skill_relative_path = normalize_skill_relative_path(request.skill_relative_path.as_deref());
    let auth_method = request
        .auth_method
        .clone()
        .unwrap_or_else(|| "ssh".to_string());
    let username = request.username.clone();
    let token = request.token.clone();
    let ssh_key = request.ssh_key.clone();

    conn.execute(
        "INSERT INTO repos (
            id, name, url, local_path, branch, last_sync, is_builtin, created_at, updated_at,
            description, skill_relative_path, auth_method, username, token, ssh_key, repo_type
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 'remote')",
        rusqlite::params![
            id,
            request.name,
            url,
            local_path.to_string_lossy(),
            branch,
            now,
            now,
            now,
            description,
            skill_relative_path,
            auth_method,
            username,
            token,
            ssh_key
        ],
    )?;

    let repo = get_repo_by_id(conn, &id)?;

    on_progress("Scanning skills...".to_string());
    let discovered = discover_repo_skills(&repo)?;
    let skills_count = discovered.len();
    replace_repo_skills(conn, &repo, discovered)?;
    on_progress(format!("Done. Found {} skill(s).", skills_count));

    Ok(repo)
}

/// 校验并直接纳管用户已有的本地 Git 仓库。
fn add_local_repo_with_progress<F: FnMut(String)>(
    conn: &Connection,
    request: CreateRepoRequest,
    on_progress: &mut F,
) -> Result<Repo, SkillerError> {
    let requested_path = request
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            SkillerError::ValidationError("Local repository path is required".to_string())
        })?;
    let local_path = PathBuf::from(requested_path);
    let state = validate_local_repo(&local_path)?;
    let normalized_local_path = normalize_local_repo_path(&local_path)?;
    let duplicate_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM repos WHERE normalized_local_path = ?1)",
        rusqlite::params![&normalized_local_path],
        |row| row.get(0),
    )?;
    if duplicate_exists {
        return Err(SkillerError::ValidationError(
            "This local repository has already been added".to_string(),
        ));
    }

    let id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let repo = Repo {
        id: id.clone(),
        name: request.name,
        url: state.remote_url.unwrap_or_default(),
        local_path: Some(local_path.to_string_lossy().to_string()),
        branch: state.branch,
        last_sync: Some(now.clone()),
        is_builtin: false,
        created_at: now.clone(),
        updated_at: now,
        description: request.description,
        skill_relative_path: normalize_skill_relative_path(request.skill_relative_path.as_deref()),
        auth_method: None,
        username: None,
        token: None,
        ssh_key: None,
        repo_type: RepoType::Local,
    };
    on_progress("Scanning local repository skills...".to_string());
    let discovered = discover_repo_skills(&repo)?;
    let skills_count = discovered.len();
    let tx = conn.unchecked_transaction()?;
    insert_repo(&tx, &repo, Some(&normalized_local_path))?;
    create_discovered_skills(&tx, discovered)?;
    tx.commit()?;
    on_progress(format!("Done. Found {} skill(s).", skills_count));
    get_repo_by_id(conn, &id)
}

/// 无进度回调地添加仓库，供内部调用和测试复用。
pub fn add_repo(conn: &Connection, request: CreateRepoRequest) -> Result<Repo, SkillerError> {
    add_repo_with_progress(conn, request, |_| {})
}

/// 更新仓库可编辑元数据，不允许切换来源或替换本地路径。
pub fn update_repo(conn: &Connection, request: UpdateRepoRequest) -> Result<Repo, SkillerError> {
    let now = chrono::Utc::now().to_rfc3339();

    let mut updates: Vec<String> = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

    if let Some(name) = &request.name {
        updates.push("name = ?".to_string());
        params.push(Box::new(name.clone()));
    }

    if let Some(description) = &request.description {
        updates.push("description = ?".to_string());
        params.push(Box::new(description.clone()));
    }

    if let Some(skill_relative_path) = &request.skill_relative_path {
        updates.push("skill_relative_path = ?".to_string());
        params.push(Box::new(normalize_skill_relative_path(Some(
            skill_relative_path.as_str(),
        ))));
    }

    if let Some(branch) = &request.branch {
        updates.push("branch = ?".to_string());
        params.push(Box::new(branch.clone()));
    }

    if let Some(auth_method) = &request.auth_method {
        updates.push("auth_method = ?".to_string());
        params.push(Box::new(auth_method.clone()));
    }

    if let Some(username) = &request.username {
        updates.push("username = ?".to_string());
        params.push(Box::new(username.clone()));
    }

    if let Some(token) = &request.token {
        updates.push("token = ?".to_string());
        params.push(Box::new(token.clone()));
    }

    if let Some(ssh_key) = &request.ssh_key {
        updates.push("ssh_key = ?".to_string());
        params.push(Box::new(ssh_key.clone()));
    }

    if updates.is_empty() {
        return get_repo_by_id(conn, &request.id);
    }

    updates.push("updated_at = ?".to_string());
    params.push(Box::new(now));
    params.push(Box::new(request.id.clone()));

    let sql = format!("UPDATE repos SET {} WHERE id = ?", updates.join(", "));

    let params_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();

    conn.execute(&sql, params_refs.as_slice())?;

    get_repo_by_id(conn, &request.id)
}

/// 按仓库来源执行远程刷新或本地安全刷新。
pub fn refresh_repo(conn: &Connection, id: &str) -> Result<RepoRefreshResult, SkillerError> {
    let mut repo = get_repo_by_id(conn, id)?;
    let now = chrono::Utc::now().to_rfc3339();

    let local_path = match &repo.local_path {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ if repo.repo_type == RepoType::Remote => {
            let generated_path = get_repo_storage_path(&repo.id);
            conn.execute(
                "UPDATE repos SET local_path = ?1 WHERE id = ?2",
                rusqlite::params![generated_path.to_string_lossy(), &repo.id],
            )?;
            repo.local_path = Some(generated_path.to_string_lossy().to_string());
            generated_path
        }
        _ => {
            return Err(SkillerError::ValidationError(
                "Local repository path is missing".to_string(),
            ))
        }
    };

    let auth_config = build_git_auth_config(
        repo.auth_method.as_deref(),
        repo.username.as_deref(),
        repo.token.as_deref(),
        repo.ssh_key.as_deref(),
    );

    let (recovered_by_reclone, sync_action) = match repo.repo_type {
        RepoType::Remote => {
            let recovered = if is_repo_checkout_usable(&local_path) {
                crate::utils::git::pull_repo(&local_path, &repo.branch, &auth_config)?;
                false
            } else {
                recreate_repo_checkout(&repo, &local_path, &auth_config)?;
                true
            };
            (recovered, RepoSyncAction::PulledAndScanned)
        }
        RepoType::Local => {
            let state = validate_local_repo(&local_path)?;
            // 刷新时以 Git 当前状态覆盖添加时保存的展示元数据。
            repo.branch = state.branch.clone();
            repo.url = state.remote_url.clone().unwrap_or_default();
            if !state.is_worktree_clean {
                // 脏工作区只扫描，绝不 stash、切换分支或拉取。
                (false, RepoSyncAction::ScannedOnlyDirtyWorktree)
            } else if state.upstream.is_none() {
                (false, RepoSyncAction::ScannedOnlyNoUpstream)
            } else {
                crate::utils::git::pull_current_upstream_ff_only(&local_path, &auth_config)?;
                (false, RepoSyncAction::PulledAndScanned)
            }
        }
    };
    let discovered = discover_repo_skills(&repo)?;
    replace_repo_skills_and_mark_synced(conn, &repo, discovered, &now)?;

    let updated_repo = get_repo_by_id(conn, id)?;
    Ok(RepoRefreshResult {
        repo: updated_repo,
        recovered_by_reclone,
        sync_action,
    })
}

/// 删除仓库记录与关联索引，不执行任何文件系统删除。
pub fn delete_repo(conn: &Connection, id: &str) -> Result<(), SkillerError> {
    let tx = conn.unchecked_transaction()?;
    delete_repo_skills(&tx, id)?;
    tx.execute("DELETE FROM repos WHERE id = ?1", rusqlite::params![id])?;
    tx.commit()?;
    Ok(())
}

/// 计算远程仓库在 Skiller 管理目录中的存储位置。
fn get_repo_storage_path(repo_id: &str) -> PathBuf {
    let home = dirs::home_dir().expect("Unable to get home directory");
    home.join(".skiller").join("repos").join(repo_id)
}

/// 删除仓库关联的数据库 Skill 记录，不触碰仓库内文件。
fn delete_repo_skills(conn: &Connection, repo_id: &str) -> Result<(), SkillerError> {
    let skills = skill_service::get_skills_by_repo_id(conn, repo_id)?;

    for skill in skills {
        skill_service::delete_skill(conn, &skill.id)?;
    }

    Ok(())
}

/// 插入仓库记录，并可选保存规范化本地路径。
fn insert_repo(
    conn: &Connection,
    repo: &Repo,
    normalized_local_path: Option<&str>,
) -> Result<(), SkillerError> {
    conn.execute(
        "INSERT INTO repos (
            id, name, url, local_path, branch, last_sync, is_builtin, created_at, updated_at,
            description, skill_relative_path, auth_method, username, token, ssh_key, repo_type,
            normalized_local_path
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        rusqlite::params![
            repo.id,
            repo.name,
            repo.url,
            repo.local_path,
            repo.branch,
            repo.last_sync,
            repo.is_builtin,
            repo.created_at,
            repo.updated_at,
            repo.description,
            repo.skill_relative_path,
            repo.auth_method,
            repo.username,
            repo.token,
            repo.ssh_key,
            match repo.repo_type {
                RepoType::Remote => "remote",
                RepoType::Local => "local",
            },
            normalized_local_path,
        ],
    )?;
    Ok(())
}

/// 按 ID 查询单个仓库。
fn get_repo_by_id(conn: &Connection, id: &str) -> Result<Repo, SkillerError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, url, local_path, branch, last_sync, is_builtin, created_at, updated_at,
                description, skill_relative_path, auth_method, username, token, ssh_key, repo_type
         FROM repos WHERE id = ?1",
    )?;

    stmt.query_row(rusqlite::params![id], |row| {
        Ok(Repo {
            id: row.get(0)?,
            name: row.get(1)?,
            url: row.get(2)?,
            local_path: row.get(3)?,
            branch: row.get(4)?,
            last_sync: row.get(5)?,
            is_builtin: row.get::<_, i32>(6)? != 0,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
            description: row.get(9)?,
            skill_relative_path: row.get(10)?,
            auth_method: row.get(11)?,
            username: row.get(12)?,
            token: row.get(13)?,
            ssh_key: row.get(14)?,
            repo_type: repo_type_from_db(row.get(15)?),
        })
    })
    .map_err(|_| SkillerError::RepoNotFound(id.to_string()))
}

/// 计算 Skill 目录优先级，约定的 skills 目录优先，仓库根目录仅作为兜底。
fn skill_directory_priority(scan_base: &Path, skill_dir: &Path) -> u8 {
    let relative = match skill_dir.strip_prefix(scan_base) {
        Ok(relative) => relative,
        Err(_) => return 3,
    };

    if relative.as_os_str().is_empty() {
        return 2;
    }

    if relative
        .components()
        .next()
        .is_some_and(|component| component.as_os_str() == "skills")
    {
        return 0;
    }

    1
}

/// 扫描仓库并构造待写入的 Skill 请求，不提前修改数据库。
fn discover_repo_skills(repo: &Repo) -> Result<Vec<CreateSkillRequest>, SkillerError> {
    let local_path = match &repo.local_path {
        Some(path) => PathBuf::from(path),
        None => return Ok(Vec::new()),
    };

    let skill_relative_path = repo
        .skill_relative_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let scan_base_path = if let Some(relative_path) = skill_relative_path {
        local_path.join(relative_path)
    } else {
        local_path.clone()
    };

    if !scan_base_path.exists() {
        return Err(SkillerError::ValidationError(format!(
            "Skill directory does not exist: {}",
            scan_base_path.display()
        )));
    }

    if !scan_base_path.is_dir() {
        return Err(SkillerError::ValidationError(format!(
            "Skill path is not a directory: {}",
            scan_base_path.display()
        )));
    }

    let mut found_skill_dirs: Vec<PathBuf> = Vec::new();

    if scan_base_path.join("SKILL.md").exists() {
        found_skill_dirs.push(scan_base_path.clone());
    }

    find_all_skill_directories(&scan_base_path, &mut found_skill_dirs, 0)?;
    found_skill_dirs.sort_by(|left, right| {
        skill_directory_priority(&scan_base_path, left)
            .cmp(&skill_directory_priority(&scan_base_path, right))
            .then_with(|| left.cmp(right))
    });

    let mut discovered = Vec::new();
    let mut discovered_names = HashSet::new();

    for skill_dir in found_skill_dirs {
        let skill_name = skill_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        let skill_md = skill_dir.join("SKILL.md");

        if !skill_md.exists() {
            continue;
        }

        match parse_skill_markdown(&skill_md) {
            Ok((name, description)) => {
                let final_name = name.unwrap_or_else(|| skill_name.clone());

                let sanitized_name = final_name
                    .trim()
                    .lines()
                    .next()
                    .unwrap_or(&skill_name)
                    .to_string();

                let final_name = if sanitized_name.is_empty() {
                    skill_name.clone()
                } else {
                    sanitized_name
                };

                // 同名 Skill 只保留优先级更高的目录，避免根目录覆盖 skills/ 下的实际 Skill。
                if discovered_names.insert(final_name.clone()) {
                    discovered.push(CreateSkillRequest {
                        name: final_name,
                        description,
                        file_path: skill_md.to_string_lossy().to_string(),
                        source: "repository".to_string(),
                        source_metadata: Some(SourceMetadata::Repository {
                            repo_id: repo.id.clone(),
                        }),
                        repo_id: Some(repo.id.clone()),
                        tags: vec![],
                    });
                }
            }
            Err(e) => {
                eprintln!("Warning: Failed to parse {}: {}", skill_md.display(), e);
            }
        }
    }

    Ok(discovered)
}

/// 在单个事务内用新扫描结果替换仓库 Skill 索引。
fn replace_repo_skills(
    conn: &Connection,
    repo: &Repo,
    discovered: Vec<CreateSkillRequest>,
) -> Result<(), SkillerError> {
    let tx = conn.unchecked_transaction()?;
    delete_repo_skills(&tx, &repo.id)?;
    create_discovered_skills(&tx, discovered)?;
    tx.commit()?;
    Ok(())
}

/// 在同一事务中替换 Skill 索引并保存本次刷新读取到的仓库元数据。
fn replace_repo_skills_and_mark_synced(
    conn: &Connection,
    repo: &Repo,
    discovered: Vec<CreateSkillRequest>,
    synced_at: &str,
) -> Result<(), SkillerError> {
    let tx = conn.unchecked_transaction()?;
    delete_repo_skills(&tx, &repo.id)?;
    create_discovered_skills(&tx, discovered)?;

    if repo.repo_type == RepoType::Local {
        // 本地仓库的分支和远程地址可能在 Skiller 外部发生变化。
        tx.execute(
            "UPDATE repos SET url = ?1, branch = ?2, last_sync = ?3, updated_at = ?4 WHERE id = ?5",
            rusqlite::params![repo.url, repo.branch, synced_at, synced_at, repo.id],
        )?;
    } else {
        tx.execute(
            "UPDATE repos SET last_sync = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![synced_at, synced_at, repo.id],
        )?;
    }

    tx.commit()?;
    Ok(())
}

/// 将完整扫描结果写入当前数据库连接或事务。
fn create_discovered_skills(
    conn: &Connection,
    discovered: Vec<CreateSkillRequest>,
) -> Result<(), SkillerError> {
    for request in discovered {
        skill_service::create_skill(conn, request)?;
    }
    Ok(())
}

/// 扫描并事务化替换仓库 Skill，保留旧测试与内部调用入口。
#[cfg(test)]
fn scan_and_create_skills(conn: &Connection, repo: &Repo) -> Result<usize, SkillerError> {
    let discovered = discover_repo_skills(repo)?;
    let count = discovered.len();
    replace_repo_skills(conn, repo, discovered)?;
    Ok(count)
}

const MAX_SCAN_DEPTH: usize = 5;

/// 递归发现 Skill 目录，并将目录读取失败返回给刷新事务。
fn find_all_skill_directories(
    base: &Path,
    results: &mut Vec<PathBuf>,
    depth: usize,
) -> Result<(), SkillerError> {
    if depth > MAX_SCAN_DEPTH {
        return Ok(());
    }

    let skip_dirs = [
        "node_modules",
        ".git",
        "target",
        "dist",
        "build",
        ".next",
        ".nuxt",
        "vendor",
        "__pycache__",
        ".venv",
        "venv",
        "Cargo.lock",
    ];

    for entry in fs::read_dir(base)? {
        let path = entry?.path();

        if path.is_file() {
            continue;
        }

        let dir_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");

        if skip_dirs.contains(&dir_name) {
            continue;
        }

        if path.join("SKILL.md").exists() {
            results.push(path.clone());
            continue;
        }

        find_all_skill_directories(&path, results, depth + 1)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! 仓库扫描、本地纳管与刷新安全测试。

    use super::*;
    use crate::db::connection::create_test_connection;
    use crate::services::skill_service;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// 创建测试使用的唯一临时目录。
    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let unique_id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_nanos();

        let dir = std::env::temp_dir().join(format!("skiller-{prefix}-{unique_id}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// 构造测试仓库实体。
    fn create_repo(local_path: &Path, skill_relative_path: Option<&str>) -> Repo {
        Repo {
            id: "repo-1".to_string(),
            name: "Test Repo".to_string(),
            url: "https://example.com/repo.git".to_string(),
            local_path: Some(local_path.to_string_lossy().to_string()),
            branch: "main".to_string(),
            last_sync: None,
            is_builtin: false,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            description: None,
            skill_relative_path: skill_relative_path.map(str::to_string),
            auth_method: None,
            username: None,
            token: None,
            ssh_key: None,
            repo_type: RepoType::Remote,
        }
    }

    /// 向测试数据库插入仓库记录。
    fn insert_repo(conn: &Connection, repo: &Repo) {
        conn.execute(
            "INSERT INTO repos (
                id, name, url, local_path, branch, last_sync, is_builtin, created_at, updated_at,
                description, skill_relative_path, auth_method, username, token, ssh_key, repo_type
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            rusqlite::params![
                repo.id,
                repo.name,
                repo.url,
                repo.local_path,
                repo.branch,
                repo.last_sync,
                repo.is_builtin,
                repo.created_at,
                repo.updated_at,
                repo.description,
                repo.skill_relative_path,
                repo.auth_method,
                repo.username,
                repo.token,
                repo.ssh_key,
                match repo.repo_type {
                    RepoType::Remote => "remote",
                    RepoType::Local => "local",
                },
            ],
        )
        .expect("insert repo");
    }

    /// 初始化带首个提交的本地 Git 仓库。
    fn init_local_git_repo(prefix: &str) -> PathBuf {
        let repo_dir = unique_temp_dir(prefix);
        for args in [
            vec!["init"],
            vec!["config", "user.email", "test@example.com"],
            vec!["config", "user.name", "Skiller Test"],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .status()
                .expect("run git setup")
                .success());
        }
        fs::write(repo_dir.join("README.md"), "initial\n").expect("write initial file");
        assert!(Command::new("git")
            .args(["add", "README.md"])
            .current_dir(&repo_dir)
            .status()
            .expect("git add")
            .success());
        assert!(Command::new("git")
            .args(["commit", "-m", "initial"])
            .current_dir(&repo_dir)
            .status()
            .expect("git commit")
            .success());
        repo_dir
    }

    /// 构造本地仓库添加请求。
    fn create_local_repo_request(name: &str, local_path: &Path) -> CreateRepoRequest {
        CreateRepoRequest {
            name: name.to_string(),
            repo_type: RepoType::Local,
            url: None,
            local_path: Some(local_path.to_string_lossy().to_string()),
            branch: None,
            description: None,
            skill_relative_path: None,
            auth_method: None,
            username: None,
            token: None,
            ssh_key: None,
        }
    }

    #[test]
    fn scan_and_create_skills_finds_skills_in_both_root_and_skills_directory() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-scan-skills");
        let root_skill_dir = repo_dir.join("root-skill");
        let nested_skill_dir = repo_dir.join("skills").join("nested-skill");

        fs::create_dir_all(&root_skill_dir).expect("create root skill dir");
        fs::create_dir_all(&nested_skill_dir).expect("create nested skill dir");
        fs::write(
            root_skill_dir.join("SKILL.md"),
            "---\nname: Root Skill\n---\n",
        )
        .expect("write root skill");
        fs::write(
            nested_skill_dir.join("SKILL.md"),
            "---\nname: Nested Skill\n---\n",
        )
        .expect("write nested skill");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 2);
        assert_eq!(skills.len(), 2);

        let skill_names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert!(skill_names.contains(&"Root Skill"));
        assert!(skill_names.contains(&"Nested Skill"));

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    /// 验证同名 Skill 同时存在于仓库根目录和 skills/ 时，优先使用 skills/ 下的目录。
    #[test]
    fn scan_and_create_skills_prefers_skills_directory_for_duplicate_name() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-prefer-skills-directory");
        let nested_skill_dir = repo_dir.join("skills").join("same-name-skill");

        fs::create_dir_all(&nested_skill_dir).expect("create nested skill directory");
        fs::write(
            repo_dir.join("SKILL.md"),
            "---\nname: Same Name Skill\ndescription: root fallback\n---\n",
        )
        .expect("write root skill");
        fs::write(
            nested_skill_dir.join("SKILL.md"),
            "---\nname: Same Name Skill\ndescription: preferred skill\n---\n",
        )
        .expect("write nested skill");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 1);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Same Name Skill");
        assert_eq!(skills[0].description.as_deref(), Some("preferred skill"));
        assert_eq!(skills[0].file_path, nested_skill_dir.join("SKILL.md").to_string_lossy());

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn scan_and_create_skills_finds_skill_at_repo_root() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-root-skill");

        fs::write(repo_dir.join("SKILL.md"), "---\nname: Root Skill\n---\n")
            .expect("write root skill");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 1);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Root Skill");

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn scan_and_create_skills_finds_skills_in_claude_skills_directory() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-claude-skills");
        let skill_dir = repo_dir.join(".claude").join("skills").join("my-skill");

        fs::create_dir_all(&skill_dir).expect("create skill dir");
        fs::write(skill_dir.join("SKILL.md"), "---\nname: Claude Skill\n---\n")
            .expect("write skill");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 1);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Claude Skill");

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn scan_and_create_skills_finds_skills_in_opencode_skills_directory() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-opencode-skills");
        let skill_dir = repo_dir.join(".opencode").join("skills").join("my-skill");

        fs::create_dir_all(&skill_dir).expect("create skill dir");
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: OpenCode Skill\n---\n",
        )
        .expect("write skill");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 1);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "OpenCode Skill");

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn scan_and_create_skills_finds_multiple_skills_in_various_locations() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-multi-skills");

        let skill1_dir = repo_dir.join("skills").join("skill1");
        let skill2_dir = repo_dir.join(".claude").join("skills").join("skill2");
        let skill3_dir = repo_dir.join(".opencode").join("skills").join("skill3");

        fs::create_dir_all(&skill1_dir).expect("create skill1 dir");
        fs::create_dir_all(&skill2_dir).expect("create skill2 dir");
        fs::create_dir_all(&skill3_dir).expect("create skill3 dir");

        fs::write(skill1_dir.join("SKILL.md"), "---\nname: Skill One\n---\n")
            .expect("write skill1");
        fs::write(skill2_dir.join("SKILL.md"), "---\nname: Skill Two\n---\n")
            .expect("write skill2");
        fs::write(skill3_dir.join("SKILL.md"), "---\nname: Skill Three\n---\n")
            .expect("write skill3");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 3);
        assert_eq!(skills.len(), 3);

        let skill_names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert!(skill_names.contains(&"Skill One"));
        assert!(skill_names.contains(&"Skill Two"));
        assert!(skill_names.contains(&"Skill Three"));

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn scan_and_create_skills_skips_node_modules_and_hidden_dirs() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-skip-dirs");

        let node_modules_skill = repo_dir.join("node_modules").join("fake-skill");
        let skill_dir = repo_dir.join("skills").join("real-skill");

        fs::create_dir_all(&node_modules_skill).expect("create node_modules skill");
        fs::create_dir_all(&skill_dir).expect("create real skill");

        fs::write(
            node_modules_skill.join("SKILL.md"),
            "---\nname: Fake Skill\n---\n",
        )
        .expect("write fake skill");
        fs::write(skill_dir.join("SKILL.md"), "---\nname: Real Skill\n---\n")
            .expect("write real skill");

        let repo = create_repo(&repo_dir, None);
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 1);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Real Skill");

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn scan_and_create_skills_respects_skill_relative_path_config() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = unique_temp_dir("repo-relative-path");

        let skill1_dir = repo_dir.join("packages").join("skill1");
        let skill2_dir = repo_dir.join("skills").join("skill2");

        fs::create_dir_all(&skill1_dir).expect("create skill1 dir");
        fs::create_dir_all(&skill2_dir).expect("create skill2 dir");

        fs::write(
            skill1_dir.join("SKILL.md"),
            "---\nname: Package Skill\n---\n",
        )
        .expect("write skill1");
        fs::write(
            skill2_dir.join("SKILL.md"),
            "---\nname: Skills Dir Skill\n---\n",
        )
        .expect("write skill2");

        let repo = create_repo(&repo_dir, Some("packages"));
        insert_repo(&conn, &repo);

        let created = scan_and_create_skills(&conn, &repo).expect("scan repo skills");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load repo skills");

        assert_eq!(created, 1);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Package Skill");

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn repo_checkout_is_not_usable_when_directory_is_missing() {
        let repo_dir = std::env::temp_dir().join(format!(
            "skiller-missing-repo-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before unix epoch")
                .as_nanos()
        ));

        assert!(!is_repo_checkout_usable(&repo_dir));
    }

    #[test]
    fn repo_checkout_is_not_usable_without_git_metadata() {
        let repo_dir = unique_temp_dir("repo-no-git-metadata");

        assert!(!is_repo_checkout_usable(&repo_dir));

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    #[test]
    fn repo_checkout_is_usable_with_git_metadata_directory() {
        let repo_dir = unique_temp_dir("repo-with-git-metadata");
        fs::create_dir_all(repo_dir.join(".git")).expect("create git dir");

        assert!(is_repo_checkout_usable(&repo_dir));

        fs::remove_dir_all(&repo_dir).expect("cleanup temp dir");
    }

    /// 验证有效本地 Git 仓库可以直接纳管并扫描 Skill。
    #[test]
    fn add_local_repo_references_existing_directory_and_scans_skills() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-add");
        let skill_dir = repo_dir.join("skills").join("local-skill");
        fs::create_dir_all(&skill_dir).expect("create skill directory");
        fs::write(skill_dir.join("SKILL.md"), "---\nname: Local Skill\n---\n")
            .expect("write skill");
        let repo = add_repo(&conn, create_local_repo_request("Local Repo", &repo_dir))
            .expect("add local repo");
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load local repo skills");
        let expected_path = repo_dir.to_string_lossy().to_string();
        assert_eq!(repo.repo_type, RepoType::Local);
        assert_eq!(repo.local_path.as_deref(), Some(expected_path.as_str()));
        assert_eq!(skills.len(), 1);
        assert!(repo_dir.exists());
        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }

    /// 验证同一规范化本地路径不能重复添加。
    #[test]
    fn add_local_repo_rejects_duplicate_normalized_path() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-duplicate");
        add_repo(&conn, create_local_repo_request("Local Repo 1", &repo_dir))
            .expect("add first local repo");
        let duplicate = add_repo(
            &conn,
            create_local_repo_request("Local Repo 2", &repo_dir.join(".")),
        );
        assert!(matches!(duplicate, Err(SkillerError::ValidationError(_))));
        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }

    /// 验证普通文件会被明确识别为非目录，而不是误报为路径不存在。
    #[test]
    fn validate_local_repo_reports_regular_file_as_not_directory() {
        let parent = unique_temp_dir("local-file-validation");
        let file_path = parent.join("repository.txt");
        fs::write(&file_path, "not a directory\n").expect("write regular file");

        let error = validate_local_repo(&file_path).expect_err("reject regular file");
        assert!(error.to_string().contains("not a directory"));

        fs::remove_dir_all(parent).expect("cleanup temp directory");
    }

    /// 验证脏工作区刷新只扫描且不改变本地文件和分支。
    #[test]
    fn refresh_local_repo_with_changes_skips_pull_and_preserves_worktree() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-dirty-refresh");
        let skill_dir = repo_dir.join("skills").join("dirty-skill");
        fs::create_dir_all(&skill_dir).expect("create skill directory");
        let skill_path = skill_dir.join("SKILL.md");
        fs::write(&skill_path, "---\nname: Dirty Skill\n---\n").expect("write dirty skill");
        let repo = add_repo(&conn, create_local_repo_request("Dirty Repo", &repo_dir))
            .expect("add local repo");
        let branch_before = crate::utils::git::inspect_repository_state(&repo_dir)
            .expect("inspect before refresh")
            .branch;
        let result = refresh_repo(&conn, &repo.id).expect("refresh dirty local repo");
        let branch_after = crate::utils::git::inspect_repository_state(&repo_dir)
            .expect("inspect after refresh")
            .branch;
        assert_eq!(result.sync_action, RepoSyncAction::ScannedOnlyDirtyWorktree);
        assert_eq!(branch_before, branch_after);
        assert_eq!(
            fs::read_to_string(&skill_path).expect("read preserved skill"),
            "---\nname: Dirty Skill\n---\n"
        );
        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }

    /// 验证干净但无上游的本地仓库只扫描本地内容。
    #[test]
    fn refresh_clean_local_repo_without_upstream_scans_only() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-no-upstream");
        let skill_dir = repo_dir.join("skills").join("committed-skill");
        fs::create_dir_all(&skill_dir).expect("create skill directory");
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: Committed Skill\n---\n",
        )
        .expect("write skill");
        assert!(Command::new("git")
            .args(["add", "."])
            .current_dir(&repo_dir)
            .status()
            .expect("git add skill")
            .success());
        assert!(Command::new("git")
            .args(["commit", "-m", "add skill"])
            .current_dir(&repo_dir)
            .status()
            .expect("git commit skill")
            .success());
        let repo = add_repo(&conn, create_local_repo_request("No Upstream", &repo_dir))
            .expect("add local repo");
        let result = refresh_repo(&conn, &repo.id).expect("refresh local repo");
        assert_eq!(result.sync_action, RepoSyncAction::ScannedOnlyNoUpstream);
        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }

    /// 验证刷新会同步外部变更后的当前分支和远程地址。
    #[test]
    fn refresh_local_repo_updates_current_branch_and_remote_url() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-metadata-refresh");
        let repo = add_repo(&conn, create_local_repo_request("Metadata Repo", &repo_dir))
            .expect("add local repo");

        assert!(Command::new("git")
            .args(["branch", "-M", "refreshed-branch"])
            .current_dir(&repo_dir)
            .status()
            .expect("rename branch")
            .success());
        assert!(Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://example.com/refreshed.git"
            ])
            .current_dir(&repo_dir)
            .status()
            .expect("add remote")
            .success());

        let result = refresh_repo(&conn, &repo.id).expect("refresh local repo");
        assert_eq!(result.repo.branch, "refreshed-branch");
        assert_eq!(result.repo.url, "https://example.com/refreshed.git");

        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }

    /// 验证删除本地仓库只移除数据库记录，不删除用户目录。
    #[test]
    fn delete_local_repo_preserves_user_directory() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-delete");
        let repo = add_repo(&conn, create_local_repo_request("Delete Repo", &repo_dir))
            .expect("add local repo");
        delete_repo(&conn, &repo.id).expect("delete local repo record");
        assert!(repo_dir.exists());
        assert!(get_repo_by_id(&conn, &repo.id).is_err());
        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }

    /// 验证扫描失败时旧 Skill 索引保持不变。
    #[test]
    fn refresh_scan_failure_preserves_existing_skill_index() {
        let conn = create_test_connection().expect("create test db");
        let repo_dir = init_local_git_repo("local-scan-failure");
        let skill_dir = repo_dir.join("skills").join("stable-skill");
        fs::create_dir_all(&skill_dir).expect("create skill directory");
        fs::write(skill_dir.join("SKILL.md"), "---\nname: Stable Skill\n---\n")
            .expect("write skill");
        let repo = add_repo(&conn, create_local_repo_request("Stable Repo", &repo_dir))
            .expect("add local repo");
        conn.execute(
            "UPDATE repos SET skill_relative_path = 'missing-directory' WHERE id = ?1",
            rusqlite::params![repo.id],
        )
        .expect("set missing scan path");
        assert!(refresh_repo(&conn, &repo.id).is_err());
        let skills =
            skill_service::get_skills_by_repo_id(&conn, &repo.id).expect("load preserved skills");
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Stable Skill");
        fs::remove_dir_all(repo_dir).expect("cleanup local repo");
    }
}

/// 修复远程管理副本；本地仓库只执行安全刷新，绝不重新克隆。
pub fn repair_repo(conn: &Connection, id: &str) -> Result<RepoRefreshResult, SkillerError> {
    let repo = get_repo_by_id(conn, id)?;
    if repo.repo_type == RepoType::Local {
        return refresh_repo(conn, id);
    }
    let local_path = get_repo_storage_path(&repo.id);

    let auth_config = build_git_auth_config(
        repo.auth_method.as_deref(),
        repo.username.as_deref(),
        repo.token.as_deref(),
        repo.ssh_key.as_deref(),
    );

    recreate_repo_checkout(&repo, &local_path, &auth_config)?;

    conn.execute(
        "UPDATE repos SET local_path = ?1, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![
            local_path.to_string_lossy(),
            chrono::Utc::now().to_rfc3339(),
            id
        ],
    )?;

    let updated_repo = get_repo_by_id(conn, id)?;
    let discovered = discover_repo_skills(&updated_repo)?;
    replace_repo_skills(conn, &updated_repo, discovered)?;
    Ok(RepoRefreshResult {
        repo: updated_repo,
        recovered_by_reclone: true,
        sync_action: RepoSyncAction::PulledAndScanned,
    })
}

pub fn list_importable_skills(
    conn: &Connection,
    repo_id: &str,
) -> Result<Vec<ImportableSkill>, SkillerError> {
    let skills = skill_service::get_skills_by_repo_id(conn, repo_id)?;

    let importable_skills = skills
        .into_iter()
        .map(|skill| {
            let skill_dir = std::path::Path::new(&skill.file_path)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or(skill.file_path.clone());

            ImportableSkill {
                name: skill.name,
                path: skill_dir,
                description: skill.description,
            }
        })
        .collect();

    Ok(importable_skills)
}

pub fn get_repo_skill_count(conn: &Connection, repo_id: &str) -> Result<usize, SkillerError> {
    skill_service::get_skill_count_by_repo_id(conn, repo_id)
}

pub fn get_repo_skill_counts(
    conn: &Connection,
    repo_ids: &[String],
) -> Result<Vec<(String, usize)>, SkillerError> {
    let mut counts = Vec::with_capacity(repo_ids.len());

    for repo_id in repo_ids {
        counts.push((
            repo_id.clone(),
            skill_service::get_skill_count_by_repo_id(conn, repo_id)?,
        ));
    }

    Ok(counts)
}
