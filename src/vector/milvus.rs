//! Milvus 向量后端（可选）
//!
//! 只通过 HTTP 访问 Milvus（默认 `http://localhost:19530`），不引入 gRPC/异步运行时依赖。
//! Milvus 本身用 Docker Compose 启动，见项目根目录 `docker-compose.milvus.yml`。
//! 如果不设置 `VECTOR_BACKEND=milvus`，默认使用零依赖的 SQLite 本地向量库。
//!
//! 集合结构（collection）：
//!
//! | 字段 | 类型 | 说明 |
//! |------|------|------|
//! | `node_id` | Int64 / primary | SQLite 中的节点 ID |
//! | `project` | VarChar | 项目名，用于过滤 |
//! | `label` | VarChar | 节点类型（Character/Location/...） |
//! | `name` | VarChar | 节点名，便于直接展示 |
//! | `source` | VarChar | 原著/续写标记 |
//! | `vector` | FloatVector(dim) | 由所选 embedding 模型生成 |
//!
//! 索引：HNSW + COSINE。查询时用 `project == "..."` 过滤，保证多项目隔离。

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::backend::{VectorHit, VectorIndex, VectorRecord, VectorStatus};

/// 默认集合名带维度，模型维度变化时不会误用旧集合。
pub const DEFAULT_COLLECTION_PREFIX: &str = "novelbase_nodes";

const HTTP_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const UPSERT_BATCH: usize = 500;
const DELETE_BATCH: usize = 1000;
/// Milvus REST 的 query 分页要求 `limit + offset <= 16384`。
/// 小说知识图谱通常远小于这个规模；超过时只跳过孤儿向量清理，不影响检索。
const QUERY_PAGE: i64 = 4_096;
const QUERY_MAX_OFFSET: i64 = 12_288;
const LOAD_WAIT: Duration = Duration::from_secs(120);

/// Milvus 连接配置（维度可能尚未确定）。
#[derive(Clone)]
pub struct MilvusConfig {
    pub uri: String,
    pub token: String,
    /// 显式指定的集合名；`None` 时按维度生成 `novelbase_nodes_<dim>`。
    pub collection: Option<String>,
    /// 显式指定的维度；`None` 时跟随 embedding 实际维度。
    pub dim: Option<usize>,
}

/// 维度已经确定的 Milvus 配置。
#[derive(Clone)]
pub struct ResolvedMilvusConfig {
    pub uri: String,
    pub token: String,
    pub collection: String,
    pub dim: usize,
}

impl std::fmt::Debug for MilvusConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MilvusConfig")
            .field("uri", &self.uri)
            .field(
                "token",
                &if self.token.trim().is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field("collection", &self.collection)
            .field("dim", &self.dim)
            .finish()
    }
}

impl std::fmt::Debug for ResolvedMilvusConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedMilvusConfig")
            .field("uri", &self.uri)
            .field(
                "token",
                &if self.token.trim().is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field("collection", &self.collection)
            .field("dim", &self.dim)
            .finish()
    }
}

impl Default for MilvusConfig {
    fn default() -> Self {
        Self::from_env()
    }
}

impl MilvusConfig {
    pub fn from_env() -> Self {
        let uri =
            non_empty_env("MILVUS_URI").unwrap_or_else(|| "http://localhost:19530".to_string());
        let token = non_empty_env("MILVUS_TOKEN").unwrap_or_else(|| "root:Milvus".to_string());
        let collection = non_empty_env("MILVUS_COLLECTION");
        let dim = non_empty_env("MILVUS_DIM")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|value| *value > 0);

