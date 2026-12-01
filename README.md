# novelbase-memory-mcp

小说创作知识图谱 MCP 服务器。基于知识图谱 + 可插拔向量语义搜索，为原创或续写小说提供**结构化的人物管理、情节追踪、伏笔管理和语义搜索**能力。

> 受 [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) 启发，将代码知识图谱的架构模式应用于小说创作领域。

**架构一句话**：SQLite 存图结构、属性和原文溯源；embedding 服务可自由选择（任意 OpenAI 兼容接口，云端或本地都行）；向量索引默认写进 SQLite 本地库，也可以一键切换到 Docker 中的 Milvus；MCP / CLI / Web UI 共用同一套服务。详细设计见 [docs/vector.md](docs/vector.md) 和 [docs/milvus.md](docs/milvus.md)。

![Web UI 截图](docs/ui-screenshot.png)

---

## 功能总览

### 📖 知识图谱
| 功能 | 说明 |
|------|------|
| **人物管理** | 角色名、别名、身份、性格、外貌、动机、心理、结局（8 维属性） |
| **地点管理** | 场景名称、描述 |
| **关系图谱** | 角色间的 Knows/AppearsIn/RelatedTo 等 11 种关系边 |
| **情节追踪** | 开端/发展/高潮/结局四阶段标记 |
| **矛盾冲突** | 对手方 + 矛盾本质的记录 |
| **环境设定** | 时代、社会、风俗、文化四维背景 |
| **伏笔追踪** | Foreshadows 边标记铺垫与呼应 |
| **反转记录** | Twist 节点记录意外转折 |
| **标签系统** | 按情节/文化/时空等分类打标签 |
| **原文溯源** | 每个节点记录出自第几回、第几行 |

### 🔍 搜索
| 搜索方式 | 引擎 | 说明 |
|---------|------|------|
| 关键词搜索 | SQLite FTS5 + unicode61 | 直接匹配节点名称/内容 |
| 语义搜索（默认） | **SQLite 本地向量表** | 零依赖，Rust 中计算余弦相似度 |
| 语义搜索（可选） | **Milvus + HNSW/COSINE** | 更大规模、ANN 索引、多机 |
| 标签/来源筛选 | SQLite / Milvus scalar filter | 按角色/地点/场景等类型、原著/续写来源过滤 |
| 关系遍历 | SQLite 图查询 | 沿 11 种关系边查询关联节点 |

> 两种向量后端可随时切换；切换后运行 `cli vectorize --rebuild` 重新生成向量。
> Embedding 服务不绑定厂商：百炼、OpenAI、SiliconFlow、智谱、Ollama、LM Studio、vLLM 等都可以。

### 🖥️ 交互方式
| 方式 | 说明 |
|------|------|
| **MCP 服务器** | stdin/stdout JSON-RPC 2.0，任何语言可集成 |
| **CLI 命令** | 命令行导入/检索/向量重建/状态检查 |
| **Web UI** | D3.js 力导向图可视化 |

---

## 快速开始

### 1. 安装 Rust

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### 2. 获取代码并编译

```bash
git clone <仓库地址>
cd novelbase-memory-mcp
cargo build --release
```

### 3. 配置 Embedding（任选一个服务）

```bash
cp .env.example .env
```

编辑 `.env`，至少填写：

```bash
EMBEDDING_URL=https://你的服务地址/v1/embeddings
EMBEDDING_API_KEY=你的 Key        # 本地服务可留空
EMBEDDING_MODEL=你的模型名
EMBEDDING_DIM=auto                # 或写具体维度
```

`.env.example` 里已经放好了常见组合，直接替换即可：

| 服务 | URL 示例 | 模型示例 |
|------|----------|----------|
| 阿里云百炼（OpenAI 兼容） | `https://dashscope.aliyuncs.com/compatible-mode/v1/embeddings` | `qwen3.7-text-embedding-flash` |
| OpenAI | `https://api.openai.com/v1/embeddings` | `text-embedding-3-small` |
| 本地 Ollama | `http://localhost:11434/v1/embeddings` | `nomic-embed-text` |
| 本地 LM Studio | `http://localhost:1234/v1/embeddings` | 加载的模型名 |
| 任意 OpenAI 兼容服务 | `https://.../v1/embeddings` | 服务商模型名 |

