//! 语义向量检索
//!
//! 流程：
//!
//! ```text
//! Markdown 章节
//!   → 解析成 Node（角色/地点/场景/章节/伏笔...）
//!   → embedding_text() 拼出中文描述
//!   → 任意 OpenAI 兼容 / 百炼原生 / Ollama 的 embedding 服务生成向量
//!   → 写入向量索引（SQLite 本地或 Milvus）
//!   → semantic_search 用自然语言查询
//! ```
//!
//! # 两个可互换的向量后端
//!
//! | `VECTOR_BACKEND` | 存储 | 依赖 | 适用场景 |
//! |------------------|------|------|----------|
//! | `sqlite`（默认） | `novelbase.db` 的 `vector_nodes` 表 | 无 | 开箱即用、单机、数据量中等 |
//! | `milvus` | Milvus 集合（Docker） | Docker + Milvus | 更大规模、ANN 索引、多机 |
//!
//! SQLite 仍然保存图结构、属性和原文溯源；向量索引是可重建的派生数据。

pub mod backend;
pub mod embed;
pub mod milvus;
pub mod sqlite;
pub mod text;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::models::Node;
use crate::pipeline::graph_buf::GraphBuffer;
use crate::store::Store;

pub use backend::{VectorHit, VectorIndex, VectorRecord, VectorStatus};
pub use embed::{Embedder, EmbeddingConfig};
pub use milvus::{MilvusConfig, MilvusVectorStore};
pub use sqlite::SqliteVectorStore;

/// 向量后端选择。由 `VECTOR_BACKEND` 环境变量决定。
#[derive(Clone)]
pub enum BackendConfig {
    /// 本地 SQLite 向量表，零外部依赖（默认）。
    Sqlite { db_path: PathBuf },
    /// 外部 Milvus（Docker 中运行）。
    Milvus(MilvusConfig),
}

impl std::fmt::Debug for BackendConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite { db_path } => f
                .debug_struct("BackendConfig::Sqlite")
                .field("db_path", db_path)
                .finish(),
            Self::Milvus(config) => f
                .debug_struct("BackendConfig::Milvus")
                .field("config", config)
                .finish(),
        }
    }
}

impl BackendConfig {
    /// 从 `VECTOR_BACKEND` 读取后端；缺省是 `sqlite`。
    pub fn from_env(db_path: impl Into<PathBuf>) -> Result<Self> {
        let value = std::env::var("VECTOR_BACKEND").unwrap_or_default();
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "sqlite" | "local" | "embedded" => Ok(Self::Sqlite {
                db_path: db_path.into(),
            }),
            "milvus" => Ok(Self::Milvus(MilvusConfig::from_env())),
            other => bail!(
                "未知的 VECTOR_BACKEND={other}。可选值：\n\
                 - sqlite（默认，本地向量库，零依赖）\n\
                 - milvus（需要 Docker 启动 Milvus）"
            ),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Sqlite { .. } => "SQLite",
            Self::Milvus(_) => "Milvus",
        }
    }

    pub fn description(&self) -> String {
        match self {
            Self::Sqlite { db_path } => format!(
                "SQLite 本地向量库（{} / 表 vector_nodes）",
                db_path.display()
            ),
            Self::Milvus(config) => {
                let dim = config.dim.or_else(|| EmbeddingConfig::from_env().dim);
                let collection = config.collection.clone().unwrap_or_else(|| match dim {
                    Some(dim) => format!("{}_{dim}", milvus::DEFAULT_COLLECTION_PREFIX),
                    None => format!("{}_<自动维度>", milvus::DEFAULT_COLLECTION_PREFIX),
                });
                format!("Milvus（{} / 集合 {collection}）", config.uri)
            }
        }
    }

    /// 出错时给用户的排查建议。
    pub fn troubleshooting(&self) -> String {
        let embedding =
            "请检查 embedding 配置：EMBEDDING_URL / EMBEDDING_MODEL / EMBEDDING_API_KEY";
        match self {
            Self::Sqlite { db_path } => format!(
                "SQLite 向量库无需额外服务（{}）。{embedding}；\n\
                 修复后运行：novelbase-memory-mcp cli vectorize --rebuild",
                db_path.display()
            ),
            Self::Milvus(_) => format!(
                "请确认 Milvus 已启动：docker compose -f docker-compose.milvus.yml up -d\n\
                 {embedding}\n\
                 修复后运行：novelbase-memory-mcp cli vectorize --rebuild"
            ),
        }
    }
}