        Self {
            uri,
            token,
            collection,
            dim,
        }
    }

    /// 用 embedding 的实际维度补全配置。
    ///
    /// `MILVUS_DIM` 是可选的“期望值”：填了就必须和 embedding 维度一致，
    /// 以免把 768 维向量写进 1024 维集合。
    pub fn resolve(&self, embedding_dim: usize) -> Result<ResolvedMilvusConfig> {
        if embedding_dim == 0 {
            bail!("embedding 维度不能为 0");
        }
        if let Some(configured) = self.dim {
            if configured != embedding_dim {
                bail!(
                    "MILVUS_DIM={configured} 与 embedding 实际维度 {embedding_dim} 不一致。\n\
                     请删除 MILVUS_DIM、改成 {embedding_dim}，或换回 {configured} 维的 embedding 模型"
                );
            }
        }
        let collection = self
            .collection
            .clone()
            .unwrap_or_else(|| format!("{DEFAULT_COLLECTION_PREFIX}_{embedding_dim}"));
        Ok(ResolvedMilvusConfig {
            uri: self.uri.clone(),
            token: self.token.clone(),
            collection,
            dim: embedding_dim,
        })
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

/// 同步的 Milvus 客户端。内部使用 `ureq`，可以在 MCP/CLI 的同步代码里直接调用。
pub struct MilvusVectorStore {
    agent: ureq::Agent,
    uri: String,
    token: String,
    collection: String,
    dim: usize,
}

impl MilvusVectorStore {
    /// 只建立客户端，不创建/加载集合。`vector-status` 使用，避免状态检查产生副作用。
    pub fn connect_readonly(config: ResolvedMilvusConfig) -> Result<Self> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout(HTTP_TIMEOUT)
            .build();

        let store = Self {
            agent,
            uri: config.uri,
            token: config.token,
            collection: config.collection,
            dim: config.dim,
        };

        store.collection_exists().with_context(|| {
            format!(
                "连接 Milvus 失败（{}）。请先启动：docker compose -f docker-compose.milvus.yml up -d",
                store.uri
            )
        })?;
        Ok(store)
    }

    /// 连接 Milvus，集合不存在时自动创建并加载。
    pub fn connect(config: ResolvedMilvusConfig) -> Result<Self> {
        let store = Self::connect_readonly(config)?;
        if !store.collection_exists()? {
            store.create_collection()?;
        }
        store.ensure_loaded()?;
        Ok(store)
    }

    pub fn uri(&self) -> &str {
        &self.uri
    }

    pub fn collection(&self) -> &str {
        &self.collection
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// 批量写入或更新记录（按 node_id upsert）。
    pub fn upsert(&self, records: &[VectorRecord]) -> Result<usize> {
        if records.is_empty() {
            return Ok(0);
        }
        for record in records {
            if record.vector.len() != self.dim {
                bail!(
                    "节点 {} 的向量是 {} 维，但集合 {} 期望 {} 维",
                    record.node_id,
                    record.vector.len(),
                    self.collection,
                    self.dim
                );
            }
        }

        let mut total = 0usize;
        for chunk in records.chunks(UPSERT_BATCH) {
            let data: Vec<Value> = chunk
                .iter()
                .map(|record| {
                    json!({
                        "node_id": record.node_id,
                        "project": record.project,
                        "label": record.label,
                        "name": record.name,
                        "source": record.source,
                        "vector": record.vector,
                    })
                })
                .collect();

            let response = self.post(
                "/v2/vectordb/entities/upsert",
                &json!({
                    "collectionName": self.collection,
                    "data": data,
                }),
            )?;
            let count = response
                .get("upsertCount")
                .and_then(Value::as_i64)
                .unwrap_or(chunk.len() as i64);
            total = total.saturating_add(count.max(0) as usize);
        }

        // 不主动 flush：Milvus 3.0 对 flush 有严格限流（约 0.1 次/秒），
        // 频繁导入会收到 rate limit 错误。Milvus 的检索会读取 growing segment，
        // 新写入的向量通常立即可见；需要在运维层强制落盘时再手动 flush。
        Ok(total)
    }

    /// 删除整个项目的向量。
    pub fn delete_project(&self, project: &str) -> Result<usize> {
        let filter = format!("project == {}", quote(project));
        let response = self.post(
            "/v2/vectordb/entities/delete",
            &json!({
                "collectionName": self.collection,
                "filter": filter,
            }),
        )?;
        Ok(response
            .get("deleteCount")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as usize)
    }

    /// 按节点 ID 删除向量。
    pub fn delete_ids(&self, node_ids: &[i64]) -> Result<usize> {
        let mut total = 0usize;
        for chunk in node_ids.chunks(DELETE_BATCH) {
            let ids = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let response = self.post(
                "/v2/vectordb/entities/delete",
                &json!({
                    "collectionName": self.collection,
                    "filter": format!("node_id in [{ids}]"),
                }),
            )?;
            total = total.saturating_add(
                response
                    .get("deleteCount")
                    .and_then(Value::as_i64)
                    .unwrap_or(chunk.len() as i64)
                    .max(0) as usize,
            );
        }
        Ok(total)
    }

    /// 删除项目中已不在 SQLite 里的“孤儿向量”。
    pub fn delete_missing(&self, project: &str, active_ids: &[i64]) -> Result<usize> {
        let existing = match self.list_project_ids(project) {
            Ok(ids) => ids,
            Err(error) => {
                // 清理是尽力而为；超过 REST 分页上限时不要让导入失败。
                log::warn!("跳过项目 {project} 的孤儿向量清理: {error:#}");
                return Ok(0);
            }
        };
        let active: HashSet<i64> = active_ids.iter().copied().collect();
        let stale: Vec<i64> = existing
            .into_iter()
            .filter(|node_id| !active.contains(node_id))
            .collect();
        if stale.is_empty() {
            return Ok(0);
        }
        self.delete_ids(&stale)
    }

    /// 列出项目中所有向量的 node_id（分页，避免一次返回过多）。
    pub fn list_project_ids(&self, project: &str) -> Result<Vec<i64>> {
        let filter = format!("project == {}", quote(project));
        let mut ids = Vec::new();
        let mut offset = 0i64;

        loop {
            let response = self.post(
                "/v2/vectordb/entities/query",
                &json!({
                    "collectionName": self.collection,
                    "filter": filter,
                    "outputFields": ["node_id"],
                    "limit": QUERY_PAGE,
                    "offset": offset,
                    "consistencyLevel": "Strong",
                }),
            )?;
            let rows = response.as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                break;
            }
            let row_count = rows.len();
            for row in rows {
                if let Some(node_id) = row
                    .get("node_id")
                    .or_else(|| row.get("id"))
                    .and_then(Value::as_i64)
                {
                    ids.push(node_id);
                }
            }
            if row_count < QUERY_PAGE as usize {
                break;
            }
            if offset >= QUERY_MAX_OFFSET {
                bail!(
                    "项目 {} 的向量数超过 Milvus REST 单次分页上限（16384），跳过孤儿向量清理",
                    project
                );
            }
            offset += QUERY_PAGE;
        }
        Ok(ids)
    }

    /// 统计集合中（或某个项目中）的向量数量。
    pub fn count(&self, project: Option<&str>) -> Result<i64> {
        let mut body = json!({
            "collectionName": self.collection,
            "outputFields": ["count(*)"],
            "consistencyLevel": "Strong",
        });
        if let Some(project) = project {
            body["filter"] = json!(format!("project == {}", quote(project)));
        }
        let response = self.post("/v2/vectordb/entities/query", &body)?;
        let count = response
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("count(*)"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Ok(count)
    }

    /// 语义检索：按项目（可选标签/来源）过滤，返回最相似的节点。
    pub fn search(
        &self,
        project: &str,
        query_vector: &[f32],
        label: Option<&str>,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VectorHit>> {
        if query_vector.len() != self.dim {
            bail!(
                "查询向量是 {} 维，但集合 {} 期望 {} 维",
                query_vector.len(),
                self.collection,
                self.dim
            );
        }

        let mut filters = vec![format!("project == {}", quote(project))];
        if let Some(label) = label {
            filters.push(format!("label == {}", quote(label)));
        }
        if let Some(source) = source {
            filters.push(format!("source == {}", quote(source)));
        }

        let response = self.post(
            "/v2/vectordb/entities/search",
            &json!({
                "collectionName": self.collection,
                "data": [query_vector],
                "annsField": "vector",
                "filter": filters.join(" and "),
                "limit": limit.max(1),
                "consistencyLevel": "Strong",
                "outputFields": ["node_id", "label", "name", "source"],
                "searchParams": {
                    "metricType": "COSINE",
                    "params": {"ef": "64"}
                }
            }),
        )?;

        let mut hits = parse_search_hits(&response);
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit.max(1));
        Ok(hits)
    }

    /// 删除整个集合（测试/重建时使用）。
    #[cfg(test)]
    pub fn drop_collection(&self) -> Result<()> {
        self.post(
            "/v2/vectordb/collections/drop",
            &json!({"collectionName": self.collection}),
        )?;
        Ok(())
    }

    /// 等待集合加载完成（新建集合或重启后可能需要几秒）。
    fn ensure_loaded(&self) -> Result<()> {
        if self.is_loaded()? {
            return Ok(());
        }
        self.post(
            "/v2/vectordb/collections/load",
            &json!({"collectionName": self.collection}),
        )?;

        let deadline = Instant::now() + LOAD_WAIT;
        while Instant::now() < deadline {
            if self.is_loaded()? {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        bail!(
            "等待 Milvus 集合 {} 加载超时（{} 秒）",
            self.collection,
            LOAD_WAIT.as_secs()
        )
    }

    fn is_loaded(&self) -> Result<bool> {
        let response = self.post(
            "/v2/vectordb/collections/get_load_state",
            &json!({"collectionName": self.collection}),
        )?;
        let state = response
            .get("loadState")
            .and_then(Value::as_str)
            .unwrap_or("");
        Ok(state == "LoadStateLoaded")
    }

    fn collection_exists(&self) -> Result<bool> {
        let response = self.post(
            "/v2/vectordb/collections/has",
            &json!({"collectionName": self.collection}),
        )?;
        Ok(response
            .get("has")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    fn create_collection(&self) -> Result<()> {
        let body = create_collection_body(&self.collection, self.dim);
        self.post("/v2/vectordb/collections/create", &body)
            .with_context(|| format!("创建 Milvus 集合 {} 失败", self.collection))?;
        Ok(())
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let url = format!("{}{}", self.uri.trim_end_matches('/'), path);
        let mut request = self
            .agent
            .post(&url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json");
        if !self.token.is_empty() {
            request = request.set("Authorization", &format!("Bearer {}", self.token));
        }

        let response = request
            .send_json(body)
            .map_err(|error| http_error(&url, error))?;
        let value: Value = response
            .into_json()
            .with_context(|| format!("解析 Milvus 响应失败（{path}）"))?;

        let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
        if code != 0 {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            bail!("Milvus API 错误（{path}）：{message}（code {code}）");
        }

        Ok(value.get("data").cloned().unwrap_or(Value::Null))
    }
}

impl VectorIndex for MilvusVectorStore {
    fn describe(&self) -> String {
        format!(
            "Milvus（{} / 集合 {}，{} 维）",
            self.uri(),
            self.collection(),
            self.dim()
        )
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn upsert(&self, records: &[VectorRecord]) -> Result<usize> {
        MilvusVectorStore::upsert(self, records)
    }

    fn search(
        &self,
        project: &str,
        query_vector: &[f32],
        label: Option<&str>,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VectorHit>> {
        MilvusVectorStore::search(self, project, query_vector, label, source, limit)
    }

    fn delete_project(&self, project: &str) -> Result<usize> {
        MilvusVectorStore::delete_project(self, project)
    }

    fn delete_missing(&self, project: &str, active_ids: &[i64]) -> Result<usize> {
        MilvusVectorStore::delete_missing(self, project, active_ids)
    }

    fn count(&self, project: Option<&str>) -> Result<i64> {
        MilvusVectorStore::count(self, project)
    }

    fn status(&self) -> VectorStatus {
        let exists = self.collection_exists().unwrap_or(false);
        let ready = if exists {
            self.is_loaded().unwrap_or(false)
        } else {
            false
        };
        let vector_count = if exists { self.count(None).ok() } else { None };
        VectorStatus {
            backend: "Milvus".into(),
            location: self.uri.clone(),
            target: self.collection.clone(),
            dim: Some(self.dim),
            exists,
            ready,
            vector_count,
        }
    }
}

fn http_error(url: &str, error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            anyhow!("Milvus HTTP {code}（{url}）：{body}")
        }
        other => anyhow!(
            "无法连接 Milvus（{url}）：{other}\n请先运行：docker compose -f docker-compose.milvus.yml up -d"
        ),
    }
}

/// 生成创建集合的请求体（抽出来便于单元测试）。
fn create_collection_body(collection: &str, dim: usize) -> Value {
    json!({
        "collectionName": collection,
        "description": "novelbase semantic vectors",
        "schema": {
            "autoId": false,
            "enableDynamicField": false,
            "fields": [
                {
                    "fieldName": "node_id",
                    "dataType": "Int64",
                    "isPrimary": true
                },
                {
                    "fieldName": "project",
                    "dataType": "VarChar",
                    "elementTypeParams": {"max_length": 256}
                },
                {
                    "fieldName": "label",
                    "dataType": "VarChar",
                    "elementTypeParams": {"max_length": 64}
                },
                {
                    "fieldName": "name",
                    "dataType": "VarChar",
                    "elementTypeParams": {"max_length": 2048}
                },
                {
                    "fieldName": "source",
                    "dataType": "VarChar",
                    "elementTypeParams": {"max_length": 64}
                },
                {
                    "fieldName": "vector",
                    "dataType": "FloatVector",
                    "elementTypeParams": {"dim": dim.to_string()}
                }
            ]
        },
        "indexParams": [
            {
                "fieldName": "vector",
                "indexName": "vector_idx",
                "metricType": "COSINE",
                "indexType": "HNSW",
                "params": {"M": "16", "efConstruction": "200"}
            }
        ]
    })
}

/// Milvus 的过滤表达式字符串转义。
fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// 兼容两种返回形态：单查询向量时是扁平数组，多查询向量时是数组的数组。
fn parse_search_hits(data: &Value) -> Vec<VectorHit> {
    let mut hits = Vec::new();
    let Some(rows) = data.as_array() else {
        return hits;
    };

    for item in rows {
        if let Some(nested) = item.as_array() {
            for row in nested {
                if let Some(hit) = parse_search_row(row) {
                    hits.push(hit);
                }
            }
        } else if let Some(hit) = parse_search_row(item) {
            hits.push(hit);
        }
    }
    hits
}

fn parse_search_row(row: &Value) -> Option<VectorHit> {
    let node_id = row
        .get("node_id")
        .or_else(|| row.get("id"))
        .and_then(Value::as_i64)?;
    let score = row
        .get("distance")
        .or_else(|| row.get("score"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    Some(VectorHit {
        node_id,
        score,
        label: row
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        name: row
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        source: row
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_escapes_special_chars() {
        assert_eq!(quote("红楼梦"), "\"红楼梦\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote("a\\b"), "\"a\\\\b\"");
    }

    #[test]
    fn create_body_has_expected_schema() {
        let body = create_collection_body("novelbase_nodes_1024", 1024);
        assert_eq!(body["collectionName"], "novelbase_nodes_1024");
        assert_eq!(body["schema"]["fields"][0]["fieldName"], "node_id");
        assert_eq!(body["schema"]["fields"][5]["dataType"], "FloatVector");
        assert_eq!(
            body["schema"]["fields"][5]["elementTypeParams"]["dim"],
            "1024"
        );
        assert_eq!(body["indexParams"][0]["metricType"], "COSINE");
    }

    #[test]
    fn parses_flat_and_nested_search_results() {
        let flat = json!([
            {"node_id": 1, "distance": 0.81, "label": "Character", "name": "林黛玉", "source": "original"}
        ]);
        let hits = parse_search_hits(&flat);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node_id, 1);
        assert!((hits[0].score - 0.81).abs() < 1e-9);

        let nested = json!([[
            {"id": 2, "distance": 0.72, "label": "Location", "name": "大观园"}
        ]]);
        let hits = parse_search_hits(&nested);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node_id, 2);
        assert_eq!(hits[0].name, "大观园");
    }

    #[test]
    fn config_follows_embedding_dimension() {
        let config = MilvusConfig {
            uri: "http://localhost:19530".into(),
            token: "root:Milvus".into(),
            collection: None,
            dim: None,
        };
        let resolved = config.resolve(768).unwrap();
        assert_eq!(resolved.dim, 768);
        assert_eq!(resolved.collection, "novelbase_nodes_768");

        let config = MilvusConfig {
            collection: Some("custom".into()),
            dim: Some(1024),
            ..config
        };
        assert!(config.resolve(768).is_err());
        assert_eq!(config.resolve(1024).unwrap().collection, "custom");
    }

    #[test]
    #[ignore = "需要本地 Milvus：docker compose -f docker-compose.milvus.yml up -d"]
    fn milvus_roundtrip_integration() {
        let collection = format!(
            "novelbase_it_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        );
        let config = MilvusConfig {
            uri: std::env::var("MILVUS_URI").unwrap_or_else(|_| "http://localhost:19530".into()),
            token: std::env::var("MILVUS_TOKEN").unwrap_or_else(|_| "root:Milvus".into()),
            collection: Some(collection.clone()),
            dim: Some(512),
        }
        .resolve(512)
        .expect("解析 Milvus 配置失败");
        let store = MilvusVectorStore::connect(config).expect("连接 Milvus 失败");

        let records: Vec<VectorRecord> = [1_i64, 2, 3]
            .into_iter()
            .map(|node_id| VectorRecord {
                node_id,
                project: "integration".into(),
                label: "Character".into(),
                name: format!("角色{node_id}"),
                source: "original".into(),
                vector: vec![0.01; 512],
            })
            .collect();
        store.upsert(&records).expect("写入向量失败");

        let hits = store
            .search("integration", &vec![0.01; 512], None, None, 5)
            .expect("检索失败");
        assert_eq!(hits.len(), 3);

        store.delete_ids(&[2]).expect("按 ID 删除失败");
        // 3 是孤儿向量：SQLite 活跃集合只有 1，应该被清理。
        let deleted = store
            .delete_missing("integration", &[1])
            .expect("清理孤儿向量失败");
        assert_eq!(deleted, 1);

        let hits = store
            .search("integration", &vec![0.01; 512], None, None, 5)
            .expect("检索失败");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node_id, 1);

        store.delete_project("integration").expect("删除失败");
        store.drop_collection().expect("删除集合失败");
    }
}
