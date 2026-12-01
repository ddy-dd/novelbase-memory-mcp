//! MCP 工具定义和分发
//!
//! # 学习重点
//! - 函数指针风格的 trait 设计
//! - serde_json::Value 的动态操作
//! - match 代替 if-else 链实现分发

use super::protocol::ToolResult;
use crate::models::{Edge, EdgeType, Node, NodeLabel};
use crate::store::Store;
use crate::vector::{self, SemanticSearch};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

// ============================================================
// 工具定义
// ============================================================

/// MCP 工具描述
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: serde_json::Value,
}

/// 返回所有可用工具
pub fn all_tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "add_character",
            description: "添加角色到知识图谱",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "name": {"type": "string", "description": "角色名"},
                    "traits": {"type": "string", "description": "角色特征"}
                },
                "required": ["project", "name"]
            }),
        },
        ToolDef {
            name: "list_characters",
            description: "列出项目中的所有角色",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"}
                },
                "required": ["project"]
            }),
        },
        ToolDef {
            name: "add_relationship",
            description: "添加两个角色之间的关系",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string"},
                    "character_a": {"type": "string", "description": "角色A的名字"},
                    "character_b": {"type": "string", "description": "角色B的名字"},
                    "relationship_type": {
                        "type": "string",
                        "enum": ["knows", "located_in", "appears_in", "leads_to", "part_of", "happens_at", "mentions", "related_to"],
                        "description": "关系类型"
                    }
                },
                "required": ["project", "character_a", "character_b", "relationship_type"]
            }),
        },
        ToolDef {
            name: "search_graph",
            description: "按标签搜索知识图谱中的节点",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string"},
                    "label": {
                        "type": "string",
                        "enum": ["character", "location", "scene", "chapter", "plotline", "timeline", "item", "note"],
                        "description": "节点标签"
                    }
                },
                "required": ["project", "label"]
            }),
        },
        ToolDef {
            name: "get_node_info",
            description: "获取知识图谱中某个节点的详细信息（属性、关联关系等）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "name": {"type": "string", "description": "节点名"}
                },
                "required": ["project", "name"]
            }),
        },
        // ── 新增工具 ──
        ToolDef {
            name: "search_nodes",
            description: "按名字模糊搜索所有类型的节点（角色/地点/章节等）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "query": {"type": "string", "description": "搜索关键词"},
                    "label": {
                        "type": "string",
                        "description": "节点标签过滤（可选），如 character/location/chapter"
                    },
                    "limit": {"type": "number", "description": "最大返回数（默认 20）"}
                },
                "required": ["project", "query"]
            }),
        },
        ToolDef {
            name: "semantic_search",
            description: "用向量检索按语义搜索节点——输入自然语言（如「性格孤高、结局悲惨的女性角色」），返回最相似的节点和相似度。向量后端由 VECTOR_BACKEND 决定（默认 SQLite 本地库，可选 Milvus）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "query": {"type": "string", "description": "自然语言查询文本"},
                    "label": {
                        "type": "string",
                        "description": "节点标签过滤（可选），如 character/location/note"
                    },
                    "source": {
                        "type": "string",
                        "description": "来源过滤（可选）：original 原著 / continuation 续写"
                    },
                    "limit": {"type": "number", "description": "返回数量（默认 10，最大 100）"}
                },
                "required": ["project", "query"]
            }),
        },
        ToolDef {
            name: "get_chapter_characters",
            description: "获取指定章节中的所有登场角色",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "chapter_name": {"type": "string", "description": "章节名，如「第一章」"}
                },
                "required": ["project", "chapter_name"]
            }),
        },
        ToolDef {
            name: "get_character_appearances",
            description: "获取某个角色出现的所有章节",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "character_name": {"type": "string", "description": "角色名"}
                },
                "required": ["project", "character_name"]
            }),
        },
        ToolDef {
            name: "get_project_stats",
            description: "获取项目的全局统计信息（节点数、角色数、章节数等）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"}
                },
                "required": ["project"]
            }),
        },
        ToolDef {
            name: "query_connections",
            description: "查询某个节点关联的所有节点和关系（角色关系网查询）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "name": {"type": "string", "description": "节点名（角色/地点等）"}
                },
                "required": ["project", "name"]
            }),
        },
        ToolDef {
            name: "list_unresolved_foreshadows",
            description: "列出项目中所有待收回的伏笔（还没兑现的铺垫）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"}
                },
                "required": ["project"]
            }),
        },
        // ══════════════════════════════════════════════════════════
        // 新增 6 个 MCP 工具（对齐 codebase-memory-mcp）
        // ══════════════════════════════════════════════════════════
        ToolDef {
            name: "get_story_overview",
            description: "获取故事全景概览——角色/地点/章节/伏笔/故事线/索引状态 一键总览",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"}
                },
                "required": ["project"]
            }),
        },
        ToolDef {
            name: "get_writing_context",
            description: "获取当前章节的写作上下文——出场角色/地点/待收回伏笔/冲突/故事线",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "chapter_name": {"type": "string", "description": "章节名，如「第一章」"}
                },
                "required": ["project", "chapter_name"]
            }),
        },
        ToolDef {
            name: "detect_changes",
            description: "检测项目的最近变更（基于 git diff）——新增/修改/删除的文件",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "since": {"type": "string", "description": "Git 参照（默认 HEAD~1），如 HEAD~3、v0.1"}
                },
                "required": ["project"]
            }),
        },
        ToolDef {
            name: "trace_plotline",
            description: "追踪情节线——从某个节点出发沿 FORESHADOWS/LEADS_TO 边探索关联图谱",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "start_name": {"type": "string", "description": "起始节点名"},
                    "direction": {
                        "type": "string",
                        "enum": ["outbound", "inbound", "both"],
                        "description": "遍历方向"
                    },
                    "depth": {"type": "integer", "description": "遍历深度（默认 3）"}
                },
                "required": ["project", "start_name"]
            }),
        },
        ToolDef {
            name: "query_novel",
            description: "灵活查询知识图谱——按标签/名字/属性/关联边过滤查询节点",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "label": {"type": "string", "description": "节点标签过滤（可选）"},
                    "name_pattern": {"type": "string", "description": "名字模糊匹配（LIKE）"},
                    "property_query": {"type": "object", "description": "属性条件，如 {\"foreshadow_status\": \"pending\"}"},
                    "edge_type": {"type": "string", "description": "关联边类型，配合 label 查关联节点"},
                    "edge_direction": {"type": "string", "enum": ["outbound", "inbound"], "description": "边方向"},
                    "limit": {"type": "integer", "description": "最大返回数（默认 50）"}
                },
                "required": ["project"]
            }),
        },
        ToolDef {
            name: "manage_config",
            description: "管理项目配置——获取/设置/列出/删除配置项（auto_index/default_project 等）",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "项目名"},
                    "action": {
                        "type": "string",
                        "enum": ["get", "set", "list", "delete"],
                        "description": "操作"
                    },
                    "key": {"type": "string", "description": "配置键名"},
                    "value": {"type": "string", "description": "配置值（set 时需要）"}
                },
                "required": ["project", "action"]
            }),
        },
    ]
}

