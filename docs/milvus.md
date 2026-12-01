# Milvus 向量后端设计

本文说明 novelbase-memory-mcp 的 **Milvus 后端**：Docker 环境、集合结构和运维方式。
向量层的整体设计、SQLite 本地后端和 embedding 服务选择见 [vector.md](vector.md)。

Milvus 是可选的：默认 `VECTOR_BACKEND=sqlite`，不需要任何外部服务。
只有设置 `VECTOR_BACKEND=milvus` 时才使用本文的配置。

## 1. 组件分工

| 组件 | 负责什么 |
|------|----------|
| SQLite | 图结构（nodes/edges）、属性、FTS5 关键词索引、原文溯源、增量哈希、trace；默认情况下也存向量 |
| Embedding 服务 | 任意 OpenAI 兼容 / 百炼原生 / Ollama 服务，把节点文本和查询文本转成向量；不下载本地模型 |
| Milvus（可选） | 向量存储、HNSW 索引、按 project/label/source 过滤的相似度检索 |
| ureq | 同步 HTTP 客户端，调用 Embedding API 和 Milvus RESTful API v2 |

**SQLite 是事实来源，Milvus 是可重建的检索索引**。
Milvus 数据丢失时，可以用 `cli vectorize --rebuild` 从 SQLite 全量重建。

## 2. 本地 Milvus（Docker）

```bash
docker compose -f docker-compose.milvus.yml up -d
```

Compose 包含：

| 服务 | 作用 | 端口 |
|------|------|------|
| `etcd` | Milvus 元数据 | 内部 |
| `minio` | 对象存储 | 9001（控制台） |
| `standalone` | Milvus 3.0.4 | 19530（REST/gRPC）、9091（健康检查/Web UI） |
| `milvus-volume-init` | 一次性修正数据目录属主 | - |

数据目录：`./.milvus/volumes/`（已加入 `.gitignore`）。

```bash
# 健康检查
curl -f http://localhost:9091/healthz

# Web UI
open http://localhost:9091/webui/

# 停止
docker compose -f docker-compose.milvus.yml down
```

## 3. Collection 设计

默认集合名带维度：`novelbase_nodes_<dim>`，例如 1024 维模型对应
`novelbase_nodes_1024`。维度来自 embedding 服务的实际输出（或 `EMBEDDING_DIM`）；
`MILVUS_DIM` 只作为可选的期望值校验。

| 字段 | 类型 | 说明 |
|------|------|------|
| `node_id` | Int64 / primary | SQLite `nodes.id` |
| `project` | VarChar(256) | 项目隔离 |
| `label` | VarChar(64) | Character/Location/Scene/Chapter/Plotline/Timeline/Item/Note/Organization |
| `name` | VarChar(2048) | 展示用 |
| `source` | VarChar(64) | original / continuation |
| `vector` | FloatVector(dim) | 所选 embedding 模型生成的向量 |

索引：

```json
{
  "fieldName": "vector",
  "indexName": "vector_idx",
  "metricType": "COSINE",
  "indexType": "HNSW",
  "params": {"M": "16", "efConstruction": "200"}
}
```

检索时：

```json
{
  "collectionName": "novelbase_nodes_1024",
  "data": [[...1024 floats...]],
  "annsField": "vector",
  "filter": "project == \"红楼梦\" and label == \"Character\"",
  "limit": 10,
  "outputFields": ["node_id", "label", "name", "source"],
  "consistencyLevel": "Strong",
  "searchParams": {"metricType": "COSINE", "params": {"ef": "64"}}
}
```

`consistencyLevel=Strong` 保证导入后立刻能搜到新向量。小说数据量下这点开销可以接受；
Milvus 3.0 对 `flush` 有严格限流，因此导入流程不主动 flush，依赖 growing segment 检索。

## 4. 写入流程

```
.md 文件
  → DiscoverPass（.novelignore / SHA-256 增量判断）
  → ParseChapterPass（角色/地点/关系/情节/伏笔/反转/标签/环境）
  → GraphBuffer
  → dump_to_store（SQLite，节点获得真实 ID）
  → 对本次变更节点：
        embedding_text()（名称 + 类型 + 全部属性）
        → 任意 embedding 服务（按 EMBEDDING_BATCH_SIZE 分批）
        → Milvus upsert（按 node_id）
  → 对比 SQLite 活跃节点 ID，删除 Milvus 中的孤儿向量
```