> 程序不会下载任何 embedding 模型。想用本地模型，先用 Ollama / LM Studio / vLLM /
> Xinference 等把模型跑成 HTTP 服务，再把 URL 填进来即可。
> 完整配置和更多例子见 [docs/vector.md](docs/vector.md)。

### 4. 初始化并导入小说

默认使用 SQLite 本地向量库，**不需要启动任何额外服务**：

```bash
cargo run --release -- init 红楼梦
cargo run --release -- cli import ./小说稿件/ --project 红楼梦 --source original
```

导入时会自动生成向量并写入 `novelbase.db` 的 `vector_nodes` 表。

### 5. 语义检索自测

```bash
cargo run --release -- cli search "性格孤高、结局悲惨的女性角色" \
  --project 红楼梦 --semantic --limit 10

cargo run --release -- vector-status
```

### 6. 启动 MCP 服务器或 Web UI

```bash
# MCP 服务器
cargo run --release -- server

# Web UI
cargo run --release -- ui --port 8080
# 浏览器打开 http://localhost:8080/
```

### 可选：使用 Milvus

```bash
# 1. 启动 Milvus（首次会拉取镜像并等待约 1 分钟）
docker compose -f docker-compose.milvus.yml up -d
curl -f http://localhost:9091/healthz

# 2. 在 .env 中设置
#    VECTOR_BACKEND=milvus
#    MILVUS_URI=http://localhost:19530
#    MILVUS_TOKEN=root:Milvus

# 3. 从 SQLite 图数据重建 Milvus 向量
cargo run --release -- cli vectorize --rebuild
cargo run --release -- vector-status
```

> 没有配置 Key 或暂时不需要语义检索时，可以先 `cli import ... --no-embed`
> 只导入图结构，之后补配置再运行 `cli vectorize`。

---

## MCP 协议

MCP（Model Context Protocol）基于 stdin/stdout 的 JSON-RPC 2.0 协议。任何语言只要可以启动子进程并读写标准输入/输出即可集成。

### 工具参考

完整工具列表共 18 个（写入、查询、写作上下文、语义检索、配置）。以下是最常用的几个。

#### `add_character`

添加角色。

- **参数**：`project`（项目名）, `name`（角色名）, `traits`（可选，角色特征）
- **返回**：成功消息

```json
{"method":"tools/call","params":{"name":"add_character","arguments":{"project":"红楼梦","name":"贾宝玉","traits":"叛逆多情"}}}
```

#### `list_characters`

列出项目所有角色。

- **参数**：`project`（项目名）
- **返回**：角色列表

```json
{"method":"tools/call","params":{"name":"list_characters","arguments":{"project":"红楼梦"}}}
```

#### `add_relationship`

添加角色关系。

- **参数**：`project`, `character_a`, `character_b`, `relationship_type`
- **relationship_type 可选**：`knows`, `located_in`, `appears_in`, `leads_to`, `part_of`, `happens_at`, `mentions`, `related_to`
- **返回**：成功消息

```json
{"method":"tools/call","params":{"name":"add_relationship","arguments":{"project":"红楼梦","character_a":"贾宝玉","character_b":"林黛玉","relationship_type":"knows"}}}
```

#### `search_graph`

搜索节点。

- **参数**：`project`, `label`（过滤类型）
- **label 可选**：`character`, `location`, `scene`, `chapter`, `plotline`, `timeline`, `item`, `note`
- **返回**：匹配节点列表

```json
{"method":"tools/call","params":{"name":"search_graph","arguments":{"project":"红楼梦","label":"character"}}}
```

#### `semantic_search`

用向量检索按语义搜索节点。输入自然语言，而不是关键词。

- **参数**：`project`, `query`, `label`（可选）、`source`（可选，`original`/`continuation`）、`limit`（默认 10）
- **返回**：按相似度排序的节点 + 分数 + 角色画像字段
- **依赖**：配置好 embedding 服务；SQLite 后端无需额外服务，Milvus 后端需要 Milvus 已启动
- **向量来源**：导入时自动生成，或运行过 `cli vectorize`

```json
{"method":"tools/call","params":{"name":"semantic_search","arguments":{
  "project":"红楼梦",
  "query":"性格孤高、结局悲惨的女性角色",
  "label":"character",
  "limit":10
}}}
```