// ============================================================
// 工具参数解析（serde 自动反序列化）
// ============================================================

#[derive(serde::Deserialize)]
struct AddCharacterArgs {
    project: String,
    name: String,
    traits: Option<String>,
}

#[derive(serde::Deserialize)]
struct ListCharactersArgs {
    project: String,
}

#[derive(serde::Deserialize)]
struct AddRelationshipArgs {
    project: String,
    character_a: String,
    character_b: String,
    relationship_type: String,
}

#[derive(serde::Deserialize)]
struct SearchGraphArgs {
    project: String,
    label: String,
}

#[derive(serde::Deserialize)]
struct GetNodeInfoArgs {
    project: String,
    name: String,
}

#[derive(serde::Deserialize)]
struct SearchNodesArgs {
    project: String,
    query: String,
    label: Option<String>,
    limit: Option<usize>,
}

#[derive(serde::Deserialize)]
struct SemanticSearchArgs {
    project: String,
    query: String,
    label: Option<String>,
    source: Option<String>,
    limit: Option<usize>,
}

#[derive(serde::Deserialize)]
struct GetChapterCharsArgs {
    project: String,
    chapter_name: String,
}

#[derive(serde::Deserialize)]
struct GetCharAppearancesArgs {
    project: String,
    character_name: String,
}

#[derive(serde::Deserialize)]
struct GetProjectStatsArgs {
    project: String,
}

#[derive(serde::Deserialize)]
struct QueryConnectionsArgs {
    project: String,
    name: String,
}

#[derive(serde::Deserialize)]
struct ListForeshadowsArgs {
    project: String,
}

// ═══════════════════════════════════════════════════════════════
// 新增工具参数
// ═══════════════════════════════════════════════════════════════

#[derive(serde::Deserialize)]
struct StoryOverviewArgs {
    project: String,
}

#[derive(serde::Deserialize)]
struct WritingContextArgs {
    project: String,
    chapter_name: String,
}

#[derive(serde::Deserialize)]
struct DetectChangesArgs {
    project: String,
    since: Option<String>,
}

#[derive(serde::Deserialize)]
struct TracePlotlineArgs {
    project: String,
    start_name: String,
    direction: Option<String>,
    depth: Option<usize>,
}

#[derive(serde::Deserialize)]
struct QueryNovelArgs {
    project: String,
    label: Option<String>,
    name_pattern: Option<String>,
    property_query: Option<serde_json::Value>,
    edge_type: Option<String>,
    edge_direction: Option<String>,
    limit: Option<usize>,
}

#[derive(serde::Deserialize)]
struct ManageConfigArgs {
    project: String,
    action: String,
    key: Option<String>,
    value: Option<String>,
}

// ============================================================
// 工具分发与处理
// ============================================================

/// 调用某个工具，返回 JSON 格式的结果
///
/// 💡 参数 args 已经是解析好的 JSON Value
///    用 serde_json::from_value 可以进一步反序列化成具体类型
pub fn dispatch_tool(
    store: &Store,
    semantic: &Arc<SemanticSearch>,
    tool_name: &str,
    args: serde_json::Value,
) -> ToolResult {
    match tool_name {
        "add_character" => handle_add_character(store, args),
        "list_characters" => handle_list_characters(store, args),
        "add_relationship" => handle_add_relationship(store, args),
        "search_graph" => handle_search_graph(store, args),
        "get_node_info" => handle_get_node_info(store, args),
        "search_nodes" => handle_search_nodes(store, args),
        "semantic_search" => handle_semantic_search(store, semantic, args),
        "get_chapter_characters" => handle_get_chapter_characters(store, args),
        "get_character_appearances" => handle_get_character_appearances(store, args),
        "get_project_stats" => handle_get_project_stats(store, args),
        "query_connections" => handle_query_connections(store, args),
        "list_unresolved_foreshadows" => handle_list_unresolved_foreshadows(store, args),
        "get_story_overview" => handle_get_story_overview(store, args),
        "get_writing_context" => handle_get_writing_context(store, args),
        "detect_changes" => handle_detect_changes(store, args),
        "trace_plotline" => handle_trace_plotline(store, args),
        "query_novel" => handle_query_novel(store, args),
        "manage_config" => handle_manage_config(store, args),
        _ => ToolResult::error(format!("未知工具: {}", tool_name)),
    }
}

/// 用 StoreError → ToolResult 的转换辅助
fn store_result<T>(
    result: Result<T, crate::store::StoreError>,
    ok_msg: impl FnOnce(&T) -> String,
) -> ToolResult {
    match result {
        Ok(val) => ToolResult::text(ok_msg(&val)),
        Err(e) => ToolResult::error(format!("存储错误: {}", e)),
    }
}

/// 确保项目存在（自动创建），失败则返回错误
fn ensure_project(store: &Store, name: &str) -> Result<(), ToolResult> {
    store
        .ensure_project(name)
        .map_err(|e| ToolResult::error(format!("创建项目失败: {}", e)))
}

