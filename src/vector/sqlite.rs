//! 本地 SQLite 向量索引
//!
//! 默认后端，零外部依赖：向量直接存进项目自己的 `novelbase.db`，
//! 用 Rust 计算余弦相似度。数据量在小说知识图谱这个量级（几千到几万节点）
//! 时完全够用，也方便备份和迁移——整个索引就是数据库里的两张表。
//!
//! 向量以归一化后的 `f32` 小端字节存储，检索时点积即余弦相似度。
//! 这里做的是暴力扫描（brute-force），没有 ANN 索引；需要更大规模时
//! 把 `VECTOR_BACKEND` 切成 `milvus` 即可。

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use super::backend::{VectorHit, VectorIndex, VectorRecord, VectorStatus};

const TABLE: &str = "vector_nodes";
const META_TABLE: &str = "vector_meta";
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);
const DELETE_BATCH: usize = 500;

/// SQLite 本地向量索引。
pub struct SqliteVectorStore {
    conn: Mutex<Connection>,
    path: PathBuf,
    dim: usize,
}

impl SqliteVectorStore {
    /// 打开（必要时创建）本地向量表。维度不一致时报错，避免新旧向量混用。
    pub fn open(path: impl AsRef<Path>, dim: usize) -> Result<Self> {
        Self::open_with_reset(path, dim, false)
    }

    /// 打开本地向量表；`reset` 为 true 时，维度变化会清空旧向量。
    ///
    /// 全量重建（`cli vectorize --rebuild`）使用 reset 模式；
    /// 普通检索使用严格模式，避免悄悄丢掉已有数据。
    pub fn open_with_reset(path: impl AsRef<Path>, dim: usize, reset: bool) -> Result<Self> {
        if dim == 0 {
            bail!("SQLite 向量维度不能为 0");
        }
        let path = path.as_ref().to_path_buf();
        let conn = Connection::open(&path)
            .with_context(|| format!("打开 SQLite 向量库失败: {}", path.display()))?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        init_schema(&conn)?;
        ensure_dim(&conn, dim, reset)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
            dim,
        })
    }

    /// 查看某个数据库文件的向量索引状态（只读，不创建任何东西）。
    pub fn status_at(path: &Path) -> VectorStatus {
        let mut status = VectorStatus {
            backend: "SQLite".into(),
            location: path.display().to_string(),
            target: TABLE.into(),
            dim: None,
            exists: false,
            ready: false,
            vector_count: None,
        };
        if !path.exists() {
            return status;
        }
        let Ok(conn) = open_readonly(path) else {
            return status;
        };
        if !table_exists(&conn).unwrap_or(false) {
            return status;
        }
        status.exists = true;
        status.ready = true;
        status.dim = read_meta_dim(&conn).ok().flatten();
        status.vector_count = match status.dim {
            Some(dim) => conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {TABLE} WHERE dim = ?1"),
                    params![dim as i64],
                    |row| row.get::<_, i64>(0),
                )
                .ok(),
            None => Some(0),
        };
        status
    }

    /// 统计某个项目（或全库）当前维度的向量数量；数据库/表不存在时返回 0。
    pub fn count_at(path: &Path, project: Option<&str>) -> Result<i64> {
        if !path.exists() {
            return Ok(0);
        }
        let conn = match open_readonly(path) {
            Ok(conn) => conn,
            Err(_) => return Ok(0),
        };
        if !table_exists(&conn)? {
            return Ok(0);
        }
        let Some(dim) = read_meta_dim(&conn)? else {
            return Ok(0);
        };
        let count = match project {
            Some(project) => conn.query_row(
                &format!("SELECT COUNT(*) FROM {TABLE} WHERE project = ?1 AND dim = ?2"),
                params![project, dim as i64],
                |row| row.get::<_, i64>(0),
            )?,
            None => conn.query_row(
                &format!("SELECT COUNT(*) FROM {TABLE} WHERE dim = ?1"),
                params![dim as i64],
                |row| row.get::<_, i64>(0),
            )?,
        };
        Ok(count)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| anyhow!("SQLite 向量库连接锁已中毒"))
    }
}

