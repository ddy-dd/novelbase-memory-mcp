//! 阿里云百炼（Model Studio）Embedding API 封装
//!
//! 默认使用 `qwen3.7-text-embedding-flash`，通过 DashScope 的
//! OpenAI 兼容接口或原生同步接口生成向量。API Key 和 URL 全部由环境变量提供：
//!
//! ```bash
//! export QWEN_API_KEY="sk-..."
//! export QWEN_EMBEDDING_URL="https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings"
//! export QWEN_EMBEDDING_MODEL="qwen3.7-text-embedding-flash"
//! export QWEN_EMBEDDING_DIM="1024"
//! ```
//!
//! 不下载、不加载本地模型；所有向量都由云端 API 生成。

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::time::Duration;

/// 默认模型：qwen3.7-text-embedding-flash。
pub const DEFAULT_MODEL: &str = "qwen3.7-text-embedding-flash";

/// 默认 OpenAI 兼容接口。
pub const DEFAULT_EMBEDDING_URL: &str =
    "https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings";

/// qwen3.7-text-embedding-flash 支持 1024/768/512/256，默认 1024。
pub const DEFAULT_EMBEDDING_DIM: usize = 1024;

/// DashScope 限制：单次请求最多 20 条文本。
const MAX_BATCH_SIZE: usize = 20;

const HTTP_TIMEOUT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RETRIES: usize = 3;

/// Embedding 配置。全部可以通过环境变量覆盖。
#[derive(Clone)]
pub struct EmbeddingConfig {
    /// 百炼 API Key（`QWEN_API_KEY` 或 `DASHSCOPE_API_KEY`）。
    pub api_key: String,
    /// Embedding 接口完整 URL（OpenAI 兼容或 DashScope 原生）。
    pub url: String,
    /// 模型名。
    pub model: String,
    /// 向量维度，必须与 Milvus 集合一致。
    pub dim: usize,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self::from_env()
    }
}

impl std::fmt::Debug for EmbeddingConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbeddingConfig")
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
            .finish()
    }
}

impl EmbeddingConfig {
    pub fn from_env() -> Self {
        let api_key = first_env(&["QWEN_API_KEY", "DASHSCOPE_API_KEY"]).unwrap_or_default();
        let url = first_env(&["QWEN_EMBEDDING_URL", "DASHSCOPE_EMBEDDING_URL"])
            .unwrap_or_else(|| DEFAULT_EMBEDDING_URL.to_string());
        let model = first_env(&["QWEN_EMBEDDING_MODEL", "DASHSCOPE_EMBEDDING_MODEL"])
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        let dim = first_env(&["QWEN_EMBEDDING_DIM", "EMBEDDING_DIM", "MILVUS_DIM"])
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_EMBEDDING_DIM);

        Self {
            api_key,
            url,
            model,
            dim,
        }
    }

    /// 校验必填项。缺少 Key 时给出清晰的配置提示。
    pub fn validate(&self) -> Result<()> {
        if is_placeholder(&self.api_key) {
            bail!(
                "未配置 QWEN_API_KEY。请编辑项目根目录的 .env（或设置环境变量）：\n\
                 QWEN_API_KEY=你的百炼 API Key\n\
                 QWEN_EMBEDDING_URL=你的 Embedding 接口完整地址"
            );
        }
        if is_placeholder(&self.url) {
            bail!(
                "尚未填写 QWEN_EMBEDDING_URL。请在 .env 中填写控制台给出的完整 Embedding 接口地址，\n\
                 例如 https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings"
            );
        }
        if self.model.trim().is_empty() {
            bail!("QWEN_EMBEDDING_MODEL 为空，请填写模型名");
        }
        if self.dim == 0 {
            bail!("QWEN_EMBEDDING_DIM 必须大于 0");
        }
        Ok(())
    }

    /// 是否还停留在 `.env.example` 的占位符状态。
    pub fn is_configured(&self) -> bool {
        !is_placeholder(&self.api_key) && !is_placeholder(&self.url)
    }

    /// 是否使用 DashScope 原生同步接口（而不是 OpenAI 兼容接口）。
    fn is_native(&self) -> bool {
        normalized_url(&self.url).contains("/services/embeddings/")
    }
}

fn first_env(keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| std::env::var(key).ok())
        .filter(|value| !value.trim().is_empty())
}

fn is_placeholder(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || value.starts_with("YOUR_")
}

fn normalized_url(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.ends_with("/embeddings") || trimmed.contains("/services/embeddings/") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/embeddings")
    }
}