/// 添加角色
fn handle_add_character(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: AddCharacterArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let qn = format!("{}.{}", params.project, params.name);
    let mut node = Node::new(&params.project, NodeLabel::Character, &params.name, &qn);
    if let Some(t) = params.traits {
        node.properties.insert("traits", t);
    }

    store_result(store.upsert_node(&node), |id| {
        format!("角色 '{}' 已添加 (ID: {})", params.name, id)
    })
}

/// 列出角色
fn handle_list_characters(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: ListCharactersArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    match store.find_nodes_by_label(&params.project, NodeLabel::Character) {
        Ok(characters) => {
            if characters.is_empty() {
                ToolResult::text(format!("项目 '{}' 中没有角色", params.project))
            } else {
                let mut lines = format!("📋 角色列表（项目: {}）:\n", params.project);
                for c in &characters {
                    lines.push_str(&format!("  - {} (ID: {})\n", c.name, c.id));
                }
                lines.push_str(&format!("共 {} 个角色", characters.len()));
                ToolResult::text(lines)
            }
        }
        Err(e) => ToolResult::error(format!("查询失败: {}", e)),
    }
}

/// 添加关系
fn handle_add_relationship(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: AddRelationshipArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let a_qn = format!("{}.{}", params.project, params.character_a);
    let b_qn = format!("{}.{}", params.project, params.character_b);

    let a = match store.find_node_by_qn(&params.project, &a_qn) {
        Ok(Some(n)) => n,
        Ok(None) => return ToolResult::error(format!("未找到角色: {}", params.character_a)),
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    let b = match store.find_node_by_qn(&params.project, &b_qn) {
        Ok(Some(n)) => n,
        Ok(None) => return ToolResult::error(format!("未找到角色: {}", params.character_b)),
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    let edge_type = match EdgeType::from_str(&params.relationship_type) {
        Some(t) => t,
        None => return ToolResult::error(format!("未知关系类型: {}", params.relationship_type)),
    };

    let edge = Edge::new(&params.project, a.id, b.id, edge_type);
    store_result(store.insert_edge(&edge), |id| {
        format!(
            "关系已添加 (ID: {}) — {} --[{}]--> {}",
            id,
            params.character_a,
            params.relationship_type.to_uppercase(),
            params.character_b
        )
    })
}

/// 搜索图谱
fn handle_search_graph(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: SearchGraphArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };

    let node_label = match NodeLabel::from_str(&params.label) {
        Some(l) => l,
        None => return ToolResult::error(format!("未知标签: {}", params.label)),
    };

    match store.find_nodes_by_label(&params.project, node_label) {
        Ok(nodes) => {
            if nodes.is_empty() {
                ToolResult::text(format!("没有找到 [{}] 类型的节点", params.label))
            } else {
                let mut lines = format!("📋 找到 {} 个 [{}] 节点:\n", nodes.len(), params.label);
                for n in &nodes {
                    lines.push_str(&format!("  - {} (ID: {})\n", n.name, n.id));
                }
                ToolResult::text(lines)
            }
        }
        Err(e) => ToolResult::error(format!("查询失败: {}", e)),
    }
}

/// 获取节点详细信息（属性 + 关联关系）
fn handle_get_node_info(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: GetNodeInfoArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let qn = format!("{}.{}", params.project, params.name);
    let node = match store.find_node_by_qn(&params.project, &qn) {
        Ok(Some(n)) => n,
        Ok(None) => return ToolResult::error(format!("未找到节点: {}", params.name)),
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    let mut lines = format!("📋 节点详情: {}\n", node.name);
    lines.push_str(&format!("  ID: {}\n", node.id));
    lines.push_str(&format!("  类型: {}\n", node.label.cn_name()));
    if let Some(fp) = &node.file_path {
        if !fp.is_empty() {
            lines.push_str(&format!("  文件: {}\n", fp));
        }
    }
    let traits = node.properties.get_str("traits").unwrap_or_default();
    if !traits.is_empty() {
        lines.push_str(&format!("  特征: {}\n", traits));
    }
    let alias = node.properties.get_str("alias").unwrap_or_default();
    if !alias.is_empty() {
        lines.push_str(&format!("  别名: {}\n", alias));
    }

    let edges = match store.find_edges_for_node(node.id) {
        Ok(e) => e,
        Err(_) => vec![],
    };
    if !edges.is_empty() {
        lines.push_str(&format!("\n🔗 关联关系 ({} 条):\n", edges.len()));
        for edge in &edges {
            let other_id = if edge.source_id == node.id {
                edge.target_id
            } else {
                edge.source_id
            };
            let direction = if edge.source_id == node.id {
                "→"
            } else {
                "←"
            };
            if let Ok(Some(other)) = store.find_node_by_id(other_id) {
                lines.push_str(&format!(
                    "  {} {} [{}] {}\n",
                    node.name,
                    direction,
                    edge.edge_type.as_str(),
                    other.name
                ));
            }
        }
    }

    ToolResult::text(lines)
}

// ═══════════════════════════════════════════════════════════════════
// 新增工具处理函数
// ═══════════════════════════════════════════════════════════════════

/// 搜索节点（按名字模糊搜索，可过滤标签）
fn handle_search_nodes(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: SearchNodesArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let limit = params.limit.unwrap_or(20).min(100);
    let pattern = format!("%{}%", params.query);

    // 构建参数列表（动态 SQL 避免闭包类型不匹配）
    let (sql, param_values): (String, Vec<Box<dyn rusqlite::types::ToSql>>) = if let Some(
        ref label,
    ) = params.label
    {
        if NodeLabel::from_str(label).is_none() {
            return ToolResult::error(format!(
                "未知标签: {}，可用: character/location/scene/chapter/plotline/timeline/item/note",
                label
            ));
        }
        (
            "SELECT id, name, label FROM nodes WHERE project = ?1 AND label = ?2 AND name LIKE ?3 ORDER BY name LIMIT ?4".to_string(),
            vec![
                Box::new(params.project.clone()),
                Box::new(label.clone()),
                Box::new(pattern.clone()),
                Box::new(limit as i64),
            ],
        )
    } else {
        (
            "SELECT id, name, label FROM nodes WHERE project = ?1 AND name LIKE ?2 ORDER BY name LIMIT ?3".to_string(),
            vec![
                Box::new(params.project.clone()),
                Box::new(pattern.clone()),
                Box::new(limit as i64),
            ],
        )
    };

    let refs: Vec<&dyn rusqlite::types::ToSql> = param_values.iter().map(|p| p.as_ref()).collect();
    match store.conn.prepare(&sql) {
        Ok(mut stmt) => {
            let rows = stmt.query_map(refs.as_slice(), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            });

            match rows {
                Ok(rows) => {
                    let results: Vec<_> = rows.flatten().collect();
                    if results.is_empty() {
                        ToolResult::text(format!("未找到匹配「{}」的节点", params.query))
                    } else {
                        let mut lines = format!(
                            "🔍 搜索「{}」: 找到 {} 个节点\n",
                            params.query,
                            results.len()
                        );
                        for (id, name, label) in &results {
                            let cn = NodeLabel::from_str(label)
                                .map(|l| l.cn_name())
                                .unwrap_or(label);
                            lines.push_str(&format!("  - {} [{}] (ID: {})\n", name, cn, id));
                        }
                        ToolResult::text(lines)
                    }
                }
                Err(e) => ToolResult::error(format!("查询失败: {}", e)),
            }
        }
        Err(e) => ToolResult::error(format!("查询失败: {}", e)),
    }
}

/// 语义检索（SQLite 本地向量库或 Milvus）
fn handle_semantic_search(
    store: &Store,
    semantic: &Arc<SemanticSearch>,
    args: serde_json::Value,
) -> ToolResult {
    let params: SemanticSearchArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let label = match params.label.as_deref() {
        Some(label) => match vector::text::canonical_label(label) {
            Some(label) => Some(label),
            None => {
                return ToolResult::error(format!(
                    "未知标签: {}，可用: character/location/scene/chapter/plotline/timeline/item/note/organization",
                    label
                ))
            }
        },
        None => None,
    };
    let limit = params.limit.unwrap_or(10).clamp(1, 100);

    let hits = match semantic.search(
        &params.project,
        &params.query,
        label.as_deref(),
        params.source.as_deref(),
        limit,
    ) {
        Ok(hits) => hits,
        Err(e) => {
            return ToolResult::error(format!(
                "语义检索失败: {e:#}\n\
                 {}\n\
                 可用 `novelbase-memory-mcp vector-status` 检查配置；\n\
                 如果刚导入过数据，可运行：novelbase-memory-mcp cli vectorize --project {}",
                semantic.troubleshooting(),
                params.project
            ))
        }
    };

    if hits.is_empty() {
        return ToolResult::text(format!("没有找到与「{}」语义相近的节点", params.query));
    }

    let ids: Vec<i64> = hits.iter().map(|hit| hit.node_id).collect();
    let by_id: HashMap<i64, Node> = match store.find_nodes_by_ids(&params.project, &ids) {
        Ok(nodes) => nodes.into_iter().map(|node| (node.id, node)).collect(),
        Err(_) => HashMap::new(),
    };

    let mut lines = format!(
        "🔎 语义搜索「{}」（{}）: {} 个结果\n\n",
        params.query,
        semantic.backend_label(),
        hits.len()
    );
    for hit in &hits {
        let cn = NodeLabel::from_str(&hit.label)
            .map(|label| label.cn_name().to_string())
            .unwrap_or_else(|| hit.label.clone());
        lines.push_str(&format!(
            "  - {} [{}]  相似度 {:.4}  (ID: {})\n",
            hit.name, cn, hit.score, hit.node_id
        ));
        if let Some(node) = by_id.get(&hit.node_id) {
            for key in [
                "aliases",
                "identity",
                "personality",
                "motivation",
                "fate",
                "description",
            ] {
                if let Some(value) = node.properties.get_str(key) {
                    if !value.trim().is_empty() {
                        lines.push_str(&format!("      {}: {}\n", key, value));
                    }
                }
            }
        }
    }
    ToolResult::text(lines)
}

/// 获取章节角色列表
fn handle_get_chapter_characters(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: GetChapterCharsArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };

    let pattern = format!("%{}%", params.chapter_name);
    let mut lines = String::new();

    // 找匹配的章节节点
    match store.conn.prepare(
        "SELECT id, name FROM nodes WHERE project = ?1 AND name LIKE ?2 AND label IN ('Chapter','Scene','Timeline') LIMIT 5"
    ) {
        Ok(mut stmt) => {
            if let Ok(rows) = stmt.query_map(rusqlite::params![params.project, pattern], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            }) {
                let chapters: Vec<(i64, String)> = rows.flatten().collect();
                if chapters.is_empty() {
                    return ToolResult::error(format!("未找到章节: {}", params.chapter_name));
                }

                for (ch_id, ch_name) in &chapters {
                    lines.push_str(&format!("📖 {}:\n", ch_name));
                    // 查该章节的角色
                    match store.conn.prepare(
                        "SELECT DISTINCT n.name FROM edges e JOIN nodes n ON e.source_id = n.id \
                         WHERE e.target_id = ?1 AND e.type = 'APPEARS_IN' AND n.project = ?2 \
                         ORDER BY n.name LIMIT 50"
                    ) {
                        Ok(mut estmt) => {
                            if let Ok(erows) = estmt.query_map(rusqlite::params![ch_id, params.project], |r| {
                                r.get::<_, String>(0)
                            }) {
                                let chars: Vec<String> = erows.flatten().collect();
                                if chars.is_empty() {
                                    lines.push_str("  （无角色数据）\n");
                                } else {
                                    for cname in &chars {
                                        lines.push_str(&format!("  🎭 {}\n", cname));
                                    }
                                    lines.push_str(&format!("  共 {} 个角色\n", chars.len()));
                                }
                            }
                        }
                        Err(e) => lines.push_str(&format!("  查询失败: {}\n", e)),
                    }
                }
            }
        }
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    }

    ToolResult::text(lines)
}

