use rusqlite::Connection;
use std::path::Path;
use thiserror::Error;
pub mod config;
mod edge;
pub mod file_hashes;
mod node;
pub mod overview;
pub mod traces;
pub mod writing;

//Store错误枚举
#[derive(Error, Debug)]
pub enum StoreError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Not Found")]
    NotFound,
    #[error("Other error: {0}")]
    Other(String),
}

//连接数据库
pub struct Store {
    pub conn: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    #[cfg(test)]
    pub fn open_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        let store = Store { conn };
        store.init_schema()?;
        Ok(store)
    }

    /// 初始化数据库表结构
    ///
    /// 💡 include_str!("schema.sql") — 编译时嵌入
    /// 把 schema.sql 的内容在编译时读取进来，变成 &str
    /// 运行时不需要读取文件——SQL 已经嵌在二进制里了
    fn init_schema(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(include_str!("schema.sql"))?;

        // SQLite 默认不检查外键约束，需要显式开启（每个连接都要设）
        // 不加这行的话，外键约束虽然存在但不执行
        self.conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA cache_size = -64000;        -- 64MB 页缓存（默认 2MB）
             PRAGMA mmap_size = 268435456;      -- 256MB 内存映射
             PRAGMA synchronous = NORMAL;       -- 写入性能翻倍（不影响崩溃安全）",
        )?;

        // FTS5 全文搜索表（仅在表不存在时创建）
        // 先用 CREATE IF NOT EXISTS 尝试，再验证列是否匹配
        // 如果旧表缺列（如 label/file_path），自动重建
        self.conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS nodes_fts USING fts5(
                 name, qualified_name, label, file_path, project,
                 tokenize='unicode61 remove_diacritics 2'
             );",
        )?;
        // 检查旧表字段是否齐全（尝试插入 label 列，成功则匹配）
        let schema_ok = self.conn.execute_batch(
            "INSERT INTO nodes_fts(rowid, name, qualified_name, label, file_path, project)
             VALUES (-1, '','','','',''); DELETE FROM nodes_fts WHERE rowid = -1;",
        );
        if schema_ok.is_err() {
            // 旧表缺列 → 重建
            self.conn.execute_batch(
                "DROP TABLE IF EXISTS nodes_fts;
                 CREATE VIRTUAL TABLE IF NOT EXISTS nodes_fts USING fts5(
                     name, qualified_name, label, file_path, project,
                     tokenize='unicode61 remove_diacritics 2'
                 );",
            )?;
        }
        // 从已有节点重建搜索索引（幂等操作）
        let _ = self.conn.execute_batch(
            "INSERT OR IGNORE INTO nodes_fts(rowid, name, qualified_name, label, file_path, project)
             SELECT id, name, qualified_name, label, file_path, project FROM nodes;"
        );

        // 语义向量由 src/vector/ 管理：默认写入同库的 vector_nodes 表，
        // 也可以切换到 Milvus。旧数据库里的 node_vectors / token_vectors 表不再使用，
        // 保留它们不会影响运行。

        // 迁移：如果 edges 表缺少 key_ext 列（旧 schema），加列 + 重建唯一约束
        let has_key_ext = self
            .conn
            .prepare("SELECT key_ext FROM edges WHERE 0")
            .is_ok();
        if !has_key_ext {
            log::info!("检测到旧版 edges 表，迁移 key_ext 列...");
            // 先把旧数据搬到临时表
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS edges_old AS SELECT * FROM edges;
                 DROP TABLE edges;
                 CREATE TABLE edges (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     project TEXT NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
                     source_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
                     target_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
                     type TEXT NOT NULL,
                     properties TEXT NOT NULL DEFAULT '{}',
                     key_ext TEXT NOT NULL DEFAULT '',
                     UNIQUE(source_id, target_id, type, key_ext)
                 );
                 INSERT INTO edges (id, project, source_id, target_id, type, properties, key_ext)
                     SELECT id, project, source_id, target_id, type, properties, '' FROM edges_old;
                 DROP TABLE edges_old;",
            )?;
            log::info!("迁移完成");
        }

        // 收集表的统计信息，帮助查询优化器选择最佳索引
        // 只有第一次创建表时真正有影响，后续 ANALYZE 是幂等的
        let _ = self.conn.execute_batch("ANALYZE;");

        Ok(())
    }

    /// 列出所有项目名
    pub fn list_projects(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM projects ORDER BY name")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        let mut projects = Vec::new();
        for row in rows {
            projects.push(row?);
        }
        Ok(projects)
    }

    /// 确保项目存在（如果不存在则创建）
    ///
    /// 💡 INSERT OR IGNORE — 如果 name 已存在就跳过
    ///    这样多次调用也不会报错
    pub fn ensure_project(&self, name: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO projects (name, root_path) VALUES (?1, ?2)",
            rusqlite::params![name, "."],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_store_open_memory() {
        // 创建内存数据库——每次测试都是干净的
        let store = Store::open_memory().expect("应该能创建内存数据库");
        // 能创建出来就算成功，说明 schema 执行没问题
        assert!(store.conn.is_autocommit());
    }
}
