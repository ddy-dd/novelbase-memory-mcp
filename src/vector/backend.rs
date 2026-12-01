//! 向量后端抽象
//!
//! 本项目支持两种可互换的向量索引：
//!
//! - `sqlite`：直接复用 `novelbase.db`，零外部依赖，默认选项；
//! - `milvus`：独立向量数据库，适合更大规模的数据和 ANN 索引。
//!
//! 上层（导入、检索、MCP、Web UI）只依赖 [`VectorIndex`] trait，
//! 不关心底层是 SQLite 还是 Milvus。

use anyhow::Result;
use serde::Serialize;

/// 待写入向量索引的一条记录。
#[derive(Debug, Clone)]
pub struct VectorRecord {
    pub node_id: i64,
    pub project: String,
    pub label: String,
    pub name: String,
    pub source: String,
    pub vector: Vec<f32>,
}

/// 检索命中的一条结果。
#[derive(Debug, Clone, Serialize)]
pub struct VectorHit {
    pub node_id: i64,
    pub score: f64,
    pub label: String,
    pub name: String,
    pub source: String,
}

/// `vector-status` 命令的输出。
#[derive(Debug, Clone, Serialize)]
pub struct VectorStatus {
    /// 后端显示名：`SQLite` / `Milvus`。
    pub backend: String,
    /// SQLite 数据库路径或 Milvus URI。
    pub location: String,
    /// 表名或集合名。
    pub target: String,
    /// 当前向量维度；未知时为 `None`（等待首次 embedding 探测）。
    pub dim: Option<usize>,
    /// 索引是否已经创建。
    pub exists: bool,
    /// 后端是否已经可以检索（Milvus 需要集合已加载）。
    pub ready: bool,
    /// 向量总数；后端不可用时为 `None`。
    pub vector_count: Option<i64>,
}

/// 可互换的向量索引接口。
///
/// 所有方法都是同步的：CLI、MCP 和文件监听可以直接调用；
/// Web UI 在 `spawn_blocking` 里调用，避免阻塞 tokio 的异步线程。
pub trait VectorIndex: Send + Sync {
    /// 人类可读的位置描述，用于 CLI 输出。
    fn describe(&self) -> String;

    /// 当前索引的向量维度。
    fn dim(&self) -> usize;

    /// 按 `node_id` 批量写入或更新。
    fn upsert(&self, records: &[VectorRecord]) -> Result<usize>;

    /// 按项目（可选标签/来源）过滤的相似度检索。
    fn search(
        &self,
        project: &str,
        query_vector: &[f32],
        label: Option<&str>,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VectorHit>>;

    /// 删除整个项目的向量。
    fn delete_project(&self, project: &str) -> Result<usize>;

    /// 删除项目中已经不在 SQLite 里的“孤儿向量”。
    fn delete_missing(&self, project: &str, active_ids: &[i64]) -> Result<usize>;

    /// 统计向量数量；`None` 表示整个索引。
    fn count(&self, project: Option<&str>) -> Result<i64>;

    /// 查看索引状态。
    fn status(&self) -> VectorStatus;
}
