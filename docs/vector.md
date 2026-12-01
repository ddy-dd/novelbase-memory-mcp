# 向量检索设计

本文说明 novelbase-memory-mcp 的向量层：**embedding 服务可自由选择，向量库也可以二选一**。
Milvus 专属的运维细节见 [milvus.md](milvus.md)。

## 1. 总览

```
节点（角色/地点/场景/伏笔…）
  → embedding_text() 拼出中文描述
  → 任意 embedding 服务（云端或本地）生成向量
  → 向量索引（SQLite 本地 或 Milvus）
  → 自然语言查询
```

SQLite 里的图结构是**事实来源**；向量索引是**可重建的派生数据**。
换模型、换后端、索引损坏时，都可以从图数据重新生成，不会丢小说内容。

## 2. 两个向量后端

通过 `VECTOR_BACKEND` 选择，默认 `sqlite`。

| | `sqlite`（默认） | `milvus` |
|---|---|---|
| 额外服务 | 无 | Docker（etcd + MinIO + Milvus） |
| 数据位置 | 与图数据同一个 `novelbase.db` | Milvus 集合 |
| 检索方式 | Rust 中暴力余弦扫描 | HNSW ANN 索引 |
| 适合规模 | 几千到几万节点 | 更大规模、多机、需要 ANN |
| 备份 | 复制 `novelbase.db` 即可 | 备份 Milvus volume / 从 SQLite 重建 |
| 配置 | `VECTOR_BACKEND=sqlite` | `VECTOR_BACKEND=milvus` + `MILVUS_*` |

两种后端提供完全相同的接口：`semantic_search` MCP 工具、CLI
`--semantic`、Web UI「🧠 语义」模式都不需要改调用方式。

### SQLite 本地向量库

- 表 `vector_nodes`：`node_id` 主键、`project`、`label`、`name`、`source`、`dim`、`vector` BLOB、`updated_at`。
- 表 `vector_meta`：记录当前索引维度，换模型时用于检测不一致。
- 向量写入前做归一化，检索时点积即余弦相似度。
- 检索是 O(N) 暴力扫描，但只扫描 `project`/`label`/`source` 过滤后的行；
  小说知识图谱通常是几千到几万节点，延迟在毫秒级。
- 维度变化时严格模式会报错并提示 `cli vectorize --rebuild`，不会悄悄混用新旧向量。

### Milvus

- 集合默认按维度命名：`novelbase_nodes_<dim>`，例如 `novelbase_nodes_1024`。
- HNSW + COSINE，字段与 SQLite 表一一对应。
- 详细 schema、写入/查询请求和 Docker 运维见 [milvus.md](milvus.md)。

## 3. Embedding 服务：不绑定厂商

程序不内置任何模型，也不自动下载模型。只要能通过 HTTP 提供 embedding，
就可以作为向量来源。支持三种接口格式：

| 格式 | 请求 | 响应 | 典型服务 |
|------|------|------|----------|
| OpenAI 兼容（默认） | `{"model","input":[...]}` | `data[].embedding` | OpenAI、阿里云百炼兼容模式、SiliconFlow、智谱、Ollama `/v1`、LM Studio、vLLM、Xinference |
| 百炼原生 | `{"model","input":{"texts":[...]}}` | `output.embeddings[].embedding` | DashScope 原生接口 |
| Ollama 原生 | `{"model","input":[...]}` | `embeddings:[[...]]` | Ollama `/api/embed` |

接口格式默认按 URL 自动识别；也可以用 `EMBEDDING_API=openai|dashscope|ollama` 显式指定。

### 配置项

| 环境变量 | 默认值 | 说明 |
|----------|--------|------|
| `EMBEDDING_URL` | *(必填)* | 完整接口地址，例如 `.../v1/embeddings` |
| `EMBEDDING_API_KEY` | 空 | API Key；本地服务通常不需要 |
| `EMBEDDING_MODEL` | *(必填)* | 服务商要求的模型名 |
| `EMBEDDING_DIM` | `auto` | 向量维度；留空/`auto` 时首次调用自动探测。显式指定时会把 `dimensions` 发给 OpenAI 兼容接口；如果服务不支持该参数，请改用 `auto` |
| `EMBEDDING_BATCH_SIZE` | `20` | 单批文本数；百炼原生接口会自动限制到 20。服务不支持批量输入时设为 `1` |
| `EMBEDDING_API` | 自动 | `openai` / `dashscope` / `ollama` |
| `EMBEDDING_AUTH_HEADER` | `Authorization` | 认证头；Azure 可设 `api-key` |
| `EMBEDDING_AUTH_PREFIX` | `Bearer` | 认证前缀；`api-key` 场景可留空 |
| `EMBEDDING_TIMEOUT_SECS` | `120` | 单次请求超时 |

兼容旧变量名：`QWEN_API_KEY` / `DASHSCOPE_API_KEY`、`QWEN_EMBEDDING_URL`、
`QWEN_EMBEDDING_MODEL`、`QWEN_EMBEDDING_DIM`。
为了避免把某家的 Key 误发给另一家，旧 Key 只会在 URL 指向百炼时回退使用。

### 配方

**阿里云百炼（OpenAI 兼容）**

```bash
EMBEDDING_URL=https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings
EMBEDDING_API_KEY=sk-...
EMBEDDING_MODEL=qwen3.7-text-embedding-flash
EMBEDDING_DIM=1024
```

**OpenAI**