impl VectorIndex for SqliteVectorStore {
    fn describe(&self) -> String {
        format!(
            "SQLite（{} / 表 {TABLE}，{} 维）",
            self.path.display(),
            self.dim
        )
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn upsert(&self, records: &[VectorRecord]) -> Result<usize> {
        if records.is_empty() {
            return Ok(0);
        }
        for record in records {
            if record.vector.len() != self.dim {
                bail!(
                    "节点 {} 的向量是 {} 维，但本地向量表期望 {} 维",
                    record.node_id,
                    record.vector.len(),
                    self.dim
                );
            }
        }

        let mut guard = self.lock()?;
        let tx = guard.transaction()?;
        {
            let mut stmt = tx.prepare(&format!(
                "INSERT INTO {TABLE} (node_id, project, label, name, source, dim, vector, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now'))
                 ON CONFLICT(node_id) DO UPDATE SET
                     project = excluded.project,
                     label = excluded.label,
                     name = excluded.name,
                     source = excluded.source,
                     dim = excluded.dim,
                     vector = excluded.vector,
                     updated_at = datetime('now')"
            ))?;
            for record in records {
                let mut vector = record.vector.clone();
                normalize(&mut vector);
                stmt.execute(params![
                    record.node_id,
                    record.project,
                    record.label,
                    record.name,
                    record.source,
                    self.dim as i64,
                    encode_vector(&vector),
                ])?;
            }
        }
        tx.commit()?;
        Ok(records.len())
    }

    fn search(
        &self,
        project: &str,
        query_vector: &[f32],
        label: Option<&str>,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VectorHit>> {
        if query_vector.len() != self.dim {
            bail!(
                "查询向量是 {} 维，但本地向量表期望 {} 维",
                query_vector.len(),
                self.dim
            );
        }
        let mut query = query_vector.to_vec();
        normalize(&mut query);

        let guard = self.lock()?;
        let mut stmt = guard.prepare(&format!(
            "SELECT node_id, label, name, source, vector FROM {TABLE}
             WHERE project = ?1 AND dim = ?2
               AND (?3 IS NULL OR label = ?3)
               AND (?4 IS NULL OR source = ?4)"
        ))?;
        let rows = stmt.query_map(params![project, self.dim as i64, label, source], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Vec<u8>>(4)?,
            ))
        })?;

        let mut hits = Vec::new();
        for row in rows {
            let (node_id, label, name, source, blob) = row?;
            let vector = decode_vector(&blob)?;
            if vector.len() != self.dim {
                bail!(
                    "节点 {node_id} 的本地向量是 {} 维，但索引期望 {} 维；请重建向量",
                    vector.len(),
                    self.dim
                );
            }
            let score: f64 = query
                .iter()
                .zip(vector.iter())
                .map(|(a, b)| (*a as f64) * (*b as f64))
                .sum();
            if score.is_finite() {
                hits.push(VectorHit {
                    node_id,
                    score,
                    label,
                    name,
                    source,
                });
            }
        }

        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit.max(1));
        Ok(hits)
    }

    fn delete_project(&self, project: &str) -> Result<usize> {
        let guard = self.lock()?;
        let deleted = guard.execute(
            &format!("DELETE FROM {TABLE} WHERE project = ?1 AND dim = ?2"),
            params![project, self.dim as i64],
        )?;
        Ok(deleted)
    }

    fn delete_missing(&self, project: &str, active_ids: &[i64]) -> Result<usize> {
        let existing: Vec<i64> = {
            let guard = self.lock()?;
            let mut stmt = guard.prepare(&format!(
                "SELECT node_id FROM {TABLE} WHERE project = ?1 AND dim = ?2"
            ))?;
            let rows = stmt.query_map(params![project, self.dim as i64], |row| {
                row.get::<_, i64>(0)
            })?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            ids
        };

        let active: std::collections::HashSet<i64> = active_ids.iter().copied().collect();
        let stale: Vec<i64> = existing
            .into_iter()
            .filter(|node_id| !active.contains(node_id))
            .collect();
        if stale.is_empty() {
            return Ok(0);
        }

        let guard = self.lock()?;
        let mut deleted = 0usize;
        for chunk in stale.chunks(DELETE_BATCH) {
            let placeholders = std::iter::repeat("?")
                .take(chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("DELETE FROM {TABLE} WHERE node_id IN ({placeholders})");
            deleted += guard.execute(&sql, rusqlite::params_from_iter(chunk.iter().copied()))?;
        }
        Ok(deleted)
    }

    fn count(&self, project: Option<&str>) -> Result<i64> {
        let guard = self.lock()?;
        let count = match project {
            Some(project) => guard.query_row(
                &format!("SELECT COUNT(*) FROM {TABLE} WHERE project = ?1 AND dim = ?2"),
                params![project, self.dim as i64],
                |row| row.get::<_, i64>(0),
            )?,
            None => guard.query_row(
                &format!("SELECT COUNT(*) FROM {TABLE} WHERE dim = ?1"),
                params![self.dim as i64],
                |row| row.get::<_, i64>(0),
            )?,
        };
        Ok(count)
    }

    fn status(&self) -> VectorStatus {
        VectorStatus {
            backend: "SQLite".into(),
            location: self.path.display().to_string(),
            target: TABLE.into(),
            dim: Some(self.dim),
            exists: true,
            ready: true,
            vector_count: self.count(None).ok(),
        }
    }
}