/// 云端 embedding 客户端。
pub struct Embedder {
    agent: ureq::Agent,
    config: EmbeddingConfig,
    url: String,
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
            .timeout(HTTP_TIMEOUT)
            .build();
        let url = normalized_url(&config.url);
        Ok(Self { agent, config, url })
    }

    pub fn dim(&self) -> usize {
        self.config.dim
    }

    pub fn model(&self) -> &str {
        &self.config.model
    }

    /// 批量生成文档向量。自动按 20 条一批切分。
    pub fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let mut vectors = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_BATCH_SIZE) {
            let body = request_body(&self.config, chunk);
            let response = self.post_with_retry(&body)?;
            let mut batch = parse_embeddings_response(&response, chunk.len())
                .context("解析 Embedding API 响应失败")?;
            vectors.append(&mut batch);
        }

        for (i, vector) in vectors.iter().enumerate() {
            if vector.len() != self.config.dim {
                bail!(
                    "第 {} 条向量维度是 {}，但配置期望 {}。\
                     请确认 QWEN_EMBEDDING_DIM 与模型支持的维度一致",
                    i,
                    vector.len(),
                    self.config.dim
                );
            }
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

    fn post_with_retry(&self, body: &Value) -> Result<Value> {
        let mut last_error = None;

        for attempt in 0..MAX_RETRIES {
            let mut request = self
                .agent
                .post(&self.url)
                .set("Content-Type", "application/json")
                .set("Accept", "application/json")
                .set("Authorization", &format!("Bearer {}", self.config.api_key));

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
    if config.is_native() {
        json!({
            "model": config.model,
            "input": {"texts": texts},
            "parameters": {
                "dimension": config.dim,
                "output_type": "dense"
            }
        })
    } else {
        json!({
            "model": config.model,
            "input": texts,
            "dimensions": config.dim,
            "encoding_format": "float"
        })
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

/// 解析 OpenAI 兼容或 DashScope 原生响应。
fn parse_embeddings_response(value: &Value, expected: usize) -> Result<Vec<Vec<f32>>> {
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| {
            value
                .get("output")
                .and_then(|output| output.get("embeddings"))
                .and_then(Value::as_array)
        })
        .ok_or_else(|| anyhow!("响应中没有 data/output.embeddings 字段"))?;

    if items.len() != expected {
        bail!("期望 {expected} 条向量，实际返回 {} 条", items.len());
    }

    let mut vectors: Vec<Option<Vec<f32>>> = (0..expected).map(|_| None).collect();
    for (position, item) in items.iter().enumerate() {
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
        let mut vector = Vec::with_capacity(embedding.len());
        for value in embedding {
            vector.push(
                value
                    .as_f64()
                    .ok_or_else(|| anyhow!("embedding 中包含非数字值"))? as f32,
            );
        }
        vectors[index] = Some(vector);
    }

    vectors
        .into_iter()
        .enumerate()
        .map(|(index, vector)| vector.ok_or_else(|| anyhow!("响应缺少第 {index} 条向量")))
        .collect()
}

fn http_error(url: &str, error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            let hint = if code == 401 || code == 403 {
                "\n请检查 QWEN_API_KEY 是否正确、是否有该模型的调用权限。"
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
             请检查 QWEN_EMBEDDING_URL 和网络。"
        ),
    }
}

/// Milvus 创建集合时使用的维度：优先 `MILVUS_DIM`，否则跟随 embedding 配置。
pub fn embedding_dim_from_env() -> usize {
    first_env(&["MILVUS_DIM"])
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or_else(|| EmbeddingConfig::from_env().dim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn config(url: &str, dim: usize) -> EmbeddingConfig {
        EmbeddingConfig {
            api_key: "test-key".into(),
            url: url.into(),
            model: "qwen-test".into(),
            dim,
        }
    }

    #[test]
    fn url_is_normalized() {
        assert_eq!(
            normalized_url("https://example.com/v1"),
            "https://example.com/v1/embeddings"
        );
        assert_eq!(
            normalized_url("https://example.com/v1/embeddings/"),
            "https://example.com/v1/embeddings"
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
    fn request_body_uses_openai_or_native_shape() {
        let openai = request_body(
            &config("https://example.com/v1/embeddings", 4),
            &["a".into()],
        );
        assert_eq!(openai["dimensions"], 4);
        assert!(openai["input"].is_array());

        let native = request_body(
            &config(
                "https://example.com/api/v1/services/embeddings/text-embedding/text-embedding",
                4,
            ),
            &["a".into()],
        );
        assert_eq!(native["parameters"]["dimension"], 4);
        assert!(native["input"]["texts"].is_array());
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

        let embedder =
            Embedder::new_with_config(config(&format!("http://127.0.0.1:{port}/v1/embeddings"), 4))
                .unwrap();
        let vectors = embedder.embed_documents(&["林黛玉".into()]).unwrap();
        assert_eq!(vectors, vec![vec![0.1, 0.2, 0.3, 0.4]]);
        server.join().unwrap();
    }

    #[test]
    fn missing_key_is_reported() {
        let config = EmbeddingConfig {
            api_key: String::new(),
            url: DEFAULT_EMBEDDING_URL.into(),
            model: DEFAULT_MODEL.into(),
            dim: DEFAULT_EMBEDDING_DIM,
        };
        let error = config.validate().unwrap_err().to_string();
        assert!(error.contains("QWEN_API_KEY"));
    }

    #[test]
    fn placeholder_url_is_reported() {
        let config = EmbeddingConfig {
            api_key: "sk-test".into(),
            url: "YOUR_EMBEDDING_URL".into(),
            model: DEFAULT_MODEL.into(),
            dim: DEFAULT_EMBEDDING_DIM,
        };
        assert!(!config.is_configured());
        let error = config.validate().unwrap_err().to_string();
        assert!(error.contains("QWEN_EMBEDDING_URL"));
    }
}