/// 获取角色出场章节
fn handle_get_character_appearances(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: GetCharAppearancesArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };

    let pattern = format!("%{}%", params.character_name);
    let mut lines = String::new();

    // 找匹配的角色
    match store.conn.prepare(
        "SELECT id, name FROM nodes WHERE project = ?1 AND name LIKE ?2 AND label = 'Character' LIMIT 5"
    ) {
        Ok(mut stmt) => {
            if let Ok(rows) = stmt.query_map(rusqlite::params![params.project, pattern], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            }) {
                let chars: Vec<(i64, String)> = rows.flatten().collect();
                if chars.is_empty() {
                    return ToolResult::error(format!("未找到角色: {}", params.character_name));
                }

                for (char_id, char_name) in &chars {
                    lines.push_str(&format!("🎭 {} 出场章节:\n", char_name));
                    match store.conn.prepare(
                        "SELECT DISTINCT n.name, n.label FROM edges e JOIN nodes n ON e.target_id = n.id \
                         WHERE e.source_id = ?1 AND e.type = 'APPEARS_IN' \
                           AND n.project = ?2 AND n.label IN ('Chapter','Scene','Timeline') \
                         ORDER BY n.id LIMIT 50"
                    ) {
                        Ok(mut estmt) => {
                            if let Ok(erows) = estmt.query_map(rusqlite::params![char_id, params.project], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                            }) {
                                let chapters: Vec<(String, String)> = erows.flatten().collect();
                                if chapters.is_empty() {
                                    lines.push_str("  （暂未记录出场）\n");
                                } else {
                                    for (ch_name, ch_label) in &chapters {
                                        lines.push_str(&format!("  📖 {} [{}]\n", ch_name, ch_label));
                                    }
                                    lines.push_str(&format!("  共 {} 次出场\n", chapters.len()));
                                }
                            }
                        }
                        Err(e) => lines.push_str(&format!("  查询失败: {}\n", e)),
                    }
                }
            }
        }
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    }

    ToolResult::text(lines)
}