### 协议流程

1. 启动服务端：`novelbase-memory-mcp server`
2. 发送 `initialize` 请求获取协议版本：
   ```json
   {"jsonrpc":"2.0","id":1,"method":"initialize"}
   ```
3. 调用 `tools/list` 获取可用工具列表
4. 调用 `tools/call` 执行具体工具

### 集成示例

#### Python

```python
import subprocess, json

server = subprocess.Popen(
    ["novelbase-memory-mcp", "server"],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
)

def call(tool, args):
    req = {"jsonrpc":"2.0","id":1,"method":"tools/call",
           "params":{"name":tool,"arguments":args}}
    server.stdin.write(json.dumps(req) + "\n")
    server.stdin.flush()
    return json.loads(server.stdout.readline())

print(call("list_characters", {"project":"红楼梦"}))
```

#### JavaScript / Node.js

```javascript
import { spawn } from 'child_process';
const srv = spawn('novelbase-memory-mcp', ['server']);

function call(tool, args) {
    const req = {"jsonrpc":"2.0","id":1,"method":"tools/call",
                 "params":{"name":tool,"arguments":args}};
    srv.stdin.write(JSON.stringify(req) + '\n');
    return new Promise(r => srv.stdout.once('data', d => r(JSON.parse(d))));
}

console.log(await call('list_characters', {project:'红楼梦'}));
```

#### TypeScript（MCP SDK）

```typescript
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const transport = new StdioClientTransport({command:'novelbase-memory-mcp', args:['server']});
const client = new Client({name:'my-app', version:'1.0.0'});
await client.connect(transport);

const tools = await client.listTools();
const result = await client.callTool({name:'add_character',
    arguments:{project:'红楼梦', name:'贾宝玉', traits:'叛逆多情'}});
```

#### Rust

```rust
use std::process::{Command, Stdio};
use std::io::{BufRead, BufReader, Write};

let mut child = Command::new("novelbase-memory-mcp").arg("server")
    .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
let mut stdin = child.stdin.take().unwrap();
let mut stdout = BufReader::new(child.stdout.take().unwrap());

writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#)?;
let mut response = String::new();
stdout.read_line(&mut response)?;
println!("{}", response);
```

#### Java

```java
Process process = new ProcessBuilder("novelbase-memory-mcp", "server").start();
try (BufferedWriter w = new BufferedWriter(
        new OutputStreamWriter(process.getOutputStream()));
     BufferedReader r = new BufferedReader(
        new InputStreamReader(process.getInputStream()))) {
    w.write("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n");
    w.flush();
    System.out.println(r.readLine());
}
```

#### Go

```go
cmd := exec.Command("novelbase-memory-mcp", "server")
stdin, _ := cmd.StdinPipe()
stdout, _ := cmd.StdoutPipe()
cmd.Start()

request, _ := json.Marshal(map[string]any{
    "jsonrpc": "2.0", "id": 1, "method": "tools/list",
})
stdin.Write(append(request, '\n'))

reader := bufio.NewReader(stdout)
response, _ := reader.ReadString('\n')
fmt.Println(response)
```

---

## CLI 参考

| 命令 | 说明 |
|------|------|
| `server` | 启动 MCP 服务器 |
| `ui --port 8080` | 启动 Web UI |
| `init <项目名>` | 初始化新项目 |
| `cli add-character <角色名> --project <项目>` | 添加角色 |
| `cli add-relationship <A> <B> --type <类型> --project <项目>` | 添加关系 |
| `cli list-characters <项目>` | 列出角色 |
| `cli search <关键词> --project <项目>` | 关键词搜索（FTS5） |
| `cli search "<自然语言>" --project <项目> --semantic` | 向量语义检索（SQLite / Milvus） |
| `cli import <路径> --project <项目> --source <标记>` | 导入小说文件（同时生成向量） |
| `cli import ... --no-embed` | 只导入图结构，跳过 embedding / 向量 |
| `cli vectorize --project <项目> [--rebuild]` | 从 SQLite 全量重建向量索引 |
| `vector-status` | 查看向量后端、索引、embedding 配置（旧名 `milvus-status` 仍可用） |
| `config` | 配置管理 |

### 小说导入

