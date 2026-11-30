# Milvus 语义检索设计

本文说明 novelbase-memory-mcp 如何把知识图谱接到 Milvus，以及本地 Docker 环境的运维方式。

## 1. 组件分工

| 组件 | 负责什么 |
|------|----------|
| SQLite | 图结构（nodes/edges）、属性、FTS5 关键词索引、原文溯源、增量哈希、trace |
| 阿里云百炼 Embedding API | `qwen3.7-text-embedding-flash`，把节点文本和查询文本转成 1024 维向量（不下载本地模型） |
| Milvus | 向量存储、HNSW 索引、按 project/label/source 过滤的相似度检索 |
| ureq | 同步 HTTP 客户端，调用 Embedding API 和 Milvus RESTful API v2 |

SQLite 和 Milvus 的分工是：**SQLite 是事实来源，Milvus 是可重建的检索索引**。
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

默认集合：`novelbase_nodes_1024`

| 字段 | 类型 | 说明 |
|------|------|------|
| `node_id` | Int64 / primary | SQLite `nodes.id` |
| `project` | VarChar(256) | 项目隔离 |
| `label` | VarChar(64) | Character/Location/Scene/Chapter/Plotline/Timeline/Item/Note/Organization |
| `name` | VarChar(2048) | 展示用 |
| `source` | VarChar(64) | original / continuation |
| `vector` | FloatVector(1024) | qwen3.7-text-embedding-flash |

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
        → 阿里云百炼 qwen3.7-text-embedding-flash（1024d，每批 20 条）
        → Milvus upsert（按 node_id）
  → 对比 SQLite 活跃节点 ID，删除 Milvus 中的孤儿向量
  → flush
```

注意：向量写入放在 SQLite dump **之后**，因为 GraphBuffer 里的节点 ID 是临时 ID，
dump 后才会替换成 SQLite 的真实 ID。

增量导入只处理变更文件，因此只重算变更节点的向量；全量重建使用
`cli vectorize --project <项目> --rebuild`，以 SQLite 为准。

## 5. 查询流程

```
自然语言查询
  → qwen3.7-text-embedding-flash → 1024d
  → Milvus search（project/label/source filter + HNSW/COSINE）
  → top-k node_id + distance
  → SQLite 回填节点详情（角色画像、属性、关系）
```

入口：

- MCP：`semantic_search` 工具
- CLI：`cli search "<查询>" --semantic`
- Web UI：查询面板「🧠 语义」模式

## 6. 配置

复制 `.env.example` 为 `.env`，填写 `QWEN_API_KEY` 和 `QWEN_EMBEDDING_URL`。
程序启动时自动读取 `.env`，也可以用环境变量覆盖。

| 环境变量 | 默认值 | 说明 |
|----------|--------|------|
| `MILVUS_URI` | `http://localhost:19530` | REST 地址 |
| `MILVUS_TOKEN` | `root:Milvus` | 认证 token |
| `MILVUS_COLLECTION` | `novelbase_nodes_1024` | 集合名 |
| `MILVUS_DIM` | `1024` | 必须与 Qwen 模型维度一致 |
| `QWEN_API_KEY` | *(必填)* | 阿里云百炼 API Key（也支持 `DASHSCOPE_API_KEY`） |
| `QWEN_EMBEDDING_URL` | DashScope OpenAI 兼容地址 | Embedding 接口完整 URL，由你填写 |
| `QWEN_EMBEDDING_MODEL` | `qwen3.7-text-embedding-flash` | 模型名 |
| `QWEN_EMBEDDING_DIM` | `1024` | 支持 1024/768/512/256 |

换模型或维度时：同时设置 `QWEN_EMBEDDING_MODEL`、`QWEN_EMBEDDING_DIM`、
`MILVUS_COLLECTION`、`MILVUS_DIM`，再运行 `cli vectorize --rebuild`。不要复用旧集合。

## 7. 运维

```bash
# 连接/集合/向量总数
novelbase-memory-mcp milvus-status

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
| 导入成功但无向量 | 导入时 Milvus 不可用、未配置 `QWEN_API_KEY` 或用了 `--no-embed` | 配置 Key 后 `cli vectorize --project <项目>` |
| Embedding API 401/403 | Key 无效或没有模型权限 | 检查 `QWEN_API_KEY` / `QWEN_EMBEDDING_URL` |
| 语义结果很差 | 查询和索引不在同一模型空间 | 确认模型、维度、集合一致；`cli vectorize --rebuild` |
| 维度和集合不匹配 | `MILVUS_DIM` 与集合创建时不同 | 换新集合名并 `--rebuild` |
| 向量数多于节点数 | 删改章节后留下孤儿向量 | `cli vectorize` 会自动清理 |
| 启动时 Milvus 健康检查失败 | volume 属主/端口占用 | 查看 `docker compose logs standalone`；删除 `.milvus` 后重试 |

## 8. 为什么走 REST 而不是 gRPC SDK

- 项目主体是同步的 MCP/CLI 代码，REST + `ureq` 不需要在同步代码里搭异步运行时；
- 只依赖一个轻量 HTTP 客户端，不引入 tonic/protobuf 编译链；
- Milvus RESTful API v2 覆盖本项目的全部操作：create/has/load/upsert/delete/query/search。
- 同一个 `ureq` 客户端风格也用于调用阿里云百炼 Embedding API，保持同步代码简单。

如果未来需要 hybrid search、sparse/BM25 或更复杂的 schema，再考虑官方 Rust SDK。