/// 获取项目统计
fn handle_get_project_stats(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: GetProjectStatsArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let total_nodes = store.count_nodes(&params.project).unwrap_or(0);
    let total_edges = store.count_edges(&params.project).unwrap_or(0);

    // 节点类型分布
    let mut node_types = Vec::new();
    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT label, COUNT(*) as cnt FROM nodes WHERE project = ?1 GROUP BY label ORDER BY cnt DESC"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![params.project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        }) {
            for row in rows.flatten() { node_types.push(row); }
        }
    }

    // 角色出场排行 Top5
    let mut top_chars = Vec::new();
    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT n.name, COUNT(e.id) as apps FROM nodes n \
         LEFT JOIN edges e ON e.source_id = n.id AND e.type = 'APPEARS_IN' \
         WHERE n.project = ?1 AND n.label = 'Character' \
         GROUP BY n.id ORDER BY apps DESC LIMIT 5",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![params.project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        }) {
            for row in rows.flatten() {
                top_chars.push(row);
            }
        }
    }

    let mut lines = format!("📊 项目统计: {}\n", params.project);
    lines.push_str(&format!("\n📦 总览:\n"));
    lines.push_str(&format!("  节点: {}\n", total_nodes));
    lines.push_str(&format!("  边: {}\n", total_edges));

    lines.push_str(&format!("\n📂 节点类型分布:\n"));
    for (label, count) in &node_types {
        let cn = NodeLabel::from_str(label)
            .map(|l| l.cn_name())
            .unwrap_or(label);
        lines.push_str(&format!("  {}: {}\n", cn, count));
    }

    if !top_chars.is_empty() {
        lines.push_str(&format!("\n🏆 角色出场排行 Top5:\n"));
        for (name, apps) in &top_chars {
            lines.push_str(&format!("  {}: {} 次出场\n", name, apps));
        }
    }

    // 最新索引信息
    if let Ok(Some(trace)) = store.get_latest_trace(&params.project) {
        lines.push_str(&format!(
            "\n🕐 最后索引: {} ({}ms, {})\n",
            trace.started_at.get(..19).unwrap_or("--"),
            trace.duration_ms,
            trace.mode,
        ));
    }

    ToolResult::text(lines)
}

/// 查询节点关联关系网
fn handle_query_connections(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: QueryConnectionsArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };

    let qn = format!("{}.{}", params.project, params.name);
    let node = match store.find_node_by_qn(&params.project, &qn) {
        Ok(Some(n)) => n,
        Ok(None) => return ToolResult::error(format!("未找到节点: {}", params.name)),
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    let mut lines = format!("🔗 \"{}\" 的关系网:\n\n", node.name);

    let edges = match store.find_edges_for_node(node.id) {
        Ok(e) => e,
        Err(_) => vec![],
    };

    if edges.is_empty() {
        lines.push_str("  （无关联关系）\n");
        return ToolResult::text(lines);
    }

    let mut out_count = 0;
    let mut in_count = 0;
    lines.push_str("  📤 发出的关系:\n");
    for edge in &edges {
        if edge.source_id == node.id {
            if let Ok(Some(other)) = store.find_node_by_id(edge.target_id) {
                let cn = NodeLabel::from_str(other.label.as_str())
                    .map(|l| l.cn_name())
                    .unwrap_or("节点");
                lines.push_str(&format!(
                    "    → {} [{}] ({})\n",
                    other.name,
                    cn,
                    edge.edge_type.as_str()
                ));
                out_count += 1;
            }
        }
    }
    if out_count == 0 {
        lines.push_str("    （无）\n");
    }

    lines.push_str("  📥 被关联:\n");
    for edge in &edges {
        if edge.target_id == node.id {
            if let Ok(Some(other)) = store.find_node_by_id(edge.source_id) {
                let cn = NodeLabel::from_str(other.label.as_str())
                    .map(|l| l.cn_name())
                    .unwrap_or("节点");
                lines.push_str(&format!(
                    "    ← {} [{}] ({})\n",
                    other.name,
                    cn,
                    edge.edge_type.as_str()
                ));
                in_count += 1;
            }
        }
    }
    if in_count == 0 {
        lines.push_str("    （无）\n");
    }

    lines.push_str(&format!("\n共 {} 条关系", edges.len()));
    ToolResult::text(lines)
}

