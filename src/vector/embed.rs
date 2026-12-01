//! Embedding 客户端
//!
//! 不绑定任何一家厂商：只要服务提供 OpenAI 兼容的 `POST /embeddings`，
//! 就可以用来生成向量。云端（阿里云百炼、OpenAI、SiliconFlow、智谱……）
//! 和本地服务（Ollama、LM Studio、vLLM、Xinference……）都走同一套配置。
//!
//! 支持三种请求/响应格式，按 `EMBEDDING_URL` 自动识别，也可以用
//! `EMBEDDING_API` 显式指定：
//!
//! | `EMBEDDING_API` | 请求 | 响应 | 典型服务 |
//! |-----------------|------|------|----------|
//! | `openai` / 自动 | `{"model","input":[...]}` | `data[].embedding` | OpenAI、百炼兼容模式、Ollama `/v1`、LM Studio、vLLM |
//! | `dashscope` | `{"model","input":{"texts":[...]}}` | `output.embeddings[].embedding` | 百炼原生接口 |
//! | `ollama` | `{"model","input":[...]}` | `embeddings:[[...]]` | Ollama 原生 `/api/embed` |
//!
//! 所有配置都来自环境变量（支持 `.env`）。没有默认厂商，也不下载任何本地模型；
//! 想用本地模型时，启动任意 OpenAI 兼容的本地服务即可。

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

/// 单次请求的默认批大小。百炼原生接口上限是 20；其他服务可以调大。
pub const DEFAULT_BATCH_SIZE: usize = 20;
pub const DEFAULT_AUTH_HEADER: &str = "Authorization";
pub const DEFAULT_AUTH_PREFIX: &str = "Bearer";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 120;
const MAX_RETRIES: usize = 3;

/// Embedding 接口的请求/响应格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingApi {
    /// OpenAI 兼容：`data[].embedding`。
    OpenAi,
    /// 百炼原生：`output.embeddings[].embedding`。
    DashScope,
    /// Ollama 原生：`embeddings: [[...]]`。
    Ollama,
}

impl EmbeddingApi {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::DashScope => "dashscope",
            Self::Ollama => "ollama",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai" | "openai-compatible" | "compatible" => Some(Self::OpenAi),
            "dashscope" | "dashscope-native" | "native" => Some(Self::DashScope),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }

    fn detect(url: &str) -> Self {
        let lower = url.to_ascii_lowercase();
        if lower.contains("/services/embeddings") {
            Self::DashScope
        } else if lower.contains("/api/embed") {
            Self::Ollama
        } else {
            Self::OpenAi
        }
    }
}

/// Embedding 配置。全部可以通过环境变量覆盖。
#[derive(Clone)]
pub struct EmbeddingConfig {
    /// 请求/响应格式。
    pub api: EmbeddingApi,
    /// API Key。本地服务通常可以留空。
    pub api_key: String,
    /// 完整的 Embedding 接口 URL。
    pub url: String,
    /// 模型名。
    pub model: String,
    /// 向量维度。`None` 表示自动探测（首次调用时从响应中学习）。
    pub dim: Option<usize>,
    /// 单批文本数量。
    pub batch_size: usize,
    /// 认证头名称，默认 `Authorization`；Azure 可用 `api-key`。
    pub auth_header: String,
    /// 认证前缀，默认 `Bearer`；`api-key` 场景可留空。
    pub auth_prefix: String,
    /// HTTP 请求超时（秒）。
    pub timeout_secs: u64,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self::from_env()
    }
}