```bash
# 原著导入（自动生成向量）
novelbase cli import ./chapters/ --project 三国演义 --source original

# 续写导入（新文件单独目录）
novelbase cli import ./续写/ --project 三国演义 --source continuation

# 只导入图结构（暂时不需要语义检索）
novelbase cli import ./chapters/ --project 三国演义 --no-embed

# 换模型 / 换后端 / 索引丢失后，从 SQLite 重建
novelbase cli vectorize --project 三国演义 --rebuild
```

`--source` 标记用于区分原著和续写，会写入向量索引的 `source` 字段，可按来源过滤语义检索。

### 语义检索

```bash
novelbase cli search "性格孤高、结局悲惨的女性角色" \
  --project 红楼梦 --semantic --label character --limit 10

novelbase cli search "大观园里的宴会" \
  --project 红楼梦 --semantic --source original
```

---

## 小说文件格式

每个章节保存为一个 `.md` 文件，支持以下 8 种结构化章节。

### 角色

```markdown
## 角色
- 本名：别名1、别名2（身份，性格，外貌：xxx，动机：xxx，心理：xxx，结局：xxx）
- 贾宝玉：怡红公子、宝二爷（公子，叛逆多情，外貌：面若中秋之月，结局：出家为僧）
- 林黛玉：颦儿、潇湘妃子（小姐，多愁善感，外貌：闲静时如姣花照水，结局：泪尽而逝）
```

支持简洁格式（向后兼容）：

```markdown
## 角色
- 张三：剑客，性格勇敢
- 李四
```

### 地点 / 关系 / 情节脉络 / 冲突 / 伏笔 / 反转 / 标签 / 环境

```markdown
## 地点
- 大观园：贾府省亲所建

## 关系
- 贾宝玉 → 林黛玉：表兄妹，木石前盟

## 情节脉络
- 开端：1-5回，人物出场
- 发展：6-80回，矛盾积累
- 结局：101-120回，树倒猢狲散

## 冲突
- 贾宝玉 vs 贾政 → 仕途与自由的矛盾

## 伏笔
- 判词 → 人物结局：金陵十二钗判词预示命运
- 刘姥姥进大观园 → 贾府败落后救巧姐

## 反转
- 预期：金玉良缘 → 实际：宝玉出家

## 标签
- 情节：元妃省亲、抄检大观园、黛玉葬花
- 文化：中医药、诗词、饮食、建筑
- 时空：乾隆年间、大观园、潇湘馆

## 环境
- 时代：清朝乾隆年间
- 社会：封建大家族，等级森严
- 风俗：元宵节、中秋节、诗社
- 文化：诗词、戏曲、园林
```

---

## 数据模型

### 节点类型

| 标签 | 说明 | 属性 |
|------|------|------|
| `Character` | 角色 | name, aliases, identity, personality, appearance, motivation, psychology, fate, chapter, source_line, source |
| `Location` | 地点 | name, description, chapter, source_line |
| `File` | 章节文件 | name, file_path, chapter, source |
| `Scene` | 情节阶段 | plot_phase, chapters |
| `Note` | 备注（冲突/伏笔/标签等） | type, description |

### 边类型（11 种）

| 类型 | 含义 | 小说场景举例 |
|------|------|------------|
| `KNOWS` | 认识/关联 | 贾宝玉 → 林黛玉：表兄妹 |
| `LOCATED_IN` | 位于 | 潇湘馆 → 大观园 |
| `APPEARS_IN` | 出现在 | 贾宝玉 → 第一章 |
| `LEADS_TO` | 导致 | 抄检大观园 → 晴雯被逐 |
| `PART_OF` | 从属于 | 第一章 → 红楼梦 |
| `HAPPENS_AT` | 发生在 | 黛玉葬花 → 大观园 |
| `MENTIONS` | 提及 | 第一章 → 贾宝玉 |
| `RELATED_TO` | 关联 | 一般关系 |
| `FORESHADOWS` | 伏笔 | 判词 → 人物结局 |
| `TWIST` | 反转 | 金玉良缘 → 宝玉出家 |
| `TAGGED_WITH` | 标签标记 | 第一章 → 标签"元妃省亲" |

---

## 存储结构

### SQLite（图结构 + 原文溯源）