/// 列出待收回的伏笔
fn handle_list_unresolved_foreshadows(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: ListForeshadowsArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let mut lines = format!("⏳ 待收回的伏笔（项目: {}）:\n", params.project);

    // 查找 foreshadow_status = 'pending' 的节点
    match store.conn.prepare(
        "SELECT id, name, properties FROM nodes \
         WHERE project = ?1 AND label = 'Note' \
         AND json_extract(properties, '$.foreshadow_status') = 'pending' \
         ORDER BY id",
    ) {
        Ok(mut stmt) => {
            if let Ok(rows) = stmt.query_map(rusqlite::params![params.project], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                let results: Vec<_> = rows.flatten().collect();
                if results.is_empty() {
                    return ToolResult::text(
                        "🎉 没有待收回的伏笔，所有伏笔都已经回收了！".to_string(),
                    );
                }
                for (id, name, props_str) in &results {
                    let desc = if let Ok(v) = serde_json::from_str::<serde_json::Value>(props_str) {
                        v.get("description")
                            .and_then(|d| d.as_str())
                            .unwrap_or("")
                            .to_string()
                    } else {
                        String::new()
                    };
                    lines.push_str(&format!("  ⏳ {} → {} (ID: {})\n", name, desc, id));
                }
            }
        }
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    }

    ToolResult::text(lines)
}

// ═══════════════════════════════════════════════════════════════════
// 新增 6 个工具的处理函数
// ═══════════════════════════════════════════════════════════════════