impl std::fmt::Debug for EmbeddingConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbeddingConfig")
            .field("api", &self.api)
            .field(
                "api_key",
                &if self.api_key.trim().is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field("url", &self.url)
            .field("model", &self.model)
            .field("dim", &self.dim)
            .field("batch_size", &self.batch_size)
            .field("auth_header", &self.auth_header)
            .field("auth_prefix", &self.auth_prefix)
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

impl EmbeddingConfig {
    pub fn from_env() -> Self {
        let url = first_usable_env(&[
            "EMBEDDING_URL",
            "QWEN_EMBEDDING_URL",
            "DASHSCOPE_EMBEDDING_URL",
        ])
        .unwrap_or_default();

        let api_override = first_usable_env(&["EMBEDDING_API"]);
        let api = api_override
            .as_deref()
            .and_then(EmbeddingApi::parse)
            .unwrap_or_else(|| EmbeddingApi::detect(&url));
        if let Some(value) = api_override {
            if EmbeddingApi::parse(&value).is_none() {
                log::warn!(
                    "未知的 EMBEDDING_API={value}，可选 openai/dashscope/ollama；已按 URL 自动识别"
                );
            }
        }

        // 通用变量优先；只有对标了百炼的 URL 才回退到 QWEN_*/DASHSCOPE_*，
        // 避免把百炼 Key 误发给其他厂商。
        let api_key = first_usable_env(&["EMBEDDING_API_KEY"])
            .or_else(|| {
                let lower = url.to_ascii_lowercase();
                if api == EmbeddingApi::DashScope || lower.contains("dashscope.aliyuncs.com") {
                    first_usable_env(&["QWEN_API_KEY", "DASHSCOPE_API_KEY"])
                } else if lower.contains("api.openai.com") || lower.contains("openai.azure.com") {
                    first_usable_env(&["OPENAI_API_KEY"])
                } else {
                    // 不把某家厂商的 Key 悄悄发给另一个地址。
                    None
                }
            })
            .unwrap_or_default();

        let model = first_usable_env(&[
            "EMBEDDING_MODEL",
            "QWEN_EMBEDDING_MODEL",
            "DASHSCOPE_EMBEDDING_MODEL",
        ])
        .unwrap_or_default();

        // 注意：`MILVUS_DIM` 只用于 Milvus 集合，不参与 embedding 维度推断，
        // 否则切换到 SQLite + 本地模型时会误用旧的 Milvus 维度。
        let dim = first_usable_env(&["EMBEDDING_DIM", "QWEN_EMBEDDING_DIM", "EMBEDDING_DIMENSION"])
            .and_then(|value| parse_dim(&value));

        let batch_size = first_env(&["EMBEDDING_BATCH_SIZE"])
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_BATCH_SIZE)
            .clamp(1, 2048);

        let auth_header = std::env::var("EMBEDDING_AUTH_HEADER")
            .unwrap_or_else(|_| DEFAULT_AUTH_HEADER.to_string());
        let auth_prefix = std::env::var("EMBEDDING_AUTH_PREFIX")
            .unwrap_or_else(|_| DEFAULT_AUTH_PREFIX.to_string());
        let timeout_secs = first_env(&["EMBEDDING_TIMEOUT_SECS"])
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_HTTP_TIMEOUT_SECS);

        Self {
            api,
            api_key,
            url,
            model,
            dim,
            batch_size,
            auth_header,
            auth_prefix,
            timeout_secs,
        }
    }

    /// 校验必填项。缺少配置时给出可直接照做的提示。
    pub fn validate(&self) -> Result<()> {
        if is_placeholder(&self.url) {
            bail!(
                "未配置 EMBEDDING_URL。请选择任意 OpenAI 兼容的 Embedding 服务，例如：\n\
                 \n\
                 阿里云百炼（OpenAI 兼容）:\n\
                   EMBEDDING_URL=https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings\n\
                   EMBEDDING_MODEL=qwen3.7-text-embedding-flash\n\
                 OpenAI:\n\
                   EMBEDDING_URL=https://api.openai.com/v1/embeddings\n\
                   EMBEDDING_MODEL=text-embedding-3-small\n\
                 本地 Ollama:\n\
                   EMBEDDING_URL=http://localhost:11434/v1/embeddings\n\
                   EMBEDDING_MODEL=nomic-embed-text\n\
                 \n\
                 完整示例见 .env.example 和 docs/vector.md"
            );
        }
        if is_placeholder(&self.model) {
            bail!(
                "未配置 EMBEDDING_MODEL。请填写服务商要求的模型名，例如：\n\
                 qwen3.7-text-embedding-flash / text-embedding-3-small / nomic-embed-text"
            );
        }
        if self.dim == Some(0) {
            bail!("EMBEDDING_DIM 必须大于 0，或留空/设为 auto 自动探测");
        }
        if self.api == EmbeddingApi::DashScope && !self.has_api_key() {
            bail!(
                "百炼原生接口需要 EMBEDDING_API_KEY。\n\
                 如果使用百炼的 OpenAI 兼容地址（/compatible-mode/v1/embeddings），\n\
                 请设置 EMBEDDING_API=openai，或直接删除 EMBEDDING_API 让程序自动识别。"
            );
        }
        if !self.auth_header.trim().is_empty()
            && !self
                .auth_header
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            bail!(
                "EMBEDDING_AUTH_HEADER 不是合法的 HTTP 头名称: {}",
                self.auth_header
            );
        }
        if self.auth_prefix.contains('\r') || self.auth_prefix.contains('\n') {
            bail!("EMBEDDING_AUTH_PREFIX 不能包含换行符");
        }
        if self.api_key.contains('\r') || self.api_key.contains('\n') {
            bail!("EMBEDDING_API_KEY 不能包含换行符");
        }
        Ok(())
    }

    /// 是否已经填写了 URL 和模型。Key 对本地服务是可选的。
    pub fn is_configured(&self) -> bool {
        !is_placeholder(&self.url) && !is_placeholder(&self.model)
    }

    /// 是否填写了真实的 API Key（排除 `.env.example` 的 `YOUR_*` 占位符）。
    pub fn has_api_key(&self) -> bool {
        !is_placeholder(&self.api_key)
    }

    /// 当前是否指向本机服务（用于判断 Key 是否通常可以留空）。
    pub fn is_local(&self) -> bool {
        let lower = self.url.to_ascii_lowercase();
        lower.contains("://localhost")
            || lower.contains("://127.0.0.1")
            || lower.contains("://0.0.0.0")
            || lower.contains("://[::1]")
    }

    fn effective_batch_size(&self) -> usize {
        if self.api == EmbeddingApi::DashScope {
            self.batch_size.min(20)
        } else {
            self.batch_size
        }
    }

    fn auth_value(&self) -> Option<String> {
        if !self.has_api_key() || self.auth_header.trim().is_empty() {
            return None;
        }
        let key = self.api_key.trim();
        let prefix = self.auth_prefix.trim();
        if prefix.is_empty() {
            Some(key.to_string())
        } else {
            Some(format!("{prefix} {key}"))
        }
    }
}