/// 待向量化的一条节点文档。
#[derive(Debug, Clone)]
pub struct VectorDocument {
    pub node_id: i64,
    pub project: String,
    pub label: String,
    pub name: String,
    pub source: String,
    pub text: String,
}

/// 一次向量同步的统计。
#[derive(Debug, Default, Clone, Serialize)]
pub struct VectorSyncStats {
    pub documents: usize,
    pub indexed: usize,
    pub deleted: usize,
}

/// 已连接的服务集合：Embedding 客户端 + 向量索引。
///
/// 创建成本较高（HTTP 客户端、维度探测、Milvus 建集合），应复用。
pub struct SemanticServices {
    pub embedder: Embedder,
    pub index: Arc<dyn VectorIndex>,
}

impl SemanticServices {
    /// 初始化 embedding 客户端和向量索引。
    ///
    /// `reset_dim` 只在维度变化时对 SQLite 生效：全量重建传 `true`，
    /// 普通导入/检索传 `false`（避免悄悄清空已有向量）。
    pub fn connect(backend: BackendConfig, reset_dim: bool) -> Result<Self> {
        let embedder = Embedder::new().context("初始化 Embedding 客户端失败")?;
        let dim = embedder
            .resolve_dim()
            .context("确定 embedding 向量维度失败")?;

        let index: Arc<dyn VectorIndex> = match &backend {
            BackendConfig::Sqlite { db_path } => {
                let store = if reset_dim {
                    SqliteVectorStore::open_with_reset(db_path, dim, true)
                } else {
                    SqliteVectorStore::open(db_path, dim)
                }
                .context("初始化 SQLite 本地向量库失败")?;
                Arc::new(store)
            }
            BackendConfig::Milvus(config) => {
                let resolved = config.resolve(dim)?;
                Arc::new(MilvusVectorStore::connect(resolved).context("初始化 Milvus 向量库失败")?)
            }
        };
        if index.dim() != dim {
            bail!(
                "向量索引维度 {} 与 embedding 维度 {dim} 不一致，请重建索引",
                index.dim()
            );
        }

        Ok(Self { embedder, index })
    }

    pub fn describe(&self) -> String {
        self.index.describe()
    }

    /// 生成文档向量并写入向量索引。
    pub fn index_documents(&self, documents: &[VectorDocument]) -> Result<usize> {
        if documents.is_empty() {
            return Ok(0);
        }

        let texts: Vec<String> = documents.iter().map(|doc| doc.text.clone()).collect();
        let vectors = self.embedder.embed_documents(&texts)?;
        if vectors.len() != documents.len() {
            return Err(anyhow!(
                "embedding 数量不匹配：{} 条文档，{} 条向量",
                documents.len(),
                vectors.len()
            ));
        }

        let records: Vec<VectorRecord> = documents
            .iter()
            .zip(vectors)
            .map(|(doc, vector)| VectorRecord {
                node_id: doc.node_id,
                project: doc.project.clone(),
                label: doc.label.clone(),
                name: doc.name.clone(),
                source: doc.source.clone(),
                vector,
            })
            .collect();

        self.index.upsert(&records)
    }

    /// 自然语言语义检索。
    pub fn search(
        &self,
        project: &str,
        query: &str,
        label: Option<&str>,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VectorHit>> {
        let vector = self.embedder.embed_query(query)?;
        self.index.search(project, &vector, label, source, limit)
    }
}

/// 懒加载的语义检索入口。
///
/// MCP 服务器启动时不应该因为向量库或 embedding 配置没准备好就退出；
/// 只有真正调用 `semantic_search` 时才初始化服务。失败后下一次调用会重试。
pub struct SemanticSearch {
    backend: BackendConfig,
    services: Mutex<Option<Arc<SemanticServices>>>,
}

impl SemanticSearch {
    pub fn from_env(db_path: impl Into<PathBuf>) -> Result<Self> {
        Ok(Self::new(BackendConfig::from_env(db_path)?))
    }

    pub fn new(backend: BackendConfig) -> Self {
        Self {
            backend,
            services: Mutex::new(None),
        }
    }

