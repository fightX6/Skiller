//! SQLite 初始表结构与索引定义。

use rusqlite::Connection;

/// 创建新安装所需的全部数据库表和索引。
pub fn create_tables(conn: &Connection) -> Result<(), crate::error::SkillerError> {
    // 此入口也会作用于旧数据库；依赖新增列的索引必须留给对应迁移创建。
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS skills (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT,
            file_path TEXT NOT NULL,
            source TEXT NOT NULL,
            repo_id TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS tags (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            group_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS tag_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            is_builtin INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS skill_tags (
            skill_id TEXT NOT NULL,
            tag_id TEXT NOT NULL,
            PRIMARY KEY (skill_id, tag_id)
        );
        
        CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            path TEXT NOT NULL UNIQUE,
            skill_path TEXT NOT NULL,
            tool_preset_id TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS project_skills (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            skill_id TEXT NOT NULL,
            method TEXT NOT NULL,
            target_path TEXT,
            distributed_at TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS repos (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            url TEXT NOT NULL,
            local_path TEXT,
            branch TEXT NOT NULL,
            last_sync TEXT,
            is_builtin INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            repo_type TEXT NOT NULL DEFAULT 'remote',
            normalized_local_path TEXT
        );
        
        CREATE TABLE IF NOT EXISTS tool_presets (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            skill_path TEXT NOT NULL,
            global_path TEXT NOT NULL DEFAULT '',
            is_builtin INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS config (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        
        CREATE INDEX IF NOT EXISTS idx_skills_name ON skills(name);
        CREATE INDEX IF NOT EXISTS idx_skills_repo ON skills(repo_id);
        CREATE INDEX IF NOT EXISTS idx_tags_name ON tags(name);
        CREATE INDEX IF NOT EXISTS idx_projects_path ON projects(path);
        CREATE TABLE IF NOT EXISTS clawhub_sources (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            registry_url TEXT NOT NULL,
            token TEXT NOT NULL,
            connection_type TEXT NOT NULL DEFAULT 'api',
            cli_path TEXT,
            is_enabled INTEGER NOT NULL DEFAULT 1,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    //! SQLite 初始结构兼容性测试。

    use super::*;

    /// 验证旧仓库表可先完成通用建表，再由 v15 增加列和索引。
    #[test]
    fn create_tables_accepts_legacy_repositories_before_v15() {
        let conn = Connection::open_in_memory().expect("create database");
        conn.execute_batch(
            "CREATE TABLE repos (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                url TEXT NOT NULL,
                local_path TEXT,
                branch TEXT NOT NULL,
                last_sync TEXT,
                is_builtin INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );",
        )
        .expect("create legacy repositories table");

        create_tables(&conn).expect("extend legacy database");
        crate::db::migrations::v15::add_local_repository_support(&conn)
            .expect("run local repository migration");

        let index_exists: bool = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_master
                    WHERE type = 'index' AND name = 'idx_repos_normalized_local_path'
                )",
                [],
                |row| row.get(0),
            )
            .expect("query local path index");
        assert!(index_exists);
    }
}