fn first_env(keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| std::env::var(key).ok())
        .filter(|value| !value.trim().is_empty())
}

/// 跳过空值和 `.env.example` 的 `YOUR_*` 占位符，继续尝试下一个变量名。
fn first_usable_env(keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() && !is_placeholder(&value) {
                return Some(value);
            }
        }
    }
    None
}

fn is_placeholder(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || value.starts_with("YOUR_")
}

fn parse_dim(value: &str) -> Option<usize> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        return None;
    }
    value.parse::<usize>().ok().filter(|value| *value > 0)
}

fn normalized_url(url: &str, api: EmbeddingApi) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // 保留查询串（Azure OpenAI 的 ?api-version=... 等）。
    let (path, query) = match trimmed.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (trimmed, None),
    };
    let path = path.trim_end_matches('/');

    let normalized = match api {
        EmbeddingApi::DashScope | EmbeddingApi::Ollama => path.to_string(),
        EmbeddingApi::OpenAi => {
            if path.ends_with("/embeddings") {
                path.to_string()
            } else {
                format!("{path}/embeddings")
            }
        }
    };
    match query {
        Some(query) => format!("{normalized}?{query}"),
        None => normalized,
    }
}

/// 云端/本地 embedding 客户端。可复用于 CLI、MCP、Web UI 和文件监听。
pub struct Embedder {
    agent: ureq::Agent,
    config: EmbeddingConfig,
    url: String,
    /// 自动探测到的维度；配置里显式指定时也会记录，便于状态展示。
    dim: Mutex<Option<usize>>,
}

impl Embedder {
    /// 从环境变量读取配置并创建客户端。不会发起网络请求。
    pub fn new() -> Result<Self> {
        Self::new_with_config(EmbeddingConfig::from_env())
    }

    pub fn new_with_config(config: EmbeddingConfig) -> Result<Self> {
        config.validate()?;
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout(Duration::from_secs(config.timeout_secs))
            .build();
        let url = normalized_url(&config.url, config.api);
        let dim = config.dim;
        Ok(Self {
            agent,
            config,
            url,
            dim: Mutex::new(dim),
        })
    }

    /// 已知的向量维度；自动探测之前是 `None`。
    pub fn dim_if_known(&self) -> Option<usize> {
        self.dim.lock().ok().and_then(|guard| *guard)
    }

