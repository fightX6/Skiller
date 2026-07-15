//! 为仓库表增加本地仓库来源与规范化路径支持。

use rusqlite::Connection;

/// 幂等增加仓库来源字段、规范化路径字段和唯一索引。
pub fn add_local_repository_support(conn: &Connection) -> Result<(), crate::error::SkillerError> {
    if !column_exists(conn, "repos", "repo_type")? {
        conn.execute(
            "ALTER TABLE repos ADD COLUMN repo_type TEXT NOT NULL DEFAULT 'remote'",
            [],
        )?;
    }

    if !column_exists(conn, "repos", "normalized_local_path")? {
        conn.execute(
            "ALTER TABLE repos ADD COLUMN normalized_local_path TEXT",
            [],
        )?;
    }

    // 只约束本地仓库路径，远程仓库继续允许该字段为空。
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_repos_normalized_local_path
         ON repos(normalized_local_path)
         WHERE normalized_local_path IS NOT NULL;",
    )?;

    Ok(())
}

/// 判断指定表是否已经包含目标字段，保证迁移可以重复执行。
fn column_exists(
    conn: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, crate::error::SkillerError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = stmt.query_map([], |row| row.get::<_, String>(1))?;

    for existing in columns {
        if existing? == column {
            return Ok(true);
        }
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    //! 本地仓库数据库迁移测试。

    use super::*;

    /// 验证旧仓库记录迁移后默认保持远程类型。
    #[test]
    fn migration_marks_existing_repositories_as_remote() {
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
            );
            INSERT INTO repos (
                id, name, url, branch, created_at, updated_at
            ) VALUES ('repo-1', 'Repo', 'https://example.com/repo.git', 'main', 'now', 'now');",
        )
        .expect("prepare old schema");

        add_local_repository_support(&conn).expect("run migration");

        let repo_type: String = conn
            .query_row(
                "SELECT repo_type FROM repos WHERE id = 'repo-1'",
                [],
                |row| row.get(0),
            )
            .expect("read repo type");
        assert_eq!(repo_type, "remote");
    }

    /// 验证规范化本地路径不能重复写入。
    #[test]
    fn migration_enforces_unique_normalized_local_path() {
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
        .expect("prepare old schema");
        add_local_repository_support(&conn).expect("run migration");

        conn.execute(
            "INSERT INTO repos (
                id, name, url, branch, created_at, updated_at, repo_type, normalized_local_path
            ) VALUES ('repo-1', 'Repo 1', '', 'main', 'now', 'now', 'local', 'c:/repo')",
            [],
        )
        .expect("insert first local repo");

        let duplicate = conn.execute(
            "INSERT INTO repos (
                id, name, url, branch, created_at, updated_at, repo_type, normalized_local_path
            ) VALUES ('repo-2', 'Repo 2', '', 'main', 'now', 'now', 'local', 'c:/repo')",
            [],
        );
        assert!(duplicate.is_err());
    }
}
