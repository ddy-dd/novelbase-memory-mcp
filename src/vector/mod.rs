//! 语义向量检索（Milvus）
//!
//! 流程：
//!
//! ```text
//! Markdown 章节
//!   → 解析成 Node（角色/地点/场景/章节/伏笔...）
//!   → embedding_text() 拼出中文描述
//!   → 阿里云百炼 qwen3.7-text-embedding-flash 生成 1024 维向量
//!   → Milvus collection（HNSW + COSINE）
//!   → semantic_search 用自然语言查询
//! ```
//!
//! SQLite 仍然保存图结构、属性和原文溯源；Milvus 只负责向量和相似度检索。

pub mod embed;
pub mod milvus;
pub mod text;

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use std::sync::{Arc, Mutex};

use crate::models::Node;
use crate::pipeline::graph_buf::GraphBuffer;
use crate::store::Store;

pub use embed::{Embedder, EmbeddingConfig, DEFAULT_EMBEDDING_DIM, DEFAULT_MODEL};
pub use milvus::{MilvusConfig, MilvusStatus, MilvusVectorStore, VectorHit, VectorRecord};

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

/// 已连接的服务集合：Qwen Embedding 客户端 + Milvus。
///
/// 创建成本较高（HTTP 客户端、Milvus 建集合），应复用。
pub struct SemanticServices {
    pub embedder: Embedder,
    pub milvus: MilvusVectorStore,
}

impl SemanticServices {
    /// 先连 Milvus 再初始化 Embedding 客户端：配置缺失时尽早报错。
    pub fn connect(config: MilvusConfig) -> Result<Self> {
        let milvus = MilvusVectorStore::connect(config).context("初始化 Milvus 向量库失败")?;
        let embedder = Embedder::new().context("初始化 Qwen Embedding 客户端失败")?;
        Ok(Self { embedder, milvus })
    }

    /// 生成文档向量并写入 Milvus。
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

        self.milvus.upsert(&records)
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
        self.milvus.search(project, &vector, label, source, limit)
    }
}

/// 懒加载的语义检索入口。
///
/// MCP 服务器启动时不应该因为 Milvus 没起来就退出；只有真正调用
/// `semantic_search` 时才连接 Milvus 并加载模型。失败后下一次调用会重试。
pub struct SemanticSearch {
    config: MilvusConfig,
    services: Mutex<Option<Arc<SemanticServices>>>,
}

impl SemanticSearch {
    pub fn from_env() -> Self {
        Self::new(MilvusConfig::from_env())
    }

    pub fn new(config: MilvusConfig) -> Self {
        Self {
            config,
            services: Mutex::new(None),
        }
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
        let services = Arc::new(SemanticServices::connect(self.config.clone())?);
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

    /// 只检查 Milvus，不初始化 Embedding 客户端，也不会创建集合。
    pub fn status(&self) -> Result<MilvusStatus> {
        let milvus =
            MilvusVectorStore::connect_readonly(self.config.clone()).context("连接 Milvus 失败")?;
        Ok(milvus.status())
    }

    pub fn config(&self) -> &MilvusConfig {
        &self.config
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
    let services = SemanticServices::connect(MilvusConfig::from_env())?;
    sync_documents_with_services(&services, store, project, &documents, rebuild)
}

/// 从 SQLite 全量重建某个项目的向量。
pub fn sync_project(store: &Store, project: &str, rebuild: bool) -> Result<VectorSyncStats> {
    let documents = documents_from_store(store, project)?;
    if documents.is_empty() && !rebuild {
        return Ok(VectorSyncStats::default());
    }
    let services = SemanticServices::connect(MilvusConfig::from_env())?;
    sync_documents_with_services(&services, store, project, &documents, rebuild)
}

/// 复用已经加载好的模型和 Milvus 连接（文件监听/服务器进程内使用）。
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
        services.milvus.delete_project(project)?;
    }

    let indexed = services.index_documents(documents)?;
    let active_ids = store.find_embedding_node_ids(project)?;
    let deleted = services.milvus.delete_missing(project, &active_ids)?;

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
        let search = SemanticSearch::new(MilvusConfig {
            uri: "http://127.0.0.1:1".into(),
            token: String::new(),
            collection: "test".into(),
            dim: 512,
        });
        // 构造不会连接 Milvus；只有 search/status 才会。
        assert_eq!(search.config().dim, 512);
    }
}