    /// 获取向量维度。配置里没有写维度时，用一条探测文本调用 API 后缓存。
    pub fn resolve_dim(&self) -> Result<usize> {
        if let Some(dim) = self.dim_if_known() {
            return Ok(dim);
        }
        let probe = "novelbase embedding dimension probe".to_string();
        let vectors = self.embed_documents(&[probe])?;
        vectors
            .first()
            .map(Vec::len)
            .filter(|dim| *dim > 0)
            .ok_or_else(|| anyhow!("Embedding API 没有返回有效的向量维度"))
    }

    /// 批量生成文档向量。自动按 `EMBEDDING_BATCH_SIZE` 切分。
    pub fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let mut vectors = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(self.config.effective_batch_size()) {
            let body = request_body(&self.config, chunk);
            let response = self.post_with_retry(&body)?;
            let mut batch = parse_embeddings_response(&response, chunk.len())
                .context("解析 Embedding API 响应失败")?;
            self.observe_dim(&batch)?;
            vectors.append(&mut batch);
        }

        Ok(vectors)
    }

    /// 生成单条查询向量。
    pub fn embed_query(&self, text: &str) -> Result<Vec<f32>> {
        let mut vectors = self.embed_documents(&[text.to_string()])?;
        vectors
            .pop()
            .ok_or_else(|| anyhow!("Embedding API 没有返回查询向量"))
    }

    fn observe_dim(&self, vectors: &[Vec<f32>]) -> Result<usize> {
        let Some(first) = vectors.first() else {
            bail!("Embedding API 返回了空向量列表");
        };
        let dim = first.len();
        if dim == 0 {
            bail!("Embedding API 返回了 0 维向量");
        }
        if let Some(odd) = vectors.iter().find(|vector| vector.len() != dim) {
            bail!("同一次响应中的向量维度不一致：{} vs {}", dim, odd.len());
        }
        if let Some(expected) = self.config.dim {
            if dim != expected {
                bail!(
                    "Embedding 返回 {dim} 维向量，但 EMBEDDING_DIM 配置为 {expected}。\n\
                     请修正 EMBEDDING_DIM，或留空/设为 auto 让程序自动探测"
                );
            }
        }

        let mut guard = self
            .dim
            .lock()
            .map_err(|_| anyhow!("Embedding 维度缓存锁已中毒"))?;
        match *guard {
            Some(existing) if existing != dim => bail!(
                "Embedding 维度从 {existing} 变为 {dim}。\n\
                 切换模型后请用 `cli vectorize --rebuild` 重建向量索引"
            ),
            _ => *guard = Some(dim),
        }
        Ok(dim)
    }

    fn post_with_retry(&self, body: &Value) -> Result<Value> {
        let mut last_error = None;

        for attempt in 0..MAX_RETRIES {
            let mut request = self
                .agent
                .post(&self.url)
                .set("Content-Type", "application/json")
                .set("Accept", "application/json");
            if let Some(value) = self.config.auth_value() {
                request = request.set(&self.config.auth_header, &value);
            }

            match request.send_json(body) {
                Ok(response) => {
                    let value: Value = response
                        .into_json()
                        .context("Embedding API 返回的不是合法 JSON")?;
                    check_api_error(&value)?;
                    return Ok(value);
                }
                Err(ureq::Error::Status(code, response))
                    if (code == 429 || code >= 500) && attempt + 1 < MAX_RETRIES =>
                {
                    let body = response.into_string().unwrap_or_default();
                    last_error = Some(anyhow!(
                        "Embedding API HTTP {code}: {}",
                        body.chars().take(500).collect::<String>()
                    ));
                    let wait = Duration::from_millis(500 * (1 << attempt));
                    log::warn!("Embedding API 限流/临时错误，{:?} 后重试", wait);
                    std::thread::sleep(wait);
                }
                Err(error) => return Err(http_error(&self.url, error)),
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow!("Embedding API 请求失败")))
    }
}

fn request_body(config: &EmbeddingConfig, texts: &[String]) -> Value {
    match config.api {
        EmbeddingApi::DashScope => {
            let mut parameters = json!({"output_type": "dense"});
            if let Some(dim) = config.dim {
                parameters["dimension"] = json!(dim);
            }
            json!({
                "model": config.model,
                "input": {"texts": texts},
                "parameters": parameters,
            })
        }
        EmbeddingApi::Ollama => json!({
            "model": config.model,
            "input": texts,
        }),
        EmbeddingApi::OpenAi => {
            let mut body = json!({
                "model": config.model,
                "input": texts,
            });
            if let Some(dim) = config.dim {
                body["dimensions"] = json!(dim);
            }
            body
        }
    }
}