| 表 | 用途 |
|----|------|
| `projects` | 小说项目 |
| `nodes` | 所有节点（角色/地点/场景等）及属性 |
| `edges` | 节点间 11 种关系边 |
| `nodes_fts` | FTS5 关键词检索索引 |
| `file_hashes` | 文件哈希（增量导入） |
| `traces` | 每次索引的耗时/文件数/节点数 |
| `config` | 项目级键值配置 |

### SQLite 本地向量（默认）

| 表 | 用途 |
|----|------|
| `vector_nodes` | 每个节点一行：`node_id` 主键、`project`、`label`、`name`、`source`、`dim`、`vector`（归一化 f32 BLOB）、`updated_at` |
| `vector_meta` | 当前索引维度，用于检测 embedding 模型变化 |

- 检索：按 `project` / `label` / `source` 过滤后计算余弦相似度，取 top-k。
- 所有向量都是可重建的；换模型时运行 `cli vectorize --rebuild`。
- 备份：直接复制 `novelbase.db`。

### Milvus（可选）

默认集合：`novelbase_nodes_<dim>`，例如 `novelbase_nodes_1024`。

| 字段 | 类型 | 说明 |
|------|------|------|
| `node_id` | Int64（主键） | SQLite 节点 ID |
| `project` | VarChar(256) | 项目名，检索时强制过滤 |
| `label` | VarChar(64) | Character / Location / Note… |
| `name` | VarChar(2048) | 节点名，便于直接展示 |
| `source` | VarChar(64) | original / continuation |
| `vector` | FloatVector(dim) | 由所选 embedding 模型生成 |

索引：**HNSW + COSINE**（`M=16`、`efConstruction=200`，检索 `ef=64`）。每个项目通过 `project == "..."` 过滤，互不干扰。细节见 [docs/milvus.md](docs/milvus.md)。

搜索流程：

```
用户输入自然语言
  → embedding 服务生成查询向量
  → SQLite 余弦扫描 或 Milvus HNSW 检索
     filter: project == "红楼梦" and label == "Character"
  → top-k 节点 ID + 相似度
  → SQLite 按 ID 回填完整属性/关系
```

---

## 架构

```
src/
  main.rs                入口（CLI + MCP 服务器 + Web UI）
  cli/mod.rs             clap 命令行定义
  models/                数据模型（Node, Edge, NodeLabel, EdgeType）
  store/                 SQLite 存储（图结构 + FTS5 + 增量哈希）
    node.rs              Node 数据库操作
    edge.rs              Edge 数据库操作
    file_hashes.rs       增量导入哈希
  pipeline/              多 pass 导入流水线
    passes/
      discover.rs        文件发现（.md 扫描 + .novelignore）
      parse_chapter.rs   章节解析（角色/地点/关系/情节/伏笔等）
    graph_buf/           内存图缓冲区
  vector/                语义向量
    backend.rs           向量后端 trait / 公共类型
    embed.rs             Embedding 客户端（OpenAI 兼容 / 百炼 / Ollama）
    sqlite.rs            SQLite 本地向量索引（默认）
    milvus.rs            Milvus RESTful API v2 客户端（可选）
    text.rs              节点 → 可嵌入文本
  mcp/                   MCP 服务器（JSON-RPC）
    protocol.rs          协议类型
    tools.rs             18 个 MCP 工具
  ui/                    Web UI（axum + D3.js）
docker-compose.milvus.yml
```

导入流程：

```
.md 文件 → DiscoverPass（发现文件）
         → ParseChapterPass（解析角色/地点/关系/伏笔…）
         → GraphBuffer → dump_to_store → SQLite（真实 ID）
                                      └→ vector sync
                                          文本 → Embedding API → 向量
                                               → SQLite / Milvus upsert
                                               → 清理孤儿向量
```

查询流程：

```
keyword → SQLite FTS5
自然语言 → Embedding API → SQLite 余弦 / Milvus HNSW → node IDs → SQLite 详情
图关系 → SQLite edges 遍历
```

---

## 技术栈

| 组件 | 选型 |
|------|------|
| 语言 | Rust 2021 edition |
| 图存储 | SQLite (bundled, FTS5, WAL) |
| 向量数据库 | **SQLite 本地表（默认）** / **Milvus 3.x Standalone（可选）** |
| 向量客户端 | SQLite + rusqlite；Milvus RESTful API v2（ureq，同步 HTTP） |
| Embedding | 任意 OpenAI 兼容 / 百炼原生 / Ollama 服务（不绑定厂商） |
| 索引 | SQLite 暴力余弦 / Milvus HNSW + COSINE |
| CLI | clap v4 |
| 并行 | rayon |
| Web | axum + tokio + D3.js |
| 哈希 | sha2 |