```bash
EMBEDDING_URL=https://api.openai.com/v1/embeddings
EMBEDDING_API_KEY=sk-...
EMBEDDING_MODEL=text-embedding-3-small
EMBEDDING_DIM=1536
```

**本地 Ollama**

```bash
# 先启动：ollama serve
# 再拉模型：ollama pull nomic-embed-text
EMBEDDING_URL=http://localhost:11434/v1/embeddings
EMBEDDING_MODEL=nomic-embed-text
EMBEDDING_DIM=auto
# 不需要 EMBEDDING_API_KEY
```

**本地 LM Studio / vLLM / Xinference**

```bash
EMBEDDING_URL=http://localhost:1234/v1/embeddings   # 按实际端口修改
EMBEDDING_MODEL=<服务里加载的模型名>
# 不需要 Key（除非服务端开启了鉴权）
```

**Azure OpenAI**

```bash
EMBEDDING_URL=https://<resource>.openai.azure.com/openai/deployments/<deployment>/embeddings?api-version=2024-02-01
EMBEDDING_API_KEY=...
EMBEDDING_MODEL=<deployment 名>
EMBEDDING_AUTH_HEADER=api-key
EMBEDDING_AUTH_PREFIX=
```

**百炼原生接口**

```bash
EMBEDDING_URL=https://dashscope.aliyuncs.com/api/v1/services/embeddings/text-embedding/text-embedding
EMBEDDING_API=dashscope
EMBEDDING_API_KEY=sk-...
EMBEDDING_MODEL=qwen3.7-text-embedding-flash
EMBEDDING_DIM=1024
```

> 想用其他本地模型？把它用任意 OpenAI 兼容服务器（Ollama、LM Studio、vLLM、
> Xinference 等）跑起来，然后填它的 OpenAI 兼容端点 URL 和模型名即可。
> 本项目不会替你下载模型权重。

## 4. 写入与查询

写入（导入时）：

```
.md → 解析 → SQLite dump（节点获得真实 ID）
    → embedding_text()（名称 + 类型 + 属性，截断 2000 字符）
    → embedding API（按批）
    → 写入向量索引（SQLite upsert / Milvus upsert）
    → 以 SQLite 活跃节点 ID 为准清理孤儿向量
```

查询：

```
自然语言 → embedding API → 查询向量
        → SQLite 余弦扫描 或 Milvus HNSW 检索
        → top-k node_id
        → SQLite 回填完整属性
```

增量导入只重算变更文件的节点；`cli vectorize` 从 SQLite 全量重建。

## 5. 切换后端 / 换模型

### 从 SQLite 切到 Milvus

```bash
# 1. 启动 Milvus
docker compose -f docker-compose.milvus.yml up -d

# 2. .env 设置
VECTOR_BACKEND=milvus
MILVUS_URI=http://localhost:19530
MILVUS_TOKEN=root:Milvus

# 3. 从 SQLite 图数据重建 Milvus 向量
novelbase-memory-mcp cli vectorize --rebuild

# 4. 检查
novelbase-memory-mcp vector-status
```

### 从 Milvus 切到 SQLite

```bash
# .env 设置 VECTOR_BACKEND=sqlite
# 旧 Milvus 向量不会自动复制，需要重新生成
novelbase-memory-mcp cli vectorize --rebuild
```

### 换 embedding 模型或维度

```bash
# 修改 EMBEDDING_URL / EMBEDDING_MODEL / EMBEDDING_DIM
novelbase-memory-mcp cli vectorize --rebuild
```

- SQLite：`--rebuild` 会按新维度重置本地向量表。
- Milvus：默认集合名带维度，换维度会自动用新集合；
  如果显式设置了 `MILVUS_COLLECTION`，请换一个新集合名。
- 查询和索引必须来自同一个模型，否则相似度没有意义。

## 6. 排错

| 现象 | 处理 |
|------|------|
| `未配置 EMBEDDING_URL` | 填写任意 embedding 接口地址，参考 `.env.example` |
| `未配置 EMBEDDING_MODEL` | 填写服务商要求的模型名 |
| 401 / 403 | 检查 `EMBEDDING_API_KEY`、认证头、模型权限 |
| `无法连接 Embedding API` | 本地服务是否启动？URL/端口是否正确？ |
| `Embedding 返回 X 维，但 EMBEDDING_DIM 配置为 Y` | 改成一致，或把 `EMBEDDING_DIM` 设为 `auto` |
| `本地向量表当前是 X 维…` | `cli vectorize --rebuild`（或改回原维度） |
| 语义结果为空 | 运行 `vector-status` 看向量数；必要时 `cli vectorize --project <项目>` |
| 换后端后没有结果 | 新后端还没有向量，执行 `cli vectorize --rebuild` |
| Milvus 连接失败 | `docker compose -f docker-compose.milvus.yml up -d`；`curl localhost:9091/healthz` |

## 7. 性能与容量

- SQLite 后端不做 ANN 索引，检索复杂度 O(N)。适合单机、几万节点以内；
  如果数据继续增长，切换 `VECTOR_BACKEND=milvus` 即可。
- 向量以 `f32` 存储。1024 维、10 万节点约 400 MB（不含 SQLite 开销），
  所以小说项目通常远小于这个量级。
- Embedding API 是主要耗时来源。批量大小默认 20，本地服务可以调大；
  百炼原生接口上限是 20。
- 导入时不会因为向量写入失败而丢失图数据；修复配置后运行 `cli vectorize` 即可补齐。