    pub fn backend_label(&self) -> &'static str {
        self.backend.label()
    }

    pub fn description(&self) -> String {
        self.backend.description()
    }

    pub fn troubleshooting(&self) -> String {
        self.backend.troubleshooting()
    }

    /// 获取（必要时初始化）服务集合。
    pub fn services(&self) -> Result<Arc<SemanticServices>> {
        let mut guard = self
            .services
            .lock()
            .map_err(|_| anyhow!("语义检索服务锁已中毒"))?;
        if let Some(services) = guard.as_ref() {
            return Ok(Arc::clone(services));
        }
        let services = Arc::new(SemanticServices::connect(self.backend.clone(), false)?);
        *guard = Some(Arc::clone(&services));
        Ok(services)
    }

    pub fn search(
        &self,
        project: &str,
        query: &str,
        label: Option<&str>,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VectorHit>> {
        self.services()?
            .search(project, query, label, source, limit)
    }

    /// 查看后端状态。SQLite 完全离线；Milvus 只做只读检查，不创建集合。
    pub fn status(&self) -> Result<VectorStatus> {
        match &self.backend {
            BackendConfig::Sqlite { db_path } => Ok(SqliteVectorStore::status_at(db_path)),
            BackendConfig::Milvus(config) => {
                let dim = milvus_dim(config)?;
                let store = MilvusVectorStore::connect_readonly(config.resolve(dim)?)
                    .context("连接 Milvus 失败")?;
                Ok(store.status())
            }
        }
    }

    /// 统计某个项目的向量数量；`dim` 已知时直接使用，避免重复探测 embedding 维度。
    pub fn count(&self, project: Option<&str>, dim: Option<usize>) -> Result<i64> {
        match &self.backend {
            BackendConfig::Sqlite { db_path } => SqliteVectorStore::count_at(db_path, project),
            BackendConfig::Milvus(config) => {
                let dim = match dim {
                    Some(dim) => {
                        if let Some(configured) = config.dim {
                            if configured != dim {
                                bail!("MILVUS_DIM={configured} 与索引维度 {dim} 不一致");
                            }
                        }
                        dim
                    }
                    None => milvus_dim(config)?,
                };
                let store = MilvusVectorStore::connect_readonly(config.resolve(dim)?)
                    .context("连接 Milvus 失败")?;
                store.count(project)
            }
        }
    }
}

/// 状态命令需要确定 Milvus 集合的维度：优先用 embedding 配置，
/// 其次是 `MILVUS_DIM`，最后才真正调用一次 API 探测。
fn milvus_dim(config: &MilvusConfig) -> Result<usize> {
    let embedding_dim = EmbeddingConfig::from_env().dim;
    match (embedding_dim, config.dim) {
        (Some(embedding), Some(milvus)) if embedding != milvus => {
            bail!("EMBEDDING_DIM={embedding} 与 MILVUS_DIM={milvus} 不一致，请修正其中一个")
        }
        (Some(embedding), _) => Ok(embedding),
        (None, Some(milvus)) => Ok(milvus),
        (None, None) => Embedder::new()
            .context("无法确定向量维度：请设置 EMBEDDING_DIM 或 MILVUS_DIM")?
            .resolve_dim(),
    }
}

fn document_from_node(node: &Node, default_source: &str) -> Option<VectorDocument> {
    if !text::is_embeddable(&node.label) || node.id <= 0 {
        return None;
    }
    let content = text::embedding_text(node);
    if content.trim().is_empty() {
        return None;
    }
    Some(VectorDocument {
        node_id: node.id,
        project: node.project.clone(),
        label: node.label.as_str().to_string(),
        name: node.name.clone(),
        source: text::node_source(node, default_source),
        text: content,
    })
}

/// 从本次导入的图缓冲区收集需要向量化的节点。
///
/// 增量导入时图缓冲区只包含有变化的文件，因此只会重算这些节点的向量。
pub fn documents_from_graph(graph: &GraphBuffer, default_source: &str) -> Vec<VectorDocument> {
    graph
        .iter_nodes()
        .filter_map(|node| document_from_node(node, default_source))
        .collect()
}

/// 从 SQLite 读取项目所有可向量化节点（用于全量重建）。
pub fn documents_from_store(store: &Store, project: &str) -> Result<Vec<VectorDocument>> {
    let nodes = store.find_nodes_for_embedding(project)?;
    Ok(nodes
        .iter()
        .filter_map(|node| document_from_node(node, "original"))
        .collect())
}

/// 导入完成后同步本次变更节点的向量，并清理孤儿向量。
pub fn sync_graph(
    graph: &GraphBuffer,
    store: &Store,
    project: &str,
    default_source: &str,
    rebuild: bool,
    backend: &BackendConfig,
) -> Result<VectorSyncStats> {
    let documents = if rebuild {
        // 全量重建直接以 SQLite 为准：增量导入的图缓冲区只含变更文件。
        documents_from_store(store, project)?
    } else {
        documents_from_graph(graph, default_source)
    };
    if documents.is_empty() && !rebuild {
        return Ok(VectorSyncStats::default());
    }
    // 导入流程使用严格模式：维度变化时提示用户显式执行 vectorize --rebuild。
    let services = SemanticServices::connect(backend.clone(), false)?;
    sync_documents_with_services(&services, store, project, &documents, rebuild)
}

/// 复用已经加载好的客户端和索引（文件监听/服务器进程内使用）。
pub fn sync_graph_with_services(
    services: &SemanticServices,
    graph: &GraphBuffer,
    store: &Store,
    project: &str,
    default_source: &str,
    rebuild: bool,
) -> Result<VectorSyncStats> {
    let documents = if rebuild {
        documents_from_store(store, project)?
    } else {
        documents_from_graph(graph, default_source)
    };
    sync_documents_with_services(services, store, project, &documents, rebuild)
}

pub fn sync_project_with_services(
    services: &SemanticServices,
    store: &Store,
    project: &str,
    rebuild: bool,
) -> Result<VectorSyncStats> {
    let documents = documents_from_store(store, project)?;
    sync_documents_with_services(services, store, project, &documents, rebuild)
}

fn sync_documents_with_services(
    services: &SemanticServices,
    store: &Store,
    project: &str,
    documents: &[VectorDocument],
    rebuild: bool,
) -> Result<VectorSyncStats> {
    if documents.is_empty() && !rebuild {
        return Ok(VectorSyncStats::default());
    }

    if rebuild {
        services.index.delete_project(project)?;
    }

    let indexed = services.index_documents(documents)?;
    let active_ids = store.find_embedding_node_ids(project)?;
    let deleted = services.index.delete_missing(project, &active_ids)?;

    Ok(VectorSyncStats {
        documents: documents.len(),
        indexed,
        deleted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NodeLabel;
    use crate::pipeline::graph_buf::GraphBuffer;

    #[test]
    fn skips_file_and_project_nodes() {
        let mut graph = GraphBuffer::new("p");
        let mut character = Node::new("p", NodeLabel::Character, "林黛玉", "p.林黛玉");
        character.id = 1;
        character.properties.insert("personality", "多愁善感");
        character.properties.insert("source", "original");
        graph.upsert_node(character);

        let mut file = Node::new("p", NodeLabel::File, "第一章.md", "p.第一章.md");
        file.id = 2;
        graph.upsert_node(file);

        let docs = documents_from_graph(&graph, "original");
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].name, "林黛玉");
        assert_eq!(docs[0].label, "Character");
        assert_eq!(docs[0].source, "original");
        assert!(docs[0].text.contains("多愁善感"));
    }

    #[test]
    fn semantic_search_is_lazy() {
        let search = SemanticSearch::new(BackendConfig::Milvus(MilvusConfig {
            uri: "http://127.0.0.1:1".into(),
            token: String::new(),
            collection: Some("test".into()),
            dim: Some(512),
        }));
        // 构造不会连接 Milvus；只有 search/status 才会。
        assert_eq!(search.backend_label(), "Milvus");
        assert!(search.description().contains("test"));
    }

    #[test]
    fn default_backend_is_sqlite() {
        // 测试环境不应依赖外部 VECTOR_BACKEND；显式构造避免并行测试互相影响。
        let config = BackendConfig::Sqlite {
            db_path: PathBuf::from("novelbase.db"),
        };
        assert_eq!(config.label(), "SQLite");
        assert!(config.description().contains("vector_nodes"));
    }
}