---

## 配置

复制 `.env.example` 为 `.env` 并按需修改；程序启动时自动读取项目根目录的 `.env`
（`.env` 已加入 `.gitignore`，不会提交）。

### 核心配置

| 环境变量 | 默认值 | 说明 |
|---------|--------|------|
| `VECTOR_BACKEND` | `sqlite` | `sqlite`（本地）/ `milvus` |
| `EMBEDDING_URL` | *(必填)* | 完整 Embedding 接口 URL |
| `EMBEDDING_API_KEY` | 空 | API Key；本地服务通常不需要 |
| `EMBEDDING_MODEL` | *(必填)* | 模型名 |
| `EMBEDDING_DIM` | `auto` | 向量维度；`auto` 自动探测 |
| `EMBEDDING_BATCH_SIZE` | `20` | 批大小；百炼原生上限 20 |
| `EMBEDDING_API` | 自动 | `openai` / `dashscope` / `ollama` |
| `EMBEDDING_AUTH_HEADER` | `Authorization` | Azure 可用 `api-key` |
| `EMBEDDING_AUTH_PREFIX` | `Bearer` | `api-key` 场景可留空 |
| `EMBEDDING_TIMEOUT_SECS` | `120` | 请求超时 |
| `RUST_LOG` | `info` | 日志级别 |

### Milvus 配置（仅 `VECTOR_BACKEND=milvus`）

| 环境变量 | 默认值 | 说明 |
|---------|--------|------|
| `MILVUS_URI` | `http://localhost:19530` | Milvus REST 地址 |
| `MILVUS_TOKEN` | `root:Milvus` | 认证 token |
| `MILVUS_COLLECTION` | `novelbase_nodes_<dim>` | 集合名；显式指定后换模型建议换新集合 |
| `MILVUS_DIM` | 跟随 embedding | 可选期望维度，必须与实际一致 |

兼容旧变量：`QWEN_API_KEY`、`QWEN_EMBEDDING_URL`、`QWEN_EMBEDDING_MODEL`、
`QWEN_EMBEDDING_DIM`、`DASHSCOPE_*`。

### Milvus 运维

```bash
# 启动
docker compose -f docker-compose.milvus.yml up -d

# 健康检查（返回 OK）
curl -f http://localhost:9091/healthz

# 查看状态
cargo run --release -- vector-status

# 停止（保留数据）
docker compose -f docker-compose.milvus.yml down

# 停止并删除数据
docker compose -f docker-compose.milvus.yml down
rm -rf .milvus
```

Milvus Web UI：`http://localhost:9091/webui/`

### 常见问题

| 问题 | 处理 |
|------|------|
| `未配置 EMBEDDING_URL` | 填写 embedding 接口地址；`.env.example` 有多种例子 |
| Embedding API 401/403 | Key 无效或没有模型权限；检查 `EMBEDDING_API_KEY`、认证头 |
| 本地 embedding 连接失败 | 确认 Ollama / LM Studio / vLLM 已启动，端口和 URL 正确 |
| SQLite 维度不一致 | `cli vectorize --rebuild`，或把 `EMBEDDING_DIM` 改回原维度 |
| 导入成功但语义检索没结果 | 检查 `vector-status` 向量数；必要时 `cli vectorize --project <项目>` |
| 换后端后没有结果 | 新后端还没有向量，运行 `cli vectorize --rebuild` |
| `无法连接 Milvus` | 先 `docker compose -f docker-compose.milvus.yml up -d`，再 `curl localhost:9091/healthz` |
| 换了 embedding 模型/维度 | 改配置后运行 `cli vectorize --rebuild`；Milvus 显式集合名需换新集合 |
| 向量数比节点数多 | 运行 `cli vectorize --project <项目>` 清理孤儿向量 |
| 端口 19530/9091 被占用 | 修改 `docker-compose.milvus.yml` 的端口映射并同步设置 `MILVUS_URI` |

更多排错见 [docs/vector.md](docs/vector.md)。

---

## 许可

MIT