/// 获取故事全景概览
fn handle_get_story_overview(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: StoryOverviewArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let overview = match store.get_story_overview(&params.project) {
        Ok(o) => o,
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    let mut lines = format!("📊 故事全景 — {}\n\n", params.project);
    lines.push_str(&format!(
        "📦 总览: {} 节点, {} 条边\n",
        overview.total_nodes, overview.total_edges
    ));
    lines.push_str(&format!(
        "📖 章节: {} | 🎬 场景: {} | 📍 地点: {}\n\n",
        overview.chapter_count, overview.scene_count, overview.location_count
    ));

    lines.push_str("📂 节点类型分布:\n");
    for nc in &overview.node_type_counts {
        lines.push_str(&format!("  {}: {}\n", nc.cn_name, nc.count));
    }

    lines.push_str("\n🔗 边类型分布:\n");
    for ec in &overview.edge_type_counts {
        if ec.count > 0 {
            lines.push_str(&format!("  {}: {}\n", ec.cn_name, ec.count));
        }
    }

    if overview.pending_foreshadows > 0 || overview.resolved_foreshadows > 0 {
        lines.push_str(&format!(
            "\n🎯 伏笔状态: ⏳{} 待收回 / ✅{} 已收回\n",
            overview.pending_foreshadows, overview.resolved_foreshadows
        ));
    }

    if !overview.top_characters.is_empty() {
        lines.push_str("\n🏆 角色出场排行:\n");
        for c in &overview.top_characters {
            lines.push_str(&format!("  {}: {} 次\n", c.name, c.appearances));
        }
    }

    if !overview.active_plotlines.is_empty() {
        lines.push_str("\n📜 故事线:\n");
        for pl in &overview.active_plotlines {
            lines.push_str(&format!("  📌 {}\n", pl));
        }
    }

    // 最近索引信息
    if let Ok(Some(trace)) = store.get_latest_trace(&params.project) {
        lines.push_str(&format!(
            "\n🕐 最后索引: {} ({}ms, {})\n",
            trace.started_at.get(..19).unwrap_or("--"),
            trace.duration_ms,
            trace.mode,
        ));
    }

    ToolResult::text(lines)
}

/// 获取写作上下文
fn handle_get_writing_context(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: WritingContextArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let ctx = match store.get_writing_context(&params.project, &params.chapter_name) {
        Ok(c) => c,
        Err(e) => return ToolResult::error(format!("{}", e)),
    };

    let mut lines = format!("📖 写作上下文 — {}\n\n", ctx.chapter_name);
    lines.push_str(&format!("({})\n\n", ctx.recent_changes));

    if !ctx.characters.is_empty() {
        lines.push_str(&format!("🎭 出场角色 ({} 个):\n", ctx.characters.len()));
        for c in &ctx.characters {
            lines.push_str(&format!("  - {}", c.name));
            if !c.aliases.is_empty() {
                lines.push_str(&format!("（{}）", c.aliases));
            }
            lines.push_str("\n");
            if !c.identity.is_empty() {
                lines.push_str(&format!("    身份: {}\n", c.identity));
            }
            if !c.personality.is_empty() {
                lines.push_str(&format!("    性格: {}\n", c.personality));
            }
            if !c.motivation.is_empty() {
                lines.push_str(&format!("    动机: {}\n", c.motivation));
            }
        }
        lines.push_str("\n");
    }

    if !ctx.locations.is_empty() {
        lines.push_str(&format!("📍 地点 ({} 个):\n", ctx.locations.len()));
        for loc in &ctx.locations {
            lines.push_str(&format!("  📍 {}\n", loc));
        }
        lines.push_str("\n");
    }

    if !ctx.active_foreshadows.is_empty() {
        lines.push_str(&format!(
            "⏳ 待回收伏笔 ({} 个):\n",
            ctx.active_foreshadows.len()
        ));
        for fw in &ctx.active_foreshadows {
            lines.push_str(&format!("  ⏳ {}", fw.name));
            if !fw.description.is_empty() {
                lines.push_str(&format!(" → {}", fw.description));
            }
            lines.push_str("\n");
        }
        lines.push_str("\n");
    }

    if !ctx.conflicts.is_empty() {
        lines.push_str(&format!("⚡ 冲突/笔记 ({} 个):\n", ctx.conflicts.len()));
        for c in &ctx.conflicts {
            lines.push_str(&format!("  ⚡ {}\n", c));
        }
        lines.push_str("\n");
    }

    if !ctx.connected_plotlines.is_empty() {
        lines.push_str(&format!(
            "📜 关联故事线 ({} 条):\n",
            ctx.connected_plotlines.len()
        ));
        for pl in &ctx.connected_plotlines {
            lines.push_str(&format!("  📌 {}\n", pl));
        }
    }

    ToolResult::text(lines)
}

/// 检测变更
fn handle_detect_changes(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: DetectChangesArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let since = params.since.as_deref().unwrap_or("HEAD~1");
    let changes = match store.get_recent_changes(&params.project, since) {
        Ok(c) => c,
        Err(e) => return ToolResult::error(format!("查询变更失败: {}", e)),
    };

    if changes.is_empty() {
        return ToolResult::text(format!("📋 自 {} 以来无变更（或不是 git 仓库）", since));
    }

    let mut lines = format!("📋 变更检测 (自 {}):\n\n", since);
    let mut adds = 0;
    let mut mods = 0;
    let mut dels = 0;

    for change in &changes {
        let status = change["status"].as_str().unwrap_or("");
        let file_path = change["file_path"].as_str().unwrap_or("");
        match status {
            "A" => {
                adds += 1;
                lines.push_str(&format!("  🟢 新增: {}\n", file_path));
            }
            "M" => {
                mods += 1;
                lines.push_str(&format!("  🟡 修改: {}\n", file_path));
            }
            "D" => {
                dels += 1;
                lines.push_str(&format!("  🔴 删除: {}\n", file_path));
            }
            _ => {
                lines.push_str(&format!("  ⚪ {}: {}\n", status, file_path));
            }
        }
    }

    lines.push_str(&format!(
        "\n总计: {} 新增, {} 修改, {} 删除",
        adds, mods, dels
    ));
    ToolResult::text(lines)
}

/// 追踪情节线（BFS 沿 FORESHADOWS/LEADS_TO 边遍历）
fn handle_trace_plotline(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: TracePlotlineArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let qn = format!("{}.{}", params.project, params.start_name);
    let start = match store.find_node_by_qn(&params.project, &qn) {
        Ok(Some(n)) => n,
        Ok(None) => return ToolResult::error(format!("未找到节点: {}", params.start_name)),
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    let depth = params.depth.unwrap_or(3);
    let direction = params.direction.as_deref().unwrap_or("both");

    // BFS 遍历
    use std::collections::{HashSet, VecDeque};
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    let mut path: Vec<(String, String, String, usize)> = Vec::new();

    visited.insert(start.id);
    queue.push_back((start.id, 0usize, String::new()));

    while let Some((node_id, level, incoming_edge)) = queue.pop_front() {
        if level > depth {
            continue;
        }

        if level > 0 {
            if let Ok(Some(node)) = store.find_node_by_id(node_id) {
                let cn = crate::models::NodeLabel::from_str(node.label.as_str())
                    .map(|l| l.cn_name())
                    .unwrap_or("未知");
                path.push((node.name, cn.to_string(), incoming_edge, level));
            }
        }

        if level >= depth {
            continue;
        }

        if let Ok(edges) = store.find_edges_for_node(node_id) {
            for edge in &edges {
                if edge.edge_type != crate::models::EdgeType::Foreshadows
                    && edge.edge_type != crate::models::EdgeType::LeadsTo
                {
                    continue;
                }

                let next_id = if edge.source_id == node_id {
                    if direction == "inbound" {
                        continue;
                    }
                    edge.target_id
                } else {
                    if direction == "outbound" {
                        continue;
                    }
                    edge.source_id
                };

                if visited.insert(next_id) {
                    queue.push_back((next_id, level + 1, edge.edge_type.as_str().to_string()));
                }
            }
        }
    }

    if path.is_empty() {
        let cn = crate::models::NodeLabel::from_str(start.label.as_str())
            .map(|l| l.cn_name())
            .unwrap_or("未知");
        ToolResult::text(format!(
            "🔗 \"{}\" [{}] 未发现 FORESHADOWS/LEADS_TO 关联",
            params.start_name, cn
        ))
    } else {
        let mut lines = format!(
            "🔗 情节线追踪 — \"{}\" (深度 {}):\n\n",
            params.start_name, depth
        );
        let scn = crate::models::NodeLabel::from_str(start.label.as_str())
            .map(|l| l.cn_name())
            .unwrap_or("未知");
        lines.push_str(&format!("  🎯 {} [{}]\n", start.name, scn));
        for (name, label, edge_type, lvl) in &path {
            let indent = "  ".repeat(*lvl);
            lines.push_str(&format!(
                "  {}--[{}]--> {} [{}] (深度 {})\n",
                indent, edge_type, name, label, lvl
            ));
        }
        ToolResult::text(lines)
    }
}

/// 灵活查询知识图谱
fn handle_query_novel(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: QueryNovelArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    let limit = params.limit.unwrap_or(50).min(200);

    // 如果有 edge_type 参数 → 做关联查询
    if let Some(et_str) = params.edge_type.as_deref() {
        let edge_type = match crate::models::EdgeType::from_str(et_str) {
            Some(t) => t,
            None => return ToolResult::error(format!("未知边类型: {}", et_str)),
        };
        let edge_dir = params.edge_direction.as_deref().unwrap_or("outbound");

        let source_label = params
            .label
            .as_ref()
            .and_then(|l| crate::models::NodeLabel::from_str(l));
        let name_filter = params.name_pattern.as_deref();

        let mut results = Vec::new();
        if let Ok(edges) = store.find_edges_by_type(&params.project, edge_type.clone()) {
            for edge in &edges {
                if results.len() >= limit {
                    break;
                }
                let (from_id, to_id) = match edge_dir {
                    "inbound" => (edge.target_id, edge.source_id),
                    _ => (edge.source_id, edge.target_id),
                };
                if let (Ok(Some(from)), Ok(Some(to))) =
                    (store.find_node_by_id(from_id), store.find_node_by_id(to_id))
                {
                    if let Some(sl) = &source_label {
                        if from.label != *sl {
                            continue;
                        }
                    }
                    if let Some(np) = name_filter {
                        if !from.name.contains(np) {
                            continue;
                        }
                    }
                    let from_cn = crate::models::NodeLabel::from_str(from.label.as_str())
                        .map(|l| l.cn_name())
                        .unwrap_or("未知");
                    let to_cn = crate::models::NodeLabel::from_str(to.label.as_str())
                        .map(|l| l.cn_name())
                        .unwrap_or("未知");
                    results.push(format!(
                        "  {} [{}] --[{}]--> {} [{}]",
                        from.name,
                        from_cn,
                        edge_type.as_str(),
                        to.name,
                        to_cn
                    ));
                }
            }
        }

        if results.is_empty() {
            return ToolResult::text("未找到匹配的关联关系".to_string());
        }
        let mut lines = format!("🔗 查询结果 ({} 条):\n", results.len());
        for r in &results {
            lines.push_str(&format!("{}\n", r));
        }
        return ToolResult::text(lines);
    }

    // 无 edge_type → 直接查节点
    let nodes_result = if let Some(label_str) = params.label.as_deref() {
        match crate::models::NodeLabel::from_str(label_str) {
            Some(label) => store.find_nodes_by_label(&params.project, label),
            None => return ToolResult::error(format!("未知标签: {}", label_str)),
        }
    } else if params.name_pattern.is_some() {
        store.find_nodes_by_name(
            &params.project,
            params.name_pattern.as_deref().unwrap_or(""),
        )
    } else {
        // 默认：列出所有标签类型的节点
        let mut all = Vec::new();
        let labels = [
            crate::models::NodeLabel::Character,
            crate::models::NodeLabel::Location,
            crate::models::NodeLabel::Scene,
            crate::models::NodeLabel::Chapter,
            crate::models::NodeLabel::Plotline,
            crate::models::NodeLabel::Timeline,
            crate::models::NodeLabel::Item,
            crate::models::NodeLabel::Note,
        ];
        for label in &labels {
            if let Ok(nodes) = store.find_nodes_by_label(&params.project, label.clone()) {
                all.extend(nodes);
            }
        }
        Ok(all)
    };

    let mut nodes = match nodes_result {
        Ok(n) => n,
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    };

    // 属性过滤
    if let Some(pq) = params.property_query.as_ref() {
        if let Some(obj) = pq.as_object() {
            nodes.retain(|n| {
                for (k, v) in obj {
                    let nv = n.properties.get_str(k).unwrap_or("");
                    let target = v.as_str().unwrap_or("");
                    if nv != target {
                        return false;
                    }
                }
                true
            });
        }
    }

    // 名字二次过滤
    if params.label.is_none() {
        if let Some(np) = params.name_pattern.as_deref() {
            let lower = np.to_lowercase();
            nodes.retain(|n| n.name.to_lowercase().contains(&lower));
        }
    }

    nodes.truncate(limit);

    if nodes.is_empty() {
        return ToolResult::text("未找到匹配的节点".to_string());
    }

    let mut lines = format!("🔍 查询结果 — 找到 {} 个节点:\n\n", nodes.len());
    for n in &nodes {
        let cn = crate::models::NodeLabel::from_str(n.label.as_str())
            .map(|l| l.cn_name())
            .unwrap_or("未知");
        lines.push_str(&format!("  [{}] {} (ID: {})\n", cn, n.name, n.id));

        if let Some(pq) = params.property_query.as_ref() {
            if let Some(obj) = pq.as_object() {
                for (k, _) in obj {
                    if let Some(v) = n.properties.get_str(k) {
                        lines.push_str(&format!("    {}: {}\n", k, v));
                    }
                }
            }
        }
    }

    ToolResult::text(lines)
}

/// 管理配置
fn handle_manage_config(store: &Store, args: serde_json::Value) -> ToolResult {
    let params: ManageConfigArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("参数解析失败: {}", e)),
    };
    if let Err(e) = ensure_project(store, &params.project) {
        return e;
    }

    match params.action.as_str() {
        "get" => {
            let key = match params.key {
                Some(k) => k,
                None => return ToolResult::error("get 操作需要 key 参数".to_string()),
            };
            match store.get_config(&params.project, &key) {
                Ok(Some(v)) => ToolResult::text(format!("{} = {}", key, v)),
                Ok(None) => ToolResult::text(format!("配置 {} 未设置", key)),
                Err(e) => ToolResult::error(format!("查询失败: {}", e)),
            }
        }
        "set" => {
            let key = match params.key {
                Some(k) => k,
                None => return ToolResult::error("set 操作需要 key 参数".to_string()),
            };
            let value = match params.value {
                Some(v) => v,
                None => return ToolResult::error("set 操作需要 value 参数".to_string()),
            };
            match store.set_config(&params.project, &key, &value) {
                Ok(_) => ToolResult::text(format!("✅ 配置已设置: {} = {}", key, value)),
                Err(e) => ToolResult::error(format!("设置失败: {}", e)),
            }
        }
        "list" => match store.list_configs(&params.project) {
            Ok(configs) => {
                if configs.is_empty() {
                    ToolResult::text("暂无配置项".to_string())
                } else {
                    let mut lines = format!("📋 配置列表 (项目: {}):\n", params.project);
                    for c in &configs {
                        let ts = c.updated_at.as_str().get(..19).unwrap_or("--");
                        lines.push_str(&format!("  {} = {} (更新于 {})\n", c.key, c.value, ts));
                    }
                    ToolResult::text(lines)
                }
            }
            Err(e) => ToolResult::error(format!("查询失败: {}", e)),
        },
        "delete" => {
            let key = match params.key {
                Some(k) => k,
                None => return ToolResult::error("delete 操作需要 key 参数".to_string()),
            };
            match store.delete_config(&params.project, &key) {
                Ok(true) => ToolResult::text(format!("✅ 配置已删除: {}", key)),
                Ok(false) => ToolResult::text(format!("配置 {} 不存在", key)),
                Err(e) => ToolResult::error(format!("删除失败: {}", e)),
            }
        }
        _ => ToolResult::error(format!(
            "未知操作: {}（可用: get/set/list/delete）",
            params.action
        )),
    }
}