fn open_readonly(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("只读打开 SQLite 向量库失败: {}", path.display()))?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {TABLE} (
             node_id    INTEGER PRIMARY KEY,
             project    TEXT NOT NULL,
             label      TEXT NOT NULL,
             name       TEXT NOT NULL,
             source     TEXT NOT NULL DEFAULT 'original',
             dim        INTEGER NOT NULL,
             vector     BLOB NOT NULL,
             updated_at TEXT NOT NULL DEFAULT (datetime('now'))
         );
         CREATE INDEX IF NOT EXISTS idx_vector_nodes_project
             ON {TABLE}(project);
         CREATE INDEX IF NOT EXISTS idx_vector_nodes_project_label
             ON {TABLE}(project, label);
         CREATE INDEX IF NOT EXISTS idx_vector_nodes_project_source
             ON {TABLE}(project, source);
         CREATE TABLE IF NOT EXISTS {META_TABLE} (
             key   TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );"
    ))?;
    Ok(())
}

fn ensure_dim(conn: &Connection, dim: usize, reset: bool) -> Result<()> {
    let stored = read_meta_dim(conn)?;
    match stored {
        Some(stored) if stored == dim => Ok(()),
        Some(stored) => {
            if !reset {
                bail!(
                    "本地向量表当前是 {stored} 维，但本次 embedding 是 {dim} 维。\n\
                     切换 embedding 模型后请运行：\n\
                       novelbase-memory-mcp cli vectorize --rebuild\n\
                     （会清空并重建本地向量；如果仍要使用旧的 {stored} 维模型，请把 EMBEDDING_DIM 改回 {stored}）"
                );
            }
            let cleared = conn.execute(&format!("DELETE FROM {TABLE}"), [])?;
            conn.execute(
                &format!("INSERT OR REPLACE INTO {META_TABLE} (key, value) VALUES ('dim', ?1)"),
                params![dim.to_string()],
            )?;
            log::warn!(
                "Embedding 维度从 {stored} 变为 {dim}，已清空 {cleared} 条本地向量，等待重新向量化"
            );
            Ok(())
        }
        None => {
            conn.execute(
                &format!("INSERT OR REPLACE INTO {META_TABLE} (key, value) VALUES ('dim', ?1)"),
                params![dim.to_string()],
            )?;
            Ok(())
        }
    }
}

fn read_meta_dim(conn: &Connection) -> Result<Option<usize>> {
    let table_exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![META_TABLE],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !table_exists {
        return Ok(None);
    }
    let value: Option<String> = conn
        .query_row(
            &format!("SELECT value FROM {META_TABLE} WHERE key = 'dim'"),
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value.and_then(|value| value.parse::<usize>().ok()))
}

fn table_exists(conn: &Connection) -> Result<bool> {
    let exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![TABLE],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(exists)
}

