//! Config — 项目配置的持久化键值存储
//!
//! 对齐 C 版 codebase-memory-mcp 的 config 系统，
//! 支持 auto_index、默认项目等配置项。

use super::StoreError;

/// 配置条目
#[derive(Debug, Clone)]
pub struct ConfigEntry {
    pub project: String,
    pub key: String,
    pub value: String,
    pub updated_at: String,
}

impl super::Store {
    /// 获取配置值
    pub fn get_config(&self, project: &str, key: &str) -> Result<Option<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT value FROM config WHERE project = ?1 AND key = ?2")?;
        let mut rows = stmt.query_map(rusqlite::params![project, key], |row| {
            row.get::<_, String>(0)
        })?;
        match rows.next() {
            Some(Ok(v)) => Ok(Some(v)),
            Some(Err(e)) => Err(StoreError::Sqlite(e)),
            None => Ok(None),
        }
    }

    /// 设置配置值（upsert，带时间戳更新）
    pub fn set_config(&self, project: &str, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO config (project, key, value, updated_at)
             VALUES (?1, ?2, ?3, datetime('now'))
             ON CONFLICT(project, key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = datetime('now')",
            rusqlite::params![project, key, value],
        )?;
        Ok(())
    }

    /// 列出项目所有配置
    pub fn list_configs(&self, project: &str) -> Result<Vec<ConfigEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT project, key, value, updated_at FROM config WHERE project = ?1 ORDER BY key",
        )?;
        let rows = stmt.query_map(rusqlite::params![project], |row| {
            Ok(ConfigEntry {
                project: row.get("project")?,
                key: row.get("key")?,
                value: row.get("value")?,
                updated_at: row.get("updated_at")?,
            })
        })?;
        let entries: Vec<ConfigEntry> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(entries)
    }

    /// 删除配置项
    pub fn delete_config(&self, project: &str, key: &str) -> Result<bool, StoreError> {
        let affected = self.conn.execute(
            "DELETE FROM config WHERE project = ?1 AND key = ?2",
            rusqlite::params![project, key],
        )?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Store;

    #[test]
    fn test_config_crud() {
        let store = Store::open_memory().expect("打开内存数据库");
        store.ensure_project("novel").unwrap();

        // 初始无配置
        assert!(store.get_config("novel", "auto_index").unwrap().is_none());

        // 设置
        store.set_config("novel", "auto_index", "true").unwrap();
        assert_eq!(
            store.get_config("novel", "auto_index").unwrap().unwrap(),
            "true"
        );

        // 更新
        store.set_config("novel", "auto_index", "false").unwrap();
        assert_eq!(
            store.get_config("novel", "auto_index").unwrap().unwrap(),
            "false"
        );

        // 多配置
        store
            .set_config("novel", "default_project", "my_novel")
            .unwrap();
        let configs = store.list_configs("novel").unwrap();
        assert_eq!(configs.len(), 2);

        // 删除
        assert!(store.delete_config("novel", "auto_index").unwrap());
        assert!(store.get_config("novel", "auto_index").unwrap().is_none());

        // 删除不存在的
        assert!(!store.delete_config("novel", "nonexistent").unwrap());
    }
}
