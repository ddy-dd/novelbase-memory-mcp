//! MCP 工具定义和分发
//!
//! # 学习重点
//! - 函数指针风格的 trait 设计
//! - serde_json::Value 的动态操作
//! - match 代替 if-else 链实现分发

use super::protocol::ToolResult;
use crate::models::{Edge, EdgeType, Node, NodeLabel};
use crate::store::Store;
use serde_json::json;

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

// ============================================================
// 工具分发与处理
// ============================================================

/// 调用某个工具，返回 JSON 格式的结果
///
/// 💡 参数 args 已经是解析好的 JSON Value
///    用 serde_json::from_value 可以进一步反序列化成具体类型
pub fn dispatch_tool(store: &Store, tool_name: &str, args: serde_json::Value) -> ToolResult {
    match tool_name {
        "add_character" => handle_add_character(store, args),
        "list_characters" => handle_list_characters(store, args),
        "add_relationship" => handle_add_relationship(store, args),
        "search_graph" => handle_search_graph(store, args),
        "get_node_info" => handle_get_node_info(store, args),
        "search_nodes" => handle_search_nodes(store, args),
        "get_chapter_characters" => handle_get_chapter_characters(store, args),
        "get_character_appearances" => handle_get_character_appearances(store, args),
        "get_project_stats" => handle_get_project_stats(store, args),
        "query_connections" => handle_query_connections(store, args),
        "list_unresolved_foreshadows" => handle_list_unresolved_foreshadows(store, args),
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
    store.ensure_project(name).map_err(|e| ToolResult::error(format!("创建项目失败: {}", e)))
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
        format!("关系已添加 (ID: {}) — {} --[{}]--> {}", id, params.character_a, params.relationship_type.to_uppercase(), params.character_b)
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
            let other_id = if edge.source_id == node.id { edge.target_id } else { edge.source_id };
            let direction = if edge.source_id == node.id { "→" } else { "←" };
            if let Ok(Some(other)) = store.find_node_by_id(other_id) {
                lines.push_str(&format!("  {} {} [{}] {}\n", node.name, direction, edge.edge_type.as_str(), other.name));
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
    let (sql, param_values): (String, Vec<Box<dyn rusqlite::types::ToSql>>) = if let Some(ref label) = params.label {
        if NodeLabel::from_str(label).is_none() {
            return ToolResult::error(format!("未知标签: {}，可用: character/location/scene/chapter/plotline/timeline/item/note", label));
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
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            });

            match rows {
                Ok(rows) => {
                    let results: Vec<_> = rows.flatten().collect();
                    if results.is_empty() {
                        ToolResult::text(format!("未找到匹配「{}」的节点", params.query))
                    } else {
                        let mut lines = format!("🔍 搜索「{}」: 找到 {} 个节点\n", params.query, results.len());
                        for (id, name, label) in &results {
                            let cn = NodeLabel::from_str(label).map(|l| l.cn_name()).unwrap_or(label);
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
         GROUP BY n.id ORDER BY apps DESC LIMIT 5"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![params.project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        }) {
            for row in rows.flatten() { top_chars.push(row); }
        }
    }

    let mut lines = format!("📊 项目统计: {}\n", params.project);
    lines.push_str(&format!("\n📦 总览:\n"));
    lines.push_str(&format!("  节点: {}\n", total_nodes));
    lines.push_str(&format!("  边: {}\n", total_edges));

    lines.push_str(&format!("\n📂 节点类型分布:\n"));
    for (label, count) in &node_types {
        let cn = NodeLabel::from_str(label).map(|l| l.cn_name()).unwrap_or(label);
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
        lines.push_str(&format!("\n🕐 最后索引: {} ({}ms, {})\n",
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
                let cn = NodeLabel::from_str(other.label.as_str()).map(|l| l.cn_name()).unwrap_or("节点");
                lines.push_str(&format!("    → {} [{}] ({})\n", other.name, cn, edge.edge_type.as_str()));
                out_count += 1;
            }
        }
    }
    if out_count == 0 { lines.push_str("    （无）\n"); }

    lines.push_str("  📥 被关联:\n");
    for edge in &edges {
        if edge.target_id == node.id {
            if let Ok(Some(other)) = store.find_node_by_id(edge.source_id) {
                let cn = NodeLabel::from_str(other.label.as_str()).map(|l| l.cn_name()).unwrap_or("节点");
                lines.push_str(&format!("    ← {} [{}] ({})\n", other.name, cn, edge.edge_type.as_str()));
                in_count += 1;
            }
        }
    }
    if in_count == 0 { lines.push_str("    （无）\n"); }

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
         ORDER BY id"
    ) {
        Ok(mut stmt) => {
            if let Ok(rows) = stmt.query_map(rusqlite::params![params.project], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            }) {
                let results: Vec<_> = rows.flatten().collect();
                if results.is_empty() {
                    return ToolResult::text("🎉 没有待收回的伏笔，所有伏笔都已经回收了！".to_string());
                }
                for (id, name, props_str) in &results {
                    let desc = if let Ok(v) = serde_json::from_str::<serde_json::Value>(props_str) {
                        v.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string()
                    } else { String::new() };
                    lines.push_str(&format!("  ⏳ {} → {} (ID: {})\n", name, desc, id));
                }
                lines.push_str(&format!("\n共 {} 个待收回伏笔", results.len()));

                // 同时也查一下已收回的
                if let Ok(mut stmt2) = store.conn.prepare(
                    "SELECT COUNT(*) FROM nodes WHERE project = ?1 AND label = 'Note' \
                     AND json_extract(properties, '$.foreshadow_status') = 'resolved'"
                ) {
                    if let Ok(resolved) = stmt2.query_row(rusqlite::params![params.project], |r| r.get::<_, i64>(0)) {
                        lines.push_str(&format!("\n✅ 已收回: {} 个", resolved));
                    }
                }
            }
        }
        Err(e) => return ToolResult::error(format!("查询失败: {}", e)),
    }

    ToolResult::text(lines)
}
