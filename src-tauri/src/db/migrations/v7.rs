//! 为仓库表增加可编辑元数据，并保证迁移可重复执行。

use rusqlite::Connection;

/// 按列幂等增加仓库元数据，兼容已执行过 v7 的数据库。
pub fn add_repo_metadata(conn: &Connection) -> Result<(), crate::error::SkillerError> {
    for (column, definition) in [
        ("description", "description TEXT"),
        ("skill_relative_path", "skill_relative_path TEXT"),
        ("auth_method", "auth_method TEXT DEFAULT 'ssh'"),
        ("username", "username TEXT"),
        ("token", "token TEXT"),
        ("ssh_key", "ssh_key TEXT"),
    ] {
        if !column_exists(conn, "repos", column)? {
            // 列名和定义来自固定常量，不拼接外部输入。
            conn.execute(&format!("ALTER TABLE repos ADD COLUMN {definition}"), [])?;
        }
    }

    Ok(())
}

/// 判断表中是否已经存在指定列。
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
    //! 仓库元数据迁移幂等性测试。

    use super::*;

    /// 验证 v7 重复执行不会报重复列错误或改变已有数据。
    #[test]
    fn migration_is_idempotent() {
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
                updated_at TEXT NOT NULL
            );",
        )
        .expect("create repositories table");

        add_repo_metadata(&conn).expect("run first migration");
        conn.execute(
            "INSERT INTO repos (
                id, name, url, branch, created_at, updated_at, description
            ) VALUES ('repo-1', 'Repo', 'url', 'main', 'now', 'now', 'description')",
            [],
        )
        .expect("insert repository metadata");
        add_repo_metadata(&conn).expect("repeat migration");

        let description: String = conn
            .query_row(
                "SELECT description FROM repos WHERE id = 'repo-1'",
                [],
                |row| row.get(0),
            )
            .expect("read preserved description");
        assert_eq!(description, "description");
    }
}