fn encode_vector(vector: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn decode_vector(bytes: &[u8]) -> Result<Vec<f32>> {
    if bytes.len() % 4 != 0 {
        bail!("损坏的向量数据：{} 字节不是 4 的倍数", bytes.len());
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect())
}

/// 归一化后，点积就是余弦相似度。
fn normalize(vector: &mut [f32]) {
    let norm = vector
        .iter()
        .map(|value| (*value as f64) * (*value as f64))
        .sum::<f64>()
        .sqrt();
    if norm > 1e-12 {
        for value in vector {
            *value = (*value as f64 / norm) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(dim: usize) -> (tempfile::TempDir, SqliteVectorStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVectorStore::open(dir.path().join("vectors.db"), dim).unwrap();
        (dir, store)
    }

    fn record(node_id: i64, label: &str, source: &str, vector: Vec<f32>) -> VectorRecord {
        VectorRecord {
            node_id,
            project: "红楼梦".into(),
            label: label.into(),
            name: format!("节点{node_id}"),
            source: source.into(),
            vector,
        }
    }

    #[test]
    fn upsert_and_search_orders_by_cosine() {
        let (_dir, store) = temp_store(4);
        store
            .upsert(&[
                record(1, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]),
                record(2, "Character", "original", vec![0.0, 1.0, 0.0, 0.0]),
                record(3, "Character", "original", vec![0.8, 0.6, 0.0, 0.0]),
            ])
            .unwrap();

        let hits = store
            .search("红楼梦", &[1.0, 0.0, 0.0, 0.0], None, None, 10)
            .unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].node_id, 1);
        assert!((hits[0].score - 1.0).abs() < 1e-6);
        assert_eq!(hits[1].node_id, 3);
        assert!((hits[1].score - 0.8).abs() < 1e-6);
        assert_eq!(hits[2].node_id, 2);
    }

    #[test]
    fn search_filters_by_label_and_source() {
        let (_dir, store) = temp_store(4);
        store
            .upsert(&[
                record(1, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]),
                record(2, "Location", "original", vec![1.0, 0.0, 0.0, 0.0]),
                record(3, "Character", "continuation", vec![1.0, 0.0, 0.0, 0.0]),
            ])
            .unwrap();

        let hits = store
            .search("红楼梦", &[1.0, 0.0, 0.0, 0.0], Some("Character"), None, 10)
            .unwrap();
        assert_eq!(hits.len(), 2);

        let hits = store
            .search(
                "红楼梦",
                &[1.0, 0.0, 0.0, 0.0],
                Some("Character"),
                Some("continuation"),
                10,
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node_id, 3);
    }

    #[test]
    fn delete_missing_removes_orphans() {
        let (_dir, store) = temp_store(4);
        store
            .upsert(&[
                record(1, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]),
                record(2, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]),
                record(3, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]),
            ])
            .unwrap();
        assert_eq!(store.delete_missing("红楼梦", &[1, 3]).unwrap(), 1);
        assert_eq!(store.count(Some("红楼梦")).unwrap(), 2);
        assert_eq!(
            store
                .search("红楼梦", &[1.0, 0.0, 0.0, 0.0], None, None, 10)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn delete_project_only_removes_that_project() {
        let (_dir, store) = temp_store(4);
        let mut other = record(9, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]);
        other.project = "其他".into();
        store
            .upsert(&[
                record(1, "Character", "original", vec![1.0, 0.0, 0.0, 0.0]),
                other,
            ])
            .unwrap();
        assert_eq!(store.delete_project("红楼梦").unwrap(), 1);
        assert_eq!(store.count(None).unwrap(), 1);
        assert_eq!(store.count(Some("其他")).unwrap(), 1);
    }

    #[test]
    fn dimension_change_requires_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vectors.db");
        {
            let store = SqliteVectorStore::open(&path, 4).unwrap();
            store
                .upsert(&[record(1, "Character", "original", vec![1.0, 0.0, 0.0, 0.0])])
                .unwrap();
        }
        let error = match SqliteVectorStore::open(&path, 8) {
            Ok(_) => panic!("维度变化时严格模式应该报错"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("vectorize --rebuild"));

        let store = SqliteVectorStore::open_with_reset(&path, 8, true).unwrap();
        assert_eq!(store.count(None).unwrap(), 0);
        assert_eq!(store.dim(), 8);
    }

    #[test]
    fn status_reports_sqlite_location_and_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vectors.db");
        let store = SqliteVectorStore::open(&path, 4).unwrap();
        store
            .upsert(&[record(1, "Character", "original", vec![1.0, 0.0, 0.0, 0.0])])
            .unwrap();
        drop(store);

        let status = SqliteVectorStore::status_at(&path);
        assert_eq!(status.backend, "SQLite");
        assert!(status.exists);
        assert!(status.ready);
        assert_eq!(status.dim, Some(4));
        assert_eq!(status.vector_count, Some(1));
        assert_eq!(
            SqliteVectorStore::count_at(&path, Some("红楼梦")).unwrap(),
            1
        );
        assert_eq!(
            SqliteVectorStore::count_at(&path, Some("不存在")).unwrap(),
            0
        );
    }

    #[test]
    fn vector_blob_roundtrip() {
        let vector = vec![0.1f32, -0.2, 0.3];
        assert_eq!(decode_vector(&encode_vector(&vector)).unwrap(), vector);
        assert!(decode_vector(&[0, 1, 2]).is_err());
    }
}