注意：向量写入放在 SQLite dump **之后**，因为 GraphBuffer 里的节点 ID 是临时 ID，
dump 后才会替换成 SQLite 的真实 ID。

增量导入只处理变更文件，因此只重算变更节点的向量；全量重建使用
`cli vectorize --project <项目> --rebuild`，以 SQLite 为准。

## 5. 查询流程

```
自然语言查询
  → embedding 服务 → 查询向量
  → Milvus search（project/label/source filter + HNSW/COSINE）
  → top-k node_id + distance
  → SQLite 回填节点详情（角色画像、属性、关系）
```

入口：

- MCP：`semantic_search` 工具
- CLI：`cli search "<查询>" --semantic`
- Web UI：查询面板「🧠 语义」模式

## 6. 配置

```bash
VECTOR_BACKEND=milvus
MILVUS_URI=http://localhost:19530
MILVUS_TOKEN=root:Milvus
# 以下留空即可按模型维度自动生成集合名
# MILVUS_COLLECTION=novelbase_nodes_1024
# MILVUS_DIM=1024

# embedding 配置见 docs/vector.md，例如：
EMBEDDING_URL=https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings
EMBEDDING_API_KEY=...
EMBEDDING_MODEL=qwen3.7-text-embedding-flash
EMBEDDING_DIM=auto
```

| 环境变量 | 默认值 | 说明 |
|----------|--------|------|
| `MILVUS_URI` | `http://localhost:19530` | REST 地址 |
| `MILVUS_TOKEN` | `root:Milvus` | 认证 token |
| `MILVUS_COLLECTION` | `novelbase_nodes_<dim>` | 显式集合名 |
| `MILVUS_DIM` | 跟随 embedding | 可选期望维度，必须与实际一致 |

换模型或维度时：设置新的 `EMBEDDING_MODEL` / `EMBEDDING_DIM`，然后
`cli vectorize --rebuild`。默认集合名会随维度变化；如果显式指定了
`MILVUS_COLLECTION`，请换一个新集合名，不要复用旧集合。

## 7. 运维

```bash
# 查看后端状态（也可用旧命令名 milvus-status）
novelbase-memory-mcp vector-status

# 重建单个项目
novelbase-memory-mcp cli vectorize --project 红楼梦 --rebuild

# 重建所有项目
novelbase-memory-mcp cli vectorize --rebuild

# 集成测试（需要 Milvus；会创建并删除临时集合）
cargo test vector::milvus::tests::milvus_roundtrip_integration -- --ignored
```

### 常见问题

| 现象 | 原因 | 处理 |
|------|------|------|
| `无法连接 Milvus` | 容器未启动/端口不对 | `docker compose ... up -d`；检查 `MILVUS_URI` |
| 导入成功但无向量 | 导入时 Milvus 不可用、embedding 未配置或用了 `--no-embed` | 修好配置后 `cli vectorize --project <项目>` |
| Embedding API 401/403 | Key 无效或没有模型权限 | 检查 `EMBEDDING_API_KEY` / `EMBEDDING_URL` |
| 语义结果很差 | 查询和索引不在同一模型空间 | 确认模型、维度、集合一致；`cli vectorize --rebuild` |
| 维度和集合不匹配 | `MILVUS_DIM` / `EMBEDDING_DIM` 与集合创建时不同 | 换新集合名并 `--rebuild` |
| 向量数多于节点数 | 删改章节后留下孤儿向量 | `cli vectorize` 会自动清理 |
| 启动时 Milvus 健康检查失败 | volume 属主/端口占用 | 查看 `docker compose logs standalone`；删除 `.milvus` 后重试 |

## 8. 为什么走 REST 而不是 gRPC SDK

- 项目主体是同步的 MCP/CLI 代码，REST + `ureq` 不需要在同步代码里搭异步运行时；
- 只依赖一个轻量 HTTP 客户端，不引入 tonic/protobuf 编译链；
- Milvus RESTful API v2 覆盖本项目的全部操作：create/has/load/upsert/delete/query/search；
- 同一个 `ureq` 客户端风格也用于调用任意 Embedding API，保持同步代码简单。

如果未来需要 hybrid search、sparse/BM25 或更复杂的 schema，再考虑官方 Rust SDK。
