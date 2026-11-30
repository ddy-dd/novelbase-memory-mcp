//! 索引历史记录 — 每次 Pipeline 运行的痕迹
//!
//! # 记录什么
//! - 开始时间、耗时
//! - 扫描了多少文件、变更了多少
//! - 索引完成后的节点/边总数
//! - 模式（全量/增量）
//!
//! # 有什么用
//! - UI 里展示"最后更新于 3 分钟前"
//! - 统计页面展示历史趋势
//! - 调试时可以追溯"哪次索引后节点数少了"

/// 一次索引运行的记录
pub struct Trace {
    pub id: Option<i64>,
    pub project: String,
    pub started_at: String, // ISO 8601 格式
    pub duration_ms: i64,
    pub files_scanned: i64,
    pub files_changed: i64,
    pub nodes_total: i64,
    pub edges_total: i64,
    pub mode: String, // "full" 或 "incremental"
}

impl super::Store {
    /// 插入一条索引记录
    ///
    /// started_at 由 SQLite 的 datetime('now') 自动填充
    pub fn insert_trace(&self, trace: &Trace) -> Result<i64, super::StoreError> {
        let id = self.conn.query_row(
            "INSERT INTO traces (project, duration_ms, files_scanned, files_changed,
                                 nodes_total, edges_total, mode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             RETURNING id",
            rusqlite::params![
                trace.project,
                trace.duration_ms,
                trace.files_scanned,
                trace.files_changed,
                trace.nodes_total,
                trace.edges_total,
                trace.mode,
            ],
            |row| row.get::<_, i64>(0),
        )?;
        Ok(id)
    }

    /// 获取最近 N 条索引记录
    pub fn get_recent_traces(
        &self,
        project: &str,
        limit: usize,
    ) -> Result<Vec<Trace>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, started_at, duration_ms, files_scanned, files_changed,
                    nodes_total, edges_total, mode
             FROM traces WHERE project = ?1
             ORDER BY id DESC LIMIT ?2",
        )?;

        let rows = stmt.query_map(rusqlite::params![project, limit as i64], |row| {
            Ok(Trace {
                id: Some(row.get("id")?),
                project: row.get("project")?,
                started_at: row.get("started_at")?,
                duration_ms: row.get("duration_ms")?,
                files_scanned: row.get("files_scanned")?,
                files_changed: row.get("files_changed")?,
                nodes_total: row.get("nodes_total")?,
                edges_total: row.get("edges_total")?,
                mode: row.get("mode")?,
            })
        })?;

        let traces: Vec<Trace> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(traces)
    }

    /// 获取项目的最新一条索引记录
    pub fn get_latest_trace(&self, project: &str) -> Result<Option<Trace>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, started_at, duration_ms, files_scanned, files_changed,
                    nodes_total, edges_total, mode
             FROM traces WHERE project = ?1
             ORDER BY id DESC LIMIT 1",
        )?;

        let mut rows = stmt.query_map(rusqlite::params![project], |row| {
            Ok(Trace {
                id: Some(row.get("id")?),
                project: row.get("project")?,
                started_at: row.get("started_at")?,
                duration_ms: row.get("duration_ms")?,
                files_scanned: row.get("files_scanned")?,
                files_changed: row.get("files_changed")?,
                nodes_total: row.get("nodes_total")?,
                edges_total: row.get("edges_total")?,
                mode: row.get("mode")?,
            })
        })?;

        match rows.next() {
            Some(Ok(trace)) => Ok(Some(trace)),
            Some(Err(e)) => Err(super::StoreError::Sqlite(e)),
            None => Ok(None),
        }
    }

    /// 统计项目的节点数
    pub fn count_nodes(&self, project: &str) -> Result<i64, super::StoreError> {
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM nodes WHERE project = ?1",
            rusqlite::params![project],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// 统计项目的边数
    pub fn count_edges(&self, project: &str) -> Result<i64, super::StoreError> {
        let count = self.conn.query_row(
            "SELECT COUNT(*) FROM edges WHERE project = ?1",
            rusqlite::params![project],
            |row| row.get(0),
        )?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Store;
    use super::*;

    #[test]
    fn test_insert_and_query_trace() {
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("novel").unwrap();

        let trace = Trace {
            id: None,
            project: "novel".to_string(),
            started_at: String::new(),
            duration_ms: 1234,
            files_scanned: 10,
            files_changed: 2,
            nodes_total: 50,
            edges_total: 100,
            mode: "incremental".to_string(),
        };

        let id = store.insert_trace(&trace).expect("插入 trace");
        assert!(id > 0);

        let traces = store.get_recent_traces("novel", 10).expect("查询 traces");
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].duration_ms, 1234);
        assert_eq!(traces[0].files_changed, 2);
        assert_eq!(traces[0].mode, "incremental");
        assert!(!traces[0].started_at.is_empty()); // SQLite 自动填充了时间

        let latest = store.get_latest_trace("novel").expect("查询最新").unwrap();
        assert_eq!(latest.id, traces[0].id);
    }

    #[test]
    fn test_count_nodes_edges() {
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("novel").unwrap();

        assert_eq!(store.count_nodes("novel").unwrap(), 0);
        assert_eq!(store.count_edges("novel").unwrap(), 0);

        use crate::models::{Edge, EdgeType, Node, NodeLabel};
        store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Character,
                "张三",
                "novel.张三",
            ))
            .unwrap();
        store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Character,
                "李四",
                "novel.李四",
            ))
            .unwrap();
        assert_eq!(store.count_nodes("novel").unwrap(), 2);

        let a = store
            .find_node_by_qn("novel", "novel.张三")
            .unwrap()
            .unwrap();
        let b = store
            .find_node_by_qn("novel", "novel.李四")
            .unwrap()
            .unwrap();
        store
            .insert_edge(&Edge::new("novel", a.id, b.id, EdgeType::Knows))
            .unwrap();
        assert_eq!(store.count_edges("novel").unwrap(), 1);
    }
}