fn check_api_error(value: &Value) -> Result<()> {
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str())
            .unwrap_or("unknown error");
        bail!("Embedding API 错误: {message}");
    }

    if let Some(code) = value.get("code") {
        let code_text = code.as_str().unwrap_or_default();
        let is_error = code
            .as_i64()
            .map(|code| code != 0)
            .unwrap_or(!code_text.is_empty());
        if is_error {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            bail!("Embedding API 错误（{code}）: {message}");
        }
    }
    Ok(())
}

/// 解析 OpenAI 兼容、百炼原生、Ollama 原生以及常见的裸数组响应。
fn parse_embeddings_response(value: &Value, expected: usize) -> Result<Vec<Vec<f32>>> {
    // 少数单条接口直接返回 {"embedding": [...]} 或裸的 [0.1, 0.2, ...]
    if expected == 1 {
        if let Some(embedding) = value.get("embedding").and_then(Value::as_array) {
            return Ok(vec![parse_number_array(embedding)?]);
        }
        if let Some(values) = value.as_array() {
            if values.iter().all(Value::is_number) {
                return Ok(vec![parse_number_array(values)?]);
            }
        }
    }

    let items = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| {
            value
                .get("output")
                .and_then(|output| output.get("embeddings"))
                .and_then(Value::as_array)
        })
        .or_else(|| value.get("embeddings").and_then(Value::as_array))
        .or_else(|| value.as_array())
        .ok_or_else(|| {
            anyhow!("响应中没有 data / output.embeddings / embeddings / 顶层数组字段")
        })?;

    if items.len() != expected {
        bail!("期望 {expected} 条向量，实际返回 {} 条", items.len());
    }

    let mut vectors: Vec<Option<Vec<f32>>> = (0..expected).map(|_| None).collect();
    for (position, item) in items.iter().enumerate() {
        match item {
            Value::Array(_) => {
                if position >= expected {
                    bail!("响应中的向量数量超过期望值 {expected}");
                }
                vectors[position] = Some(parse_number_array(
                    item.as_array().expect("match 已确认是数组"),
                )?);
            }
            Value::Object(_) => {
                let index = item
                    .get("index")
                    .or_else(|| item.get("text_index"))
                    .and_then(Value::as_u64)
                    .map(|index| index as usize)
                    .unwrap_or(position);
                if index >= expected {
                    bail!("响应中的向量索引 {index} 越界（期望 {expected} 条）");
                }
                let embedding = item
                    .get("embedding")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("第 {index} 条响应缺少 embedding 字段"))?;
                vectors[index] = Some(parse_number_array(embedding)?);
            }
            _ => bail!("第 {position} 条响应既不是数组也不是对象"),
        }
    }

    vectors
        .into_iter()
        .enumerate()
        .map(|(index, vector)| vector.ok_or_else(|| anyhow!("响应缺少第 {index} 条向量")))
        .collect()
}

fn parse_number_array(values: &[Value]) -> Result<Vec<f32>> {
    let mut vector = Vec::with_capacity(values.len());
    for value in values {
        vector.push(
            value
                .as_f64()
                .ok_or_else(|| anyhow!("embedding 中包含非数字值"))? as f32,
        );
    }
    Ok(vector)
}

