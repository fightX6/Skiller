//! 调整仓库唯一约束，并保证迁移重复执行时不破坏后续字段。

use rusqlite::Connection;

/// 判断旧仓库表是否仍存在仅约束 URL 的唯一索引。
fn has_legacy_unique_url_constraint(conn: &Connection) -> Result<bool, crate::error::SkillerError> {
    let mut index_list = conn.prepare("PRAGMA index_list(repos)")?;
    let indexes = index_list.query_map([], |row| {
        Ok((row.get::<_, String>(1)?, row.get::<_, i32>(2)? != 0))
    })?;

    for index in indexes {
        let (index_name, is_unique) = index?;
        if !is_unique {
            continue;
        }

        // SQLite 自动索引也能通过 index_info 读取约束字段。
        let escaped_name = index_name.replace('"', "\"\"");
        let mut index_info = conn.prepare(&format!("PRAGMA index_info(\"{escaped_name}\")"))?;
        let columns = index_info
            .query_map([], |row| row.get::<_, String>(2))?
            .collect::<Result<Vec<_>, _>>()?;
        if columns == ["url"] {
            return Ok(true);
        }
    }

    Ok(false)
}

/// 仅在旧 URL 唯一约束仍存在时重建仓库表。
pub fn change_repo_unique_constraint(conn: &Connection) -> Result<(), crate::error::SkillerError> {
    if !has_legacy_unique_url_constraint(conn)? {
        // 迁移已完成时必须直接返回，避免丢失 v7-v15 后续新增字段。
        return Ok(());
    }

    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS repos_new (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            url TEXT NOT NULL,
            local_path TEXT,
            branch TEXT NOT NULL,
            last_sync TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        INSERT OR IGNORE INTO repos_new 
        SELECT id, name, url, local_path, branch, last_sync, created_at, updated_at 
        FROM repos;

        DROP TABLE repos;

        ALTER TABLE repos_new RENAME TO repos;
        "#,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    //! 仓库唯一约束迁移幂等性测试。

    use super::*;

    /// 验证旧 URL 唯一约束会被迁移为名称唯一。
    #[test]
    fn migration_removes_legacy_unique_url_constraint() {
        let conn = Connection::open_in_memory().expect("create database");
        conn.execute_batch(
            "CREATE TABLE repos (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                url TEXT NOT NULL UNIQUE,
                local_path TEXT,
                branch TEXT NOT NULL,
                last_sync TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );",
        )
        .expect("create legacy repositories table");

        change_repo_unique_constraint(&conn).expect("migrate unique constraint");
        conn.execute(
            "INSERT INTO repos (
                id, name, url, branch, created_at, updated_at
            ) VALUES ('repo-1', 'Repo 1', 'same-url', 'main', 'now', 'now')",
            [],
        )
        .expect("insert first repository");
        conn.execute(
            "INSERT INTO repos (
                id, name, url, branch, created_at, updated_at
            ) VALUES ('repo-2', 'Repo 2', 'same-url', 'main', 'now', 'now')",
            [],
        )
        .expect("allow duplicate URL after migration");
    }

    /// 验证迁移重复执行不会删除本地仓库来源和规范化路径。
    #[test]
    fn repeated_migration_preserves_local_repository_fields() {
        let conn = Connection::open_in_memory().expect("create database");
        conn.execute_batch(
            "CREATE TABLE repos (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                url TEXT NOT NULL,
                local_path TEXT,
                branch TEXT NOT NULL,
                last_sync TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                repo_type TEXT NOT NULL DEFAULT 'remote',
                normalized_local_path TEXT
            );
            INSERT INTO repos (
                id, name, url, local_path, branch, created_at, updated_at,
                repo_type, normalized_local_path
            ) VALUES (
                'repo-local', 'Local Repo', '', 'C:/repo', 'main', 'now', 'now',
                'local', 'c:/repo'
            );",
        )
        .expect("create current repositories table");

        change_repo_unique_constraint(&conn).expect("repeat migration");

        let values: (String, String) = conn
            .query_row(
                "SELECT repo_type, normalized_local_path FROM repos WHERE id = 'repo-local'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read preserved local repository fields");
        assert_eq!(values, ("local".to_string(), "c:/repo".to_string()));
    }
}