fn http_error(url: &str, error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            let hint = if code == 401 || code == 403 {
                "\n请检查 EMBEDDING_API_KEY、认证头设置，以及该模型/接口的调用权限。\n\
                 本地服务通常不需要 Key；Azure OpenAI 可用 EMBEDDING_AUTH_HEADER=api-key。"
            } else if code == 404 {
                "\n请检查 EMBEDDING_URL 是否指向正确的 /embeddings 接口。"
            } else {
                ""
            };
            anyhow!(
                "Embedding API HTTP {code}（{url}）：{}{hint}",
                body.chars().take(800).collect::<String>()
            )
        }
        other => anyhow!(
            "无法连接 Embedding API（{url}）：{other}\n\
             请检查 EMBEDDING_URL 和网络；本地服务请确认已经启动。"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn config(url: &str, dim: Option<usize>) -> EmbeddingConfig {
        EmbeddingConfig {
            api: EmbeddingApi::detect(url),
            api_key: "test-key".into(),
            url: url.into(),
            model: "test-model".into(),
            dim,
            batch_size: 20,
            auth_header: DEFAULT_AUTH_HEADER.into(),
            auth_prefix: DEFAULT_AUTH_PREFIX.into(),
            timeout_secs: 30,
        }
    }

    #[test]
    fn url_is_normalized_for_openai_compatible_services() {
        assert_eq!(
            normalized_url("https://example.com/v1", EmbeddingApi::OpenAi),
            "https://example.com/v1/embeddings"
        );
        assert_eq!(
            normalized_url("https://example.com/v1/embeddings/", EmbeddingApi::OpenAi),
            "https://example.com/v1/embeddings"
        );
        assert_eq!(
            normalized_url("https://example.com/api/embed", EmbeddingApi::Ollama),
            "https://example.com/api/embed"
        );
        assert_eq!(
            normalized_url(
                "https://example.openai.azure.com/openai/deployments/d/embeddings?api-version=2024-02-01",
                EmbeddingApi::OpenAi
            ),
            "https://example.openai.azure.com/openai/deployments/d/embeddings?api-version=2024-02-01"
        );
        assert_eq!(
            normalized_url("https://example.com/v1?x=1", EmbeddingApi::OpenAi),
            "https://example.com/v1/embeddings?x=1"
        );
    }

    #[test]
    fn api_is_detected_from_url() {
        assert_eq!(
            EmbeddingApi::detect("https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings"),
            EmbeddingApi::OpenAi
        );
        assert_eq!(
            EmbeddingApi::detect(
                "https://dashscope.aliyuncs.com/api/v1/services/embeddings/text-embedding/text-embedding"
            ),
            EmbeddingApi::DashScope
        );
        assert_eq!(
            EmbeddingApi::detect("http://localhost:11434/api/embed"),
            EmbeddingApi::Ollama
        );
    }

    #[test]
    fn openai_response_is_ordered_by_index() {
        let response = json!({
            "data": [
                {"index": 1, "embedding": [0.3, 0.4]},
                {"index": 0, "embedding": [0.1, 0.2]}
            ]
        });
        let vectors = parse_embeddings_response(&response, 2).unwrap();
        assert_eq!(vectors[0], vec![0.1, 0.2]);
        assert_eq!(vectors[1], vec![0.3, 0.4]);
    }

    #[test]
    fn native_response_is_parsed() {
        let response = json!({
            "output": {
                "embeddings": [
                    {"text_index": 0, "embedding": [0.5, 0.6]}
                ]
            }
        });
        let vectors = parse_embeddings_response(&response, 1).unwrap();
        assert_eq!(vectors[0], vec![0.5, 0.6]);
    }

    #[test]
    fn ollama_and_raw_array_responses_are_parsed() {
        let ollama = json!({"embeddings": [[0.1, 0.2], [0.3, 0.4]]});
        assert_eq!(
            parse_embeddings_response(&ollama, 2).unwrap(),
            vec![vec![0.1, 0.2], vec![0.3, 0.4]]
        );

        let raw = json!([[0.5, 0.6]]);
        assert_eq!(
            parse_embeddings_response(&raw, 1).unwrap(),
            vec![vec![0.5, 0.6]]
        );

        let bare = json!([0.7, 0.8]);
        assert_eq!(
            parse_embeddings_response(&bare, 1).unwrap(),
            vec![vec![0.7, 0.8]]
        );
    }

    #[test]
    fn request_body_uses_openai_or_native_shape() {
        let openai = request_body(
            &config("https://example.com/v1/embeddings", Some(4)),
            &["a".into()],
        );
        assert_eq!(openai["dimensions"], 4);
        assert!(openai["input"].is_array());

        let automatic = request_body(
            &config("https://example.com/v1/embeddings", None),
            &["a".into()],
        );
        assert!(automatic.get("dimensions").is_none());

        let native = request_body(
            &config(
                "https://example.com/api/v1/services/embeddings/text-embedding/text-embedding",
                Some(4),
            ),
            &["a".into()],
        );
        assert_eq!(native["parameters"]["dimension"], 4);
        assert!(native["input"]["texts"].is_array());

        let ollama = request_body(
            &config("http://localhost:11434/api/embed", Some(768)),
            &["a".into()],
        );
        assert!(ollama["input"].is_array());
        assert!(ollama.get("model").is_some());
    }

    #[test]
    fn http_roundtrip_with_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut content_length = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" || header == "\n" || header.is_empty() {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let body_text = String::from_utf8_lossy(&body);
            assert!(body_text.contains("\"input\""));
            assert!(body_text.contains("\"dimensions\":4"));

            let response_body = r#"{"data":[{"index":0,"embedding":[0.1,0.2,0.3,0.4]}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let embedder = Embedder::new_with_config(config(
            &format!("http://127.0.0.1:{port}/v1/embeddings"),
            Some(4),
        ))
        .unwrap();
        let vectors = embedder.embed_documents(&["林黛玉".into()]).unwrap();
        assert_eq!(vectors, vec![vec![0.1, 0.2, 0.3, 0.4]]);
        server.join().unwrap();
    }

    #[test]
    fn dimension_can_be_learned_from_response() {
        let response = json!({"data": [{"index": 0, "embedding": [0.1, 0.2, 0.3]}]});
        // 直接测试 observe_dim 的行为，不依赖网络。
        let embedder = Embedder::new_with_config(EmbeddingConfig {
            api: EmbeddingApi::OpenAi,
            api_key: String::new(),
            url: "http://127.0.0.1:1/v1/embeddings".into(),
            model: "test".into(),
            dim: None,
            batch_size: 20,
            auth_header: DEFAULT_AUTH_HEADER.into(),
            auth_prefix: DEFAULT_AUTH_PREFIX.into(),
            timeout_secs: 1,
        })
        .unwrap();
        let vectors = parse_embeddings_response(&response, 1).unwrap();
        assert_eq!(embedder.observe_dim(&vectors).unwrap(), 3);
        assert_eq!(embedder.dim_if_known(), Some(3));
    }

    #[test]
    fn missing_url_is_reported() {
        let config = EmbeddingConfig {
            api: EmbeddingApi::OpenAi,
            api_key: String::new(),
            url: String::new(),
            model: "test".into(),
            dim: None,
            batch_size: 20,
            auth_header: DEFAULT_AUTH_HEADER.into(),
            auth_prefix: DEFAULT_AUTH_PREFIX.into(),
            timeout_secs: 30,
        };
        let error = config.validate().unwrap_err().to_string();
        assert!(error.contains("EMBEDDING_URL"));
    }

    #[test]
    fn placeholder_url_is_reported() {
        let config = EmbeddingConfig {
            api: EmbeddingApi::OpenAi,
            api_key: "sk-test".into(),
            url: "YOUR_EMBEDDING_URL".into(),
            model: "test".into(),
            dim: None,
            batch_size: 20,
            auth_header: DEFAULT_AUTH_HEADER.into(),
            auth_prefix: DEFAULT_AUTH_PREFIX.into(),
            timeout_secs: 30,
        };
        assert!(!config.is_configured());
        let error = config.validate().unwrap_err().to_string();
        assert!(error.contains("EMBEDDING_URL"));
    }

    #[test]
    fn auth_header_and_prefix_are_configurable() {
        let mut config = config("https://example.com/v1/embeddings", Some(4));
        config.api_key = "secret".into();
        config.auth_header = "api-key".into();
        config.auth_prefix = String::new();
        assert_eq!(config.auth_value().as_deref(), Some("secret"));

        config.auth_prefix = "Bearer".into();
        assert_eq!(config.auth_value().as_deref(), Some("Bearer secret"));
    }

    #[test]
    fn placeholder_key_is_treated_as_empty() {
        let mut config = config("https://example.com/v1/embeddings", Some(4));
        config.api_key = "YOUR_API_KEY".into();
        assert!(!config.has_api_key());
        assert!(config.auth_value().is_none());
    }

    #[test]
    fn local_service_does_not_require_key() {
        let config = EmbeddingConfig {
            api: EmbeddingApi::OpenAi,
            api_key: String::new(),
            url: "http://localhost:11434/v1/embeddings".into(),
            model: "nomic-embed-text".into(),
            dim: None,
            batch_size: 20,
            auth_header: DEFAULT_AUTH_HEADER.into(),
            auth_prefix: DEFAULT_AUTH_PREFIX.into(),
            timeout_secs: 30,
        };
        assert!(config.validate().is_ok());
        assert!(config.is_local());
        assert!(config.auth_value().is_none());
    }
}
