//! Web UI — 深色主题 D3.js 力导向图可视化
//!
//! 对齐 codebase-memory-mcp 的视觉风格：
//! - 深空色背景 (#06090f)
//! - 青绿强调色 (#1DA27E)
//! - 毛玻璃侧边栏 + 详情面板
//! - 节点按连接数分大小，按类型分颜色
//! - 边按类型分颜色 + 箭头

use crate::store::Store;
use crate::vector::SemanticSearch;
use axum::{
    extract::Query,
    response::Html,
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Serialize)]
struct GraphNode {
    id: i64,
    name: String,
    label: String,
    group: String,
    props: serde_json::Value,
    status: String,
}
#[derive(Serialize)]
struct GraphLink {
    source: i64,
    target: i64,
    edge_type: String,
}
#[derive(Serialize)]
struct GraphData {
    nodes: Vec<GraphNode>,
    links: Vec<GraphLink>,
}
#[derive(serde::Deserialize)]
struct ProjectParam {
    project: Option<String>,
}

// 图查询参数
#[derive(serde::Deserialize)]
struct QueryParam {
    project: Option<String>,
    q: Option<String>,      // 搜索角色名
    to: Option<String>,     // 搜索关联到谁
    r#type: Option<String>, // 关系类型过滤
}

// 查询结果：匹配的节点 + 它们的连接
#[derive(Serialize)]
struct QueryResult {
    nodes: Vec<GraphNode>,
    links: Vec<GraphLink>,
    summary: String,
}

// 图查询请求体（POST /api/graph-query）
#[derive(serde::Deserialize)]
struct GraphQueryRequest {
    project: Option<String>,
    /// 查询模式: "find" 搜节点 | "connections" 关联 | "shared" 同场 | "appears_in" 出场
    mode: String,
    /// 搜索的节点标签（find 模式用）
    labels: Option<Vec<String>>,
    /// 搜索关键词（find 模式用）
    name: Option<String>,
    /// 目标节点名（connections/shared/appears_in 模式用）
    node_name: Option<String>,
    /// 最大返回数
    limit: Option<usize>,
}

// 图查询响应
#[derive(Serialize)]
struct GraphQueryResponse {
    nodes: Vec<GraphNode>,
    edges: Vec<GraphLink>,
    summary: String,
    mode: String,
}

/// 节点标签 → 前端分组（对应前端的 COLORS 映射）
fn label_to_group(label: &str) -> String {
    match label {
        "Character" => "character".to_string(),
        "Location" => "location".to_string(),
        "File" | "Chapter" => "file".to_string(),
        "Scene" | "Timeline" | "PlotLine" => "scene".to_string(),
        "Item" => "item".to_string(),
        "Note" => "note".to_string(),
        _ => "other".to_string(),
    }
}

// 时间线参数
#[derive(serde::Deserialize)]
struct TimelineParam {
    project: Option<String>,
}

// 时间线事件
#[derive(Serialize)]
struct TimelineEvent {
    id: i64,
    title: String,
    label: String,
    chars: Vec<String>,
    rel_count: i64,
}

// ============================================================
// 统计数据类型
// ============================================================
#[derive(Serialize)]
struct StatsResponse {
    summary: SummaryStats,
    character_appearances: Vec<CharAppearance>,
    chapter_stats: Vec<ChapterStat>,
}

#[derive(Serialize)]
struct SummaryStats {
    total_nodes: i64,
    total_edges: i64,
    node_types: Vec<TypeCount>,
    edge_types: Vec<TypeCount>,
}

#[derive(Serialize)]
struct TypeCount {
    name: String,
    count: i64,
}

#[derive(Serialize)]
struct CharAppearance {
    id: i64,
    name: String,
    appearances: i64,
    connections: i64,
}

#[derive(Serialize)]
struct ChapterStat {
    id: i64,
    name: String,
    edge_count: i64,
    character_count: i64,
}

pub struct UIServer {
    db_path: String,
    semantic: Arc<SemanticSearch>,
}

impl UIServer {
    pub fn new(db_path: &str, semantic: Arc<SemanticSearch>) -> Self {
        Self {
            db_path: db_path.to_string(),
            semantic,
        }
    }

    pub async fn run(&self, port: u16) -> anyhow::Result<()> {
        let db_path = Arc::new(self.db_path.clone());
        let semantic = self.semantic.clone();
        let app = Router::new()
            .route("/", get(index_html))
            .route(
                "/api/graph",
                get({
                    let p = db_path.clone();
                    move |q| graph_handler(q, p.clone())
                }),
            )
            .route(
                "/api/projects",
                get({
                    let p = db_path.clone();
                    move || projects_handler(p.clone())
                }),
            )
            .route(
                "/api/stats",
                get({
                    let p = db_path.clone();
                    move |q| stats_handler(q, p.clone())
                }),
            )
            .route(
                "/api/traces",
                get({
                    let p = db_path.clone();
                    move |q| traces_handler(q, p.clone())
                }),
            )
            .route(
                "/api/query",
                get({
                    let p = db_path.clone();
                    move |q| query_handler(q, p.clone())
                }),
            )
            .route(
                "/api/graph-query",
                post({
                    let p = db_path.clone();
                    let s = semantic.clone();
                    move |params: Json<GraphQueryRequest>| async move {
                        graph_query_handler(params.0, p.clone(), s.clone()).await
                    }
                }),
            )
            .route(
                "/api/timeline",
                get({
                    let p = db_path.clone();
                    move |q| timeline_handler(q, p.clone())
                }),
            );
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        println!("🌐 打开浏览器: http://localhost:{}/", port);
        println!("   按 Ctrl+C 停止");
        let listener = tokio::net::TcpListener::bind(addr).await?;
        axum::serve(listener, app).await?;
        Ok(())
    }
}

async fn graph_handler(
    Query(params): Query<ProjectParam>,
    db_path: Arc<String>,
) -> Json<GraphData> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => {
            return Json(GraphData {
                nodes: vec![],
                links: vec![],
            })
        }
    };

    // 先查所有边，统计每个角色的出场次数
    let mut char_apps: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
    if let Ok(edges) = store.find_all_edges(project) {
        for e in &edges {
            if e.edge_type.as_str() == "APPEARS_IN" {
                *char_apps.entry(e.source_id).or_insert(0) += 1;
            }
        }
    }
    let max_apps = char_apps.values().copied().max().unwrap_or(0).max(1) as f64;

    let labels = [
        crate::models::NodeLabel::Character,
        crate::models::NodeLabel::Location,
        crate::models::NodeLabel::File,
        crate::models::NodeLabel::Scene,
        crate::models::NodeLabel::Item,
        crate::models::NodeLabel::Note,
    ];
    let mut nodes = Vec::new();
    for label in labels {
        if let Ok(ns) = store.find_nodes_by_label(project, label) {
            for n in ns {
                let group = match n.label {
                    crate::models::NodeLabel::Character => "character",
                    crate::models::NodeLabel::Location => "location",
                    crate::models::NodeLabel::File => "file",
                    crate::models::NodeLabel::Scene => "scene",
                    crate::models::NodeLabel::Item => "item",
                    _ => "note",
                };
                // 计算角色活跃度：出场次数 / 最高出场次数
                // protagonist: >50%  → 主角
                // supporting: 20-50% → 配角
                // extra: 1-19%       → 龙套
                // unknown: 0次       → 未出场
                let status = if n.label == crate::models::NodeLabel::Character {
                    let apps = char_apps.get(&n.id).copied().unwrap_or(0) as f64;
                    let ratio = apps / max_apps;
                    if apps == 0.0 {
                        "unknown".to_string()
                    } else if ratio > 0.5 {
                        "protagonist".to_string()
                    } else if ratio > 0.2 {
                        "supporting".to_string()
                    } else {
                        "extra".to_string()
                    }
                } else {
                    String::new()
                };
                nodes.push(GraphNode {
                    id: n.id,
                    name: n.name,
                    label: n.label.as_str().to_string(),
                    group: group.to_string(),
                    props: n.properties.inner,
                    status,
                });
            }
        }
    }
    let mut links = Vec::new();
    if let Ok(edges) = store.find_all_edges(project) {
        for e in edges {
            links.push(GraphLink {
                source: e.source_id,
                target: e.target_id,
                edge_type: e.edge_type.as_str().to_string(),
            });
        }
    }
    Json(GraphData { nodes, links })
}

async fn projects_handler(db_path: Arc<String>) -> Json<Vec<String>> {
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => return Json(vec![]),
    };
    Json(store.list_projects().unwrap_or_default())
}

/// 统计 API：计算项目中的各类统计数据
async fn stats_handler(
    Query(params): Query<ProjectParam>,
    db_path: Arc<String>,
) -> Json<StatsResponse> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => {
            return Json(StatsResponse {
                summary: SummaryStats {
                    total_nodes: 0,
                    total_edges: 0,
                    node_types: vec![],
                    edge_types: vec![],
                },
                character_appearances: vec![],
                chapter_stats: vec![],
            })
        }
    };

    // 汇总：节点/边总数
    let total_nodes = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM nodes WHERE project = ?1",
            rusqlite::params![project],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0);
    let total_edges = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM edges WHERE project = ?1",
            rusqlite::params![project],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0);

    // 节点类型分布
    let mut node_types = Vec::new();
    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT label, COUNT(*) as cnt FROM nodes WHERE project = ?1 GROUP BY label ORDER BY cnt DESC"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok(TypeCount { name: r.get::<_, String>(0)?, count: r.get::<_, i64>(1)? })
        }) {
            for row in rows.flatten() { node_types.push(row); }
        }
    }

    // 边类型分布
    let mut edge_types = Vec::new();
    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT type, COUNT(*) as cnt FROM edges WHERE project = ?1 GROUP BY type ORDER BY cnt DESC"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok(TypeCount { name: r.get::<_, String>(0)?, count: r.get::<_, i64>(1)? })
        }) {
            for row in rows.flatten() { edge_types.push(row); }
        }
    }

    // 角色出场次数排行
    let mut character_appearances = Vec::new();
    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT n.id, n.name,
                COALESCE((SELECT COUNT(*) FROM edges e WHERE e.source_id = n.id AND e.type = 'APPEARS_IN'), 0) as apps,
                COALESCE((SELECT COUNT(*) FROM edges e WHERE e.source_id = n.id OR e.target_id = n.id), 0) as conns
         FROM nodes n
         WHERE n.project = ?1 AND n.label = 'Character'
         ORDER BY apps DESC, conns DESC
         LIMIT 30"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok(CharAppearance {
                id: r.get::<_, i64>(0)?, name: r.get::<_, String>(1)?,
                appearances: r.get::<_, i64>(2)?, connections: r.get::<_, i64>(3)?,
            })
        }) {
            for row in rows.flatten() { character_appearances.push(row); }
        }
    }

    // 章节统计（每个章节的边数、角色数）
    let mut chapter_stats = Vec::new();
    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT n.id, n.name,
                COALESCE((SELECT COUNT(*) FROM edges e WHERE e.source_id = n.id), 0) +
                COALESCE((SELECT COUNT(*) FROM edges e WHERE e.target_id = n.id), 0) as edge_cnt,
                COALESCE((SELECT COUNT(DISTINCT e.source_id) FROM edges e
                          WHERE e.target_id = n.id AND e.type = 'APPEARS_IN'), 0) as char_cnt
         FROM nodes n
         WHERE n.project = ?1 AND n.label = 'Chapter'
         ORDER BY n.id",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok(ChapterStat {
                id: r.get::<_, i64>(0)?,
                name: r.get::<_, String>(1)?,
                edge_count: r.get::<_, i64>(2)?,
                character_count: r.get::<_, i64>(3)?,
            })
        }) {
            for row in rows.flatten() {
                chapter_stats.push(row);
            }
        }
    }

    Json(StatsResponse {
        summary: SummaryStats {
            total_nodes,
            total_edges,
            node_types,
            edge_types,
        },
        character_appearances,
        chapter_stats,
    })
}

/// 图查询 API：搜索节点名 + 返回关联关系
async fn query_handler(
    Query(params): Query<QueryParam>,
    db_path: Arc<String>,
) -> Json<QueryResult> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => {
            return Json(QueryResult {
                nodes: vec![],
                links: vec![],
                summary: String::new(),
            })
        }
    };

    let mut nodes: Vec<GraphNode> = Vec::new();
    let mut links: Vec<GraphLink> = Vec::new();
    let mut summary = String::new();

    if let Some(q) = params.q.as_deref() {
        let pattern = format!("%{}%", q);

        // 搜索角色名
        if let Ok(mut stmt) = store.conn.prepare(
            "SELECT id FROM nodes WHERE project = ?1 AND name LIKE ?2 COLLATE NOCASE AND label = 'Character' ORDER BY name LIMIT 10"
        ) {
            let ids: Vec<i64> = if let Ok(rows) = stmt.query_map(rusqlite::params![project, pattern], |r| r.get::<_, i64>(0)) {
                rows.flatten().collect()
            } else { vec![] };

            if ids.is_empty() {
                summary = format!("未找到角色: {}", q);
            } else {
                summary = format!("找到 {} 个匹配角色", ids.len());
                // 查这些角色的关联
                let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT n.id, n.name, n.label FROM edges e \
                     JOIN nodes n ON (CASE WHEN e.source_id IN ({0}) THEN e.target_id ELSE e.source_id END) = n.id \
                     WHERE e.project = ?1 AND (e.source_id IN ({0}) OR e.target_id IN ({0})) \
                     LIMIT 50", placeholders
                );
                if let Ok(mut stmt) = store.conn.prepare(&sql) {
                    let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(project.to_string())];
                    for id in &ids { params_vec.push(Box::new(*id)); }
                    let refs: Vec<&dyn rusqlite::types::ToSql> = params_vec.iter().map(|p| p.as_ref()).collect();
                    if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                    }) {
                        for r in rows.flatten() {
                            nodes.push(GraphNode {
                                id: r.0, name: r.1, label: r.2.clone(),
                                group: if r.2 == "Character" { "character".to_string() } else if r.2 == "Location" { "location".to_string() } else { "other".to_string() },
                                props: serde_json::Value::Object(Default::default()),
                                status: String::new(),
                            });
                        }
                    }
                }

                // 查这些节点间的边
                let sql2 = format!(
                    "SELECT e.source_id, e.target_id, e.type FROM edges e \
                     WHERE e.project = ?1 AND (e.source_id IN ({0}) OR e.target_id IN ({0})) \
                     LIMIT 100", placeholders
                );
                if let Ok(mut stmt) = store.conn.prepare(&sql2) {
                    let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(project.to_string())];
                    for id in &ids { params_vec.push(Box::new(*id)); }
                    let refs: Vec<&dyn rusqlite::types::ToSql> = params_vec.iter().map(|p| p.as_ref()).collect();
                    if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
                    }) {
                        for r in rows.flatten() {
                            links.push(GraphLink { source: r.0, target: r.1, edge_type: r.2 });
                        }
                    }
                }
            }
        }
    } else {
        summary = "请输入角色名".to_string();
    }

    Json(QueryResult {
        nodes,
        links,
        summary,
    })
}

/// 时间线 API：按章节和时间线事件排序
async fn timeline_handler(
    Query(params): Query<TimelineParam>,
    db_path: Arc<String>,
) -> Json<Vec<TimelineEvent>> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => return Json(vec![]),
    };

    let mut events = Vec::new();

    // 构建角色名索引
    let char_names: std::collections::HashMap<i64, String> = {
        let mut m = std::collections::HashMap::new();
        if let Ok(chars) = store.find_nodes_by_label(project, crate::models::NodeLabel::Character) {
            for c in chars {
                m.insert(c.id, c.name);
            }
        }
        m
    };

    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT id, name, label FROM nodes \
         WHERE project = ?1 AND label IN ('Chapter','Scene','Timeline') \
         ORDER BY id",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        }) {
            for row in rows.flatten() {
                let (id, name, label) = row;
                let mut chars = Vec::new();
                let mut rel_count = 0i64;
                if let Ok(edges) = store.find_edges_for_node(id) {
                    rel_count = edges.len() as i64;
                    for e in &edges {
                        let other_id = if e.source_id == id {
                            e.target_id
                        } else {
                            e.source_id
                        };
                        if let Some(cname) = char_names.get(&other_id) {
                            if !chars.contains(cname) {
                                chars.push(cname.clone());
                            }
                        }
                    }
                }
                events.push(TimelineEvent {
                    id,
                    title: name,
                    label,
                    chars,
                    rel_count,
                });
            }
        }
    }
    Json(events)
}

// 最新索引记录响应
#[derive(Serialize)]
struct TracesResponse {
    latest: Option<TraceInfo>,
    recent: Vec<TraceInfo>,
}

#[derive(Serialize)]
struct TraceInfo {
    id: i64,
    started_at: String,
    duration_ms: i64,
    files_scanned: i64,
    files_changed: i64,
    nodes_total: i64,
    edges_total: i64,
    mode: String,
}

/// Traces API：获取索引历史记录
async fn traces_handler(
    Query(params): Query<ProjectParam>,
    db_path: Arc<String>,
) -> Json<TracesResponse> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => {
            return Json(TracesResponse {
                latest: None,
                recent: vec![],
            })
        }
    };

    let latest = store
        .get_latest_trace(project)
        .ok()
        .flatten()
        .map(|t| TraceInfo {
            id: t.id.unwrap_or(0),
            started_at: t.started_at,
            duration_ms: t.duration_ms,
            files_scanned: t.files_scanned,
            files_changed: t.files_changed,
            nodes_total: t.nodes_total,
            edges_total: t.edges_total,
            mode: t.mode,
        });

    let recent = store
        .get_recent_traces(project, 10)
        .unwrap_or_default()
        .into_iter()
        .map(|t| TraceInfo {
            id: t.id.unwrap_or(0),
            started_at: t.started_at,
            duration_ms: t.duration_ms,
            files_scanned: t.files_scanned,
            files_changed: t.files_changed,
            nodes_total: t.nodes_total,
            edges_total: t.edges_total,
            mode: t.mode,
        })
        .collect();

    Json(TracesResponse { latest, recent })
}

/// 图查询 API（POST，支持 4 种模式）
///
/// mode  | 作用
/// ------|------
/// find | 按标签+名字搜索节点
/// connections | 输入节点名，查出它连接的所有节点和边
/// shared | 输入章节名，查出该章所有角色
/// appears_in | 输入角色名，查出它出现的所有章节
async fn graph_query_handler(
    params: GraphQueryRequest,
    db_path: Arc<String>,
    semantic: Arc<SemanticSearch>,
) -> Json<GraphQueryResponse> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) {
        Ok(s) => s,
        Err(_) => {
            return Json(GraphQueryResponse {
                nodes: vec![],
                edges: vec![],
                summary: "数据库打开失败".to_string(),
                mode: params.mode.clone(),
            })
        }
    };

    let limit = params.limit.unwrap_or(50).min(100);
    let mut nodes: Vec<GraphNode> = Vec::new();
    let mut edges: Vec<GraphLink> = Vec::new();
    let mut summary = String::new();

    match params.mode.as_str() {
        // ════════════ Mode 0: 向量语义检索（SQLite / Milvus） ════════════
        "semantic" => {
            let query = params.name.as_deref().unwrap_or("").trim().to_string();
            if query.is_empty() {
                summary = "请输入自然语言查询，例如「性格孤高、结局悲惨的女性角色」".to_string();
            } else {
                let project_owned = project.to_string();
                let query_owned = query.clone();
                let search = semantic.clone();
                let result = tokio::task::spawn_blocking(move || {
                    search.search(&project_owned, &query_owned, None, None, limit)
                })
                .await;

                match result {
                    Ok(Ok(hits)) if !hits.is_empty() => {
                        let scores: HashMap<i64, f64> =
                            hits.iter().map(|hit| (hit.node_id, hit.score)).collect();
                        let ids: Vec<i64> = hits.iter().map(|hit| hit.node_id).collect();
                        if let Ok(mut db_nodes) = store.find_nodes_by_ids(project, &ids) {
                            // SQLite 按名字排序；语义结果必须按相似度降序展示。
                            db_nodes.sort_by(|a, b| {
                                let sa = scores.get(&a.id).copied().unwrap_or(0.0);
                                let sb = scores.get(&b.id).copied().unwrap_or(0.0);
                                sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            for node in db_nodes {
                                let score = scores.get(&node.id).copied().unwrap_or(0.0);
                                nodes.push(GraphNode {
                                    id: node.id,
                                    name: node.name.clone(),
                                    label: node.label.as_str().to_string(),
                                    group: label_to_group(node.label.as_str()),
                                    props: node.properties.inner.clone(),
                                    status: format!("{:.3}", score),
                                });
                            }
                        }
                        summary = format!(
                            "语义搜索「{}」: {} 个结果（{}）",
                            query,
                            hits.len(),
                            semantic.backend_label()
                        );
                    }
                    Ok(Ok(_)) => {
                        summary = format!("没有找到与「{}」语义相近的节点", query);
                    }
                    Ok(Err(e)) => {
                        summary = format!("语义检索失败: {e:#}\n{}", semantic.troubleshooting());
                    }
                    Err(e) => {
                        summary = format!("语义检索任务失败: {e}");
                    }
                }
            }
        }
        // ════════════ Mode 1: 按标签+名字搜节点 ════════════
        "find" => {
            let default_labels = vec!["Character".to_string()];
            let labels = params.labels.as_deref().unwrap_or(&default_labels);
            let name_query = params.name.as_deref().unwrap_or("");
            let pattern = format!("%{}%", name_query);
            let label_count = labels.len();

            // 动态 SQL：label IN (?2, ?3, ...)，name LIKE ?N，LIMIT ?M
            let label_holders: Vec<String> =
                (0..label_count).map(|i| format!("?{}", i + 2)).collect();
            let name_idx = 2 + label_count;
            let limit_idx = name_idx + 1;
            let sql = format!(
                "SELECT id, name, label FROM nodes \
                 WHERE project = ?1 AND label IN ({}) AND name LIKE ?{} \
                 ORDER BY name LIMIT ?{}",
                label_holders.join(","),
                name_idx,
                limit_idx,
            );

            let mut p: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(project.to_string())];
            for l in labels {
                p.push(Box::new(l.clone()));
            }
            p.push(Box::new(pattern));
            p.push(Box::new(limit as i64));
            let refs: Vec<&dyn rusqlite::types::ToSql> = p.iter().map(|x| x.as_ref()).collect();

            if let Ok(mut stmt) = store.conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        nodes.push(GraphNode {
                            id: row.0,
                            name: row.1,
                            label: row.2.clone(),
                            group: label_to_group(&row.2),
                            props: serde_json::Value::Object(Default::default()),
                            status: String::new(),
                        });
                    }
                }
            }

            if nodes.is_empty() {
                summary = if name_query.is_empty() {
                    format!("没有 {} 类型节点", labels.join("/"))
                } else {
                    format!("未找到「{}」匹配的{}节点", name_query, labels.join("/"))
                };
            } else {
                summary = format!("找到 {} 个节点", nodes.len());
            }
        }

        // ════════════ Mode 2: 查关联 ════════════
        "connections" => {
            let node_name = params.node_name.as_deref().unwrap_or("");
            if node_name.is_empty() {
                summary = "请输入角色名".to_string();
            } else {
                let pattern = format!("%{}%", node_name);
                // 找到匹配的节点
                if let Ok(mut stmt) = store.conn.prepare(
                    "SELECT id, name, label FROM nodes \
                     WHERE project = ?1 AND name LIKE ?2 ORDER BY name LIMIT 10",
                ) {
                    if let Ok(rows) = stmt.query_map(rusqlite::params![project, pattern], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    }) {
                        for row in rows.flatten() {
                            let (id, name, label) = row;
                            nodes.push(GraphNode {
                                id,
                                name: name.clone(),
                                label: label.clone(),
                                group: label_to_group(&label),
                                props: serde_json::Value::Object(Default::default()),
                                status: String::new(),
                            });
                        }

                        if nodes.is_empty() {
                            summary = format!("未找到节点: {}", node_name);
                        } else {
                            // 找到所有匹配节点的关联边
                            let ids: Vec<i64> = nodes.iter().map(|n| n.id).collect();
                            let placeholders: Vec<String> = ids
                                .iter()
                                .enumerate()
                                .map(|(i, _)| format!("?{}", i + 2))
                                .collect();
                            let sql = format!(
                                "SELECT e.source_id, e.target_id, e.type FROM edges e \
                                 WHERE e.project = ?1 AND (e.source_id IN ({}) OR e.target_id IN ({})) \
                                 LIMIT ?{}",
                                placeholders.join(","), placeholders.join(","), ids.len() + 2,
                            );
                            let mut p: Vec<Box<dyn rusqlite::types::ToSql>> =
                                vec![Box::new(project.to_string())];
                            let mut id_map: std::collections::HashSet<i64> =
                                std::collections::HashSet::new();
                            for id in &ids {
                                p.push(Box::new(*id));
                            }
                            p.push(Box::new(limit as i64));
                            let refs: Vec<&dyn rusqlite::types::ToSql> =
                                p.iter().map(|x| x.as_ref()).collect();

                            if let Ok(mut stmt) = store.conn.prepare(&sql) {
                                if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
                                    Ok((
                                        r.get::<_, i64>(0)?,
                                        r.get::<_, i64>(1)?,
                                        r.get::<_, String>(2)?,
                                    ))
                                }) {
                                    for row in rows.flatten() {
                                        let (src, tgt, etype) = row;
                                        edges.push(GraphLink {
                                            source: src,
                                            target: tgt,
                                            edge_type: etype,
                                        });
                                        id_map.insert(src);
                                        id_map.insert(tgt);
                                    }
                                }
                            }

                            // 补充关联节点的信息
                            for eid in &id_map {
                                if !ids.contains(eid) {
                                    if let Ok(Some(n)) = store.find_node_by_id(*eid) {
                                        nodes.push(GraphNode {
                                            id: n.id,
                                            name: n.name,
                                            label: n.label.as_str().to_string(),
                                            group: label_to_group(n.label.as_str()),
                                            props: serde_json::Value::Object(Default::default()),
                                            status: String::new(),
                                        });
                                    }
                                }
                            }

                            summary = format!(
                                "「{}」关联了 {} 个节点（{} 条边）",
                                node_name,
                                id_map.len() - ids.len(),
                                edges.len()
                            );
                        }
                    }
                }
            }
        }

        // ════════════ Mode 3: 同场角色 ════════════
        "shared" => {
            let chapter_name = params.node_name.as_deref().unwrap_or("");
            if chapter_name.is_empty() {
                summary = "请输入章节名".to_string();
            } else {
                let pattern = format!("%{}%", chapter_name);
                // 找匹配的章节/场景节点
                if let Ok(mut stmt) = store.conn.prepare(
                    "SELECT id, name FROM nodes \
                     WHERE project = ?1 AND name LIKE ?2 AND label IN ('Chapter','Scene','Timeline') \
                     LIMIT 5"
                ) {
                    if let Ok(rows) = stmt.query_map(rusqlite::params![project, pattern], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    }) {
                        let chapter_ids: Vec<(i64, String)> = rows.flatten().collect();
                        if chapter_ids.is_empty() {
                            summary = format!("未找到章节: {}", chapter_name);
                        } else {
                            // 添加章节节点
                            for (id, name) in &chapter_ids {
                                nodes.push(GraphNode {
                                    id: *id, name: name.clone(), label: "Chapter".to_string(),
                                    group: "file".to_string(),
                                    props: serde_json::Value::Object(Default::default()),
                                    status: String::new(),
                                });
                            }

                            // 查这些章节里出现的角色
                            let chap_ids: Vec<i64> = chapter_ids.iter().map(|(id, _)| *id).collect();
                            let placeholders: Vec<String> = chap_ids.iter().enumerate()
                                .map(|(i, _)| format!("?{}", i + 2)).collect();
                            let sql = format!(
                                "SELECT DISTINCT e.source_id, n.name, n.label \
                                 FROM edges e JOIN nodes n ON e.source_id = n.id \
                                 WHERE e.target_id IN ({}) AND e.type = 'APPEARS_IN' \
                                   AND n.project = ?1 \
                                 LIMIT ?{}",
                                placeholders.join(","), chap_ids.len() + 2,
                            );

                            let mut p: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(project.to_string())];
                            for id in &chap_ids { p.push(Box::new(*id)); }
                            p.push(Box::new(limit as i64));
                            let refs: Vec<&dyn rusqlite::types::ToSql> = p.iter().map(|x| x.as_ref()).collect();
                            let mut char_ids: Vec<i64> = Vec::new();

                            if let Ok(mut stmt) = store.conn.prepare(&sql) {
                                if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
                                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                                }) {
                                    for row in rows.flatten() {
                                        let (cid, cname, clabel) = row;
                                        if !char_ids.contains(&cid) { char_ids.push(cid); }
                                        nodes.push(GraphNode {
                                            id: cid, name: cname, label: clabel,
                                            group: "character".to_string(),
                                            props: serde_json::Value::Object(Default::default()),
                                            status: String::new(),
                                        });
                                        for chap_id in &chap_ids {
                                            edges.push(GraphLink { source: cid, target: *chap_id, edge_type: "APPEARS_IN".to_string() });
                                        }
                                    }
                                }
                            }

                            let chapter_label = chapter_ids.iter().map(|(_, n)| n.as_str()).collect::<Vec<&str>>().join("、");
                            summary = format!("「{}」共 {} 个角色登场", chapter_label, char_ids.len());
                        }
                    }
                }
            }
        }

        // ════════════ Mode 4: 角色出场章节 ════════════
        "appears_in" => {
            let char_name = params.node_name.as_deref().unwrap_or("");
            if char_name.is_empty() {
                summary = "请输入角色名".to_string();
            } else {
                let pattern = format!("%{}%", char_name);
                if let Ok(mut stmt) = store.conn.prepare(
                    "SELECT id, name FROM nodes \
                     WHERE project = ?1 AND name LIKE ?2 AND label = 'Character' \
                     LIMIT 5",
                ) {
                    if let Ok(rows) = stmt.query_map(rusqlite::params![project, pattern], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    }) {
                        let char_ids: Vec<(i64, String)> = rows.flatten().collect();
                        if char_ids.is_empty() {
                            summary = format!("未找到角色: {}", char_name);
                        } else {
                            for (id, name) in &char_ids {
                                nodes.push(GraphNode {
                                    id: *id,
                                    name: name.clone(),
                                    label: "Character".to_string(),
                                    group: "character".to_string(),
                                    props: serde_json::Value::Object(Default::default()),
                                    status: String::new(),
                                });
                            }

                            let ids: Vec<i64> = char_ids.iter().map(|(id, _)| *id).collect();
                            let placeholders: Vec<String> = ids
                                .iter()
                                .enumerate()
                                .map(|(i, _)| format!("?{}", i + 2))
                                .collect();
                            let sql = format!(
                                "SELECT DISTINCT e.target_id, n.name, n.label \
                                 FROM edges e JOIN nodes n ON e.target_id = n.id \
                                 WHERE e.source_id IN ({}) AND e.type = 'APPEARS_IN' \
                                   AND n.project = ?1 AND n.label IN ('Chapter','Scene','Timeline') \
                                 LIMIT ?{}",
                                placeholders.join(","), ids.len() + 2,
                            );

                            let mut p: Vec<Box<dyn rusqlite::types::ToSql>> =
                                vec![Box::new(project.to_string())];
                            for id in &ids {
                                p.push(Box::new(*id));
                            }
                            p.push(Box::new(limit as i64));
                            let refs: Vec<&dyn rusqlite::types::ToSql> =
                                p.iter().map(|x| x.as_ref()).collect();

                            if let Ok(mut stmt) = store.conn.prepare(&sql) {
                                if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
                                    Ok((
                                        r.get::<_, i64>(0)?,
                                        r.get::<_, String>(1)?,
                                        r.get::<_, String>(2)?,
                                    ))
                                }) {
                                    for row in rows.flatten() {
                                        let (ch_id, ch_name, ch_label) = row;
                                        nodes.push(GraphNode {
                                            id: ch_id,
                                            name: ch_name,
                                            label: ch_label,
                                            group: "file".to_string(),
                                            props: serde_json::Value::Object(Default::default()),
                                            status: String::new(),
                                        });
                                        for src_id in &ids {
                                            edges.push(GraphLink {
                                                source: *src_id,
                                                target: ch_id,
                                                edge_type: "APPEARS_IN".to_string(),
                                            });
                                        }
                                    }
                                }
                            }

                            let char_label = char_ids
                                .iter()
                                .map(|(_, n)| n.as_str())
                                .collect::<Vec<&str>>()
                                .join("、");
                            summary = format!("「{}」出场于 {} 个章节", char_label, edges.len());
                        }
                    }
                }
            }
        }

        _ => {
            summary = format!(
                "未知查询模式: {}（支持: find/connections/shared/appears_in）",
                params.mode
            );
        }
    }

    Json(GraphQueryResponse {
        nodes,
        edges,
        summary,
        mode: params.mode,
    })
}

async fn index_html() -> Html<&'static str> {
    Html(HTML_PAGE)
}

const HTML_PAGE: &str = r###"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>novelbase 知识图谱</title>
<script src="https://d3js.org/d3.v7.min.js"></script>
<style>
:root {
  --bg-deep: #06090f;
  --bg-surface: #0a161a;
  --bg-card: #0e2028;
  --bg-sidebar: #0c1a20;
  --fg: #e0eded;
  --fg-dim: #8aa8a8;
  --fg-faint: #4a6a6a;
  --accent: #1DA27E;
  --accent-dim: #1C8585;
  --border: rgba(26,58,64,0.3);
  --glow: rgba(29,162,126,0.15);
  --radius: 8px;
}
* { margin:0; padding:0; box-sizing:border-box; }
body {
  font-family: "Inter", system-ui, -apple-system, "PingFang SC", "Microsoft YaHei", sans-serif;
  background:var(--bg-deep); color:var(--fg); overflow:hidden; font-size:13px;
}

/* Header */
#header {
  position:fixed; top:0; left:0; right:0; z-index:100; height:48px;
  background:var(--bg-surface); backdrop-filter:blur(8px);
  border-bottom:1px solid var(--border);
  display:flex; align-items:center; gap:16px; padding:0 20px;
}
#header .logo { width:10px; height:10px; border-radius:50%; background:var(--accent); box-shadow:0 0 8px var(--glow); flex-shrink:0; }
#header h1 { font-size:14px; font-weight:600; color:var(--fg); letter-spacing:0.3px; }
#header .sep { width:1px; height:24px; background:var(--border); flex-shrink:0; }
#header select {
  background:var(--bg-card); color:var(--fg); border:1px solid var(--border);
  border-radius:6px; padding:4px 10px; font-size:12px; outline:none; cursor:pointer;
}
#header select:focus { border-color:var(--accent); }
#header .stats { margin-left:auto; font-size:11px; color:var(--fg-dim); display:flex; gap:12px; }
#header .stats strong { color:var(--fg); font-weight:500; }

/* Sidebar */
#sidebar {
  position:fixed; top:48px; left:0; bottom:0; z-index:50; width:240px;
  background:var(--bg-sidebar); border-right:1px solid var(--border);
  display:flex; flex-direction:column; overflow:hidden;
}
#sidebar .search-box { padding:10px 12px; border-bottom:1px solid var(--border); }
#sidebar .search-box input {
  width:100%; padding:6px 10px; background:var(--bg-card); color:var(--fg);
  border:1px solid var(--border); border-radius:6px; font-size:12px; outline:none;
}
#sidebar .search-box input:focus { border-color:var(--accent); }
#sidebar .search-box input::placeholder { color:var(--fg-faint); }
#sidebar .node-list { flex:1; overflow-y:auto; padding:4px 0; }
#sidebar .node-list .nitem {
  display:flex; align-items:center; gap:8px; padding:4px 12px; cursor:pointer;
  transition:background 0.15s;
}
#sidebar .node-list .nitem:hover { background:rgba(29,162,126,0.08); }
#sidebar .node-list .nitem.hl { background:rgba(29,162,126,0.15); }
#sidebar .node-list .dot { width:7px; height:7px; border-radius:50%; flex-shrink:0; }
#sidebar .node-list .nname { font-size:12px; color:var(--fg); white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
#sidebar .node-list .nlabel { font-size:10px; color:var(--fg-faint); margin-left:auto; white-space:nowrap; flex-shrink:0; }

/* Tabs */
#sidebar .tabs { display:flex; border-bottom:1px solid var(--border); }
#sidebar .tabs .tab {
  flex:1; text-align:center; padding:7px 0; font-size:11px; cursor:pointer;
  color:var(--fg-faint); transition:all 0.15s; user-select:none;
}
#sidebar .tabs .tab:hover { color:var(--fg-dim); }
#sidebar .tabs .tab.active { color:var(--accent); border-bottom:2px solid var(--accent); }

/* Stats panel */
#stats-panel { display:none; flex:1; overflow-y:auto; padding:8px 12px; }
#stats-panel.show { display:block; }
#stats-panel .card-row { display:flex; gap:6px; margin-bottom:10px; }
#stats-panel .card {
  flex:1; background:var(--bg-card); border:1px solid var(--border);
  border-radius:var(--radius); padding:8px; text-align:center;
}
#stats-panel .card .num { font-size:18px; font-weight:600; color:var(--accent); }
#stats-panel .card .lbl { font-size:9px; color:var(--fg-faint); text-transform:uppercase; letter-spacing:0.5px; margin-top:2px; }
#stats-panel .section-title { font-size:10px; font-weight:500; color:var(--fg-dim); text-transform:uppercase; letter-spacing:0.5px; margin:10px 0 6px; }
#stats-panel .bar-row { display:flex; align-items:center; gap:6px; padding:2px 0; font-size:11px; }
#stats-panel .bar-row .bar-name { width:70px; flex-shrink:0; color:var(--fg); white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
#stats-panel .bar-row .bar-track { flex:1; height:12px; background:var(--bg-card); border-radius:6px; overflow:hidden; }
#stats-panel .bar-row .bar-fill { height:100%; border-radius:6px; transition:width 0.3s; }
#stats-panel .bar-row .bar-val { width:30px; text-align:right; font-size:10px; color:var(--fg-faint); font-variant-numeric:tabular-nums; }
#stats-panel .type-item { display:flex; justify-content:space-between; padding:3px 4px; font-size:11px; border-bottom:1px solid rgba(255,255,255,0.03); }
#stats-panel .type-item .typ-name { color:var(--fg); }
#stats-panel .type-item .typ-val { color:var(--fg-faint); }
#stats-panel .empty { text-align:center; color:var(--fg-faint); font-size:12px; padding:20px 0; }

/* Query panel */
.qm-btn.active { border-color:var(--accent) !important; color:var(--accent) !important; background:rgba(29,162,126,0.1) !important; }
#query-panel .q-item { display:flex; align-items:center; gap:6px; padding:3px 4px; font-size:11px; border-bottom:1px solid rgba(255,255,255,0.03); cursor:pointer; border-radius:4px; transition:background 0.15s; }
#query-panel .q-item:hover { background:rgba(29,162,126,0.08); }
#query-panel .q-item .qn { flex:1; color:var(--fg); overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
#query-panel .q-item .ql { font-size:10px; color:var(--fg-faint); white-space:nowrap; }
#query-panel .q-item .qd { width:6px; height:6px; border-radius:50%; flex-shrink:0; }

/* Detail */
#detail {
  position:fixed; top:48px; right:0; bottom:0; z-index:50; width:300px;
  background:var(--bg-sidebar); border-left:1px solid var(--border);
  transform:translateX(100%); transition:transform 0.25s cubic-bezier(0.4,0,0.2,1); overflow-y:auto;
}
#detail.open { transform:translateX(0); }
#detail .dhead { padding:14px 16px; border-bottom:1px solid var(--border); display:flex; align-items:center; gap:10px; }
#detail .dhead .dot { width:10px; height:10px; border-radius:50%; flex-shrink:0; }
#detail .dhead .dname { font-size:14px; font-weight:600; flex:1; }
#detail .dhead .dclose { cursor:pointer; color:var(--fg-faint); font-size:18px; line-height:1; padding:0 4px; }
#detail .dhead .dclose:hover { color:var(--fg); }
#detail .dbadge { display:inline-block; padding:2px 8px; border-radius:4px; font-size:10px; letter-spacing:0.5px; }
#detail .dsection { padding:10px 16px; border-bottom:1px solid var(--border); }
#detail .dsection h3 { font-size:10px; font-weight:500; color:var(--fg-dim); text-transform:uppercase; letter-spacing:0.5px; margin-bottom:6px; }
#detail .dprop { display:flex; padding:2px 0; font-size:12px; }
#detail .dprop .dk { color:var(--fg-dim); width:70px; flex-shrink:0; }
#detail .dprop .dv { color:var(--fg); word-break:break-all; }
#detail .dconn {
  display:flex; align-items:center; gap:6px; padding:4px 8px; border-radius:4px;
  cursor:pointer; font-size:12px; transition:background 0.15s;
}
#detail .dconn:hover { background:rgba(29,162,126,0.08); }
#detail .dconn .dot { width:5px; height:5px; border-radius:50%; flex-shrink:0; }
#detail .dconn .etype { font-size:9px; color:var(--fg-faint); text-transform:uppercase; font-family:monospace; margin-left:auto; }

/* Legend */
#legend {
  position:absolute; bottom:16px; left:256px; z-index:20;
  background:rgba(10,22,26,0.9); backdrop-filter:blur(8px);
  border:1px solid var(--border); border-radius:var(--radius);
  padding:8px 12px; font-size:11px; display:flex; flex-direction:column; gap:2px;
  pointer-events:none;
}
#legend .item { display:flex; align-items:center; gap:8px; }
#legend .dot { width:7px; height:7px; border-radius:50%; }
#legend .lname { color:var(--fg-dim); }

/* Tooltip */
#tooltip {
  position:fixed; z-index:200; pointer-events:none;
  background:rgba(14,32,40,0.95); backdrop-filter:blur(8px);
  border:1px solid var(--border); border-radius:var(--radius);
  padding:6px 10px; font-size:12px; display:none; max-width:220px;
}
#tooltip .tt-row { display:flex; align-items:center; gap:6px; }
#tooltip .dot { width:6px; height:6px; border-radius:50%; flex-shrink:0; }
#tooltip .tt-name { font-weight:500; }
#tooltip .tt-label { font-size:10px; color:var(--fg-faint); }

/* Graph */
#graph-area { position:fixed; top:48px; left:240px; right:0; bottom:0; }
svg.graph { width:100%; height:100%; display:block; }

/* Scroll */
::-webkit-scrollbar { width:4px; }
::-webkit-scrollbar-track { background:transparent; }
::-webkit-scrollbar-thumb { background:var(--border); border-radius:2px; }
</style>
</head>
<body>

<div id="header">
  <div class="logo"></div>
  <h1>novelbase</h1>
  <div class="sep"></div>
  <select id="project-select" onchange="loadGraph()"><option>加载中...</option></select>
  <div class="stats">
    <span>节点 <strong id="stat-nodes">0</strong></span>
    <span>边 <strong id="stat-edges">0</strong></span>
  </div>
</div>

<div id="sidebar">
  <div class="tabs">
    <div class="tab active" id="tab-nodes" onclick="switchTab('nodes')">🕸️ 图谱</div>
    <div class="tab" id="tab-stats" onclick="switchTab('stats')">📊 统计</div>
    <div class="tab" id="tab-query" onclick="switchTab('query')">🔍 查询</div>
    <div class="tab" id="tab-timeline" onclick="switchTab('timeline')">🗺️ 时间线</div>
  </div>
  <div id="nodes-panel">
    <div class="search-box"><input id="search-input" type="text" placeholder="搜索节点..." oninput="onSearch(this.value)"></div>
    <div class="node-list" id="node-list"></div>
  </div>
  <div id="stats-panel">
    <div class="empty">选择项目后查看统计</div>
  </div>
  <div id="query-panel" style="display:none;flex-direction:column;flex:1;overflow-y:auto;padding:8px 12px;">
    <!-- 模式选择器 -->
    <div style="display:flex;gap:4px;margin-bottom:8px;flex-wrap:wrap;">
      <button class="qm-btn active" data-mode="find" onclick="setQMode('find')" style="flex:1;padding:4px 0;border:1px solid var(--border);border-radius:6px;background:var(--bg-card);color:var(--fg-dim);font-size:10px;cursor:pointer;transition:all 0.15s;text-align:center;">🔍 搜节点</button>
      <button class="qm-btn" data-mode="connections" onclick="setQMode('connections')" style="flex:1;padding:4px 0;border:1px solid var(--border);border-radius:6px;background:var(--bg-card);color:var(--fg-dim);font-size:10px;cursor:pointer;transition:all 0.15s;text-align:center;">🔗 关联</button>
      <button class="qm-btn" data-mode="shared" onclick="setQMode('shared')" style="flex:1;padding:4px 0;border:1px solid var(--border);border-radius:6px;background:var(--bg-card);color:var(--fg-dim);font-size:10px;cursor:pointer;transition:all 0.15s;text-align:center;">👥 同场</button>
      <button class="qm-btn" data-mode="appears_in" onclick="setQMode('appears_in')" style="flex:1;padding:4px 0;border:1px solid var(--border);border-radius:6px;background:var(--bg-card);color:var(--fg-dim);font-size:10px;cursor:pointer;transition:all 0.15s;text-align:center;">📖 出场</button>
      <button class="qm-btn" data-mode="semantic" onclick="setQMode('semantic')" style="flex:1;padding:4px 0;border:1px solid var(--border);border-radius:6px;background:var(--bg-card);color:var(--fg-dim);font-size:10px;cursor:pointer;transition:all 0.15s;text-align:center;">🧠 语义</button>
    </div>
    <!-- 标签过滤（仅 find 模式显示） -->
    <div id="qlabel-row" style="margin-bottom:6px;">
      <select id="qlabel" style="width:100%;padding:5px 8px;background:var(--bg-card);color:var(--fg);border:1px solid var(--border);border-radius:6px;font-size:11px;outline:none;">
        <option value="Character">角色</option>
        <option value="Location">地点</option>
        <option value="Scene">场景</option>
        <option value="Chapter,Scene,Timeline">章节/时间线</option>
        <option value="Character,Location">角色+地点</option>
        <option value="Character,Location,Scene,Note,Item">全部类型</option>
      </select>
    </div>
    <!-- 搜索输入 -->
    <div style="display:flex;gap:6px;margin-bottom:4px;">
      <input id="query-input" type="text" placeholder="输入搜索关键词..." style="flex:1;padding:6px 10px;background:var(--bg-card);color:var(--fg);border:1px solid var(--border);border-radius:6px;font-size:12px;outline:none;">
      <button onclick="doQuery()" style="padding:5px 12px;background:var(--accent);color:#fff;border:none;border-radius:6px;font-size:12px;cursor:pointer;white-space:nowrap;">搜索</button>
    </div>
    <div id="query-mode-hint" style="font-size:10px;color:var(--fg-faint);margin-bottom:8px;">按标签和名字搜索节点</div>
    <div id="query-result" class="empty">输入关键词开始搜索</div>
  </div>
  <div id="timeline-panel" style="display:none;flex:1;overflow-y:auto;padding:8px 12px;">
    <div class="empty">选择项目后查看时间线</div>
  </div>
</div>

<div id="detail">
  <div class="dhead">
    <div class="dot" id="detail-dot"></div>
    <div class="dname" id="detail-name"></div>
    <div class="dclose" onclick="closeDetail()">&times;</div>
  </div>
  <div style="padding:6px 16px"><span class="dbadge" id="detail-badge" style="background:rgba(29,162,126,0.15);color:var(--accent)"></span></div>
  <div id="detail-body"></div>
</div>

<div id="tooltip"></div>

<div id="graph-area">
  <svg class="graph" id="graph"></svg>
  <div id="legend">
    <div class="item"><span class="dot" style="background:#1DA27E"></span><span class="lname">主角</span></div>
    <div class="item"><span class="dot" style="background:#7BA89E"></span><span class="lname">配角</span></div>
    <div class="item"><span class="dot" style="background:#4A6A6A"></span><span class="lname">龙套</span></div>
    <div class="item" style="margin-top:4px;padding-top:4px;border-top:1px solid rgba(255,255,255,0.06)"><span class="dot" style="background:#3b82f6"></span><span class="lname">地点</span></div>
    <div class="item"><span class="dot" style="background:#22c55e"></span><span class="lname">文件</span></div>
    <div class="item"><span class="dot" style="background:#f59e0b"></span><span class="lname">场景</span></div>
    <div class="item"><span class="dot" style="background:#a855f7"></span><span class="lname">笔记</span></div>
  </div>
</div>

<script>
const COLORS = { character:"#1DA27E", location:"#3b82f6", file:"#22c55e", scene:"#f59e0b", item:"#a855f7", note:"#64748b", other:"#4a6a6a" };
const EDGE_C = { KNOWS:"#1DA27E", LOCATED_IN:"#3b82f6", APPEARS_IN:"#22c55e", LEADS_TO:"#f59e0b", PART_OF:"#64748b", HAPPENS_AT:"#06b6d4", MENTIONS:"#a855f7", RELATED_TO:"#8aa8a8", FORESHADOWS:"#ec4899", TWIST:"#e05252", TAGGED_WITH:"#f97316" };
// 角色活跃度颜色（对应 codebase 的 dead-code 染色思路）
const STATUS_C = { protagonist:"#1DA27E", supporting:"#7BA89E", extra:"#4A6A6A", unknown:"#2A3A3A" };

// 获取节点颜色：角色按活跃度染色，其他按类型染色
function nodeColor(d) {
  if (d.group === 'character' && d.status && STATUS_C[d.status]) return STATUS_C[d.status];
  return COLORS[d.group] || COLORS.other;
}

let graphData, svg, sim, g, link, node, label, selNode, detailOpen, allNodes = [];
const graphEl = document.getElementById("graph"), ga = document.getElementById("graph-area");
let W, H;
function resize() { W=ga.clientWidth; H=ga.clientHeight; graphEl.setAttribute("viewBox","0 0 "+W+" "+H); }
window.addEventListener("resize", resize);

svg = d3.select(graphEl); g = svg.append("g");
svg.call(d3.zoom().scaleExtent([0.05,10]).on("zoom", e => g.attr("transform", e.transform)));

const tip = document.getElementById("tooltip");
function showTip(d, ev) {
  tip.style.display="block";
  const statusLabel = d.group==='character' && d.status ? {'protagonist':'主角','supporting':'配角','extra':'龙套','unknown':'未出场'}[d.status] || '' : '';
  tip.innerHTML=`<div class="tt-row"><span class="dot" style="background:${nodeColor(d)}"></span><span class="tt-name">${esc(d.name)}</span></div><div class="tt-label">${esc(d.label)}${statusLabel?' · '+statusLabel:''}</div>`;
  let x=ev.clientX+12, y=ev.clientY+12;
  const r=tip.getBoundingClientRect();
  if(x+r.width>window.innerWidth) x=ev.clientX-r.width-12;
  if(y+r.height>window.innerHeight) y=ev.clientY-r.height-12;
  tip.style.left=x+"px"; tip.style.top=y+"px";
}
function hideTip() { tip.style.display="none"; }

const detail=document.getElementById("detail");
function openDetail(d) {
  selNode=d; detailOpen=true; detail.classList.add("open");
  document.getElementById("detail-dot").style.background=nodeColor(d);
  document.getElementById("detail-name").textContent=d.name;
  document.getElementById("detail-badge").textContent=d.label;
  let html="";
  // 特殊字段：伏笔状态展示为显眼标签
  if (d.props && d.props.foreshadow_status) {
    const fs = d.props.foreshadow_status;
    const isResolved = fs === 'resolved';
    html += `<div class="dsection" style="padding:8px 16px">
      <div style="display:flex;align-items:center;gap:8px">
        <span style="font-size:14px">${isResolved?'✅':'⏳'}</span>
        <span style="font-size:12px;font-weight:500;color:${isResolved?'var(--accent)':'#f59e0b'}">${isResolved?'已收回':'待收回'}</span>
      </div>
    </div>`;
  }
  if(d.props&&typeof d.props==="object") {
    const entries=Object.entries(d.props).filter(([k,v])=>v&&v!=="{}"&&v!==""&&k!=="foreshadow_status"&&k!=="type"&&k!=="source"&&k!=="source_line"&&k!=="dedup_key");
    if(entries.length>0) {
      html+=`<div class="dsection"><h3>属性</h3>`;
      entries.forEach(([k,v])=>html+=`<div class="dprop"><span class="dk">${esc(k)}</span><span class="dv">${esc(String(v).slice(0,80))}</span></div>`);
      html+=`</div>`;
    }
  }
  const inEdges=graphData?graphData.links.filter(e=>e.target===d.id):[];
  const outEdges=graphData?graphData.links.filter(e=>e.source===d.id):[];
  const names={}; graphData&&graphData.nodes.forEach(n=>names[n.id]=n);
  if(outEdges.length>0) {
    html+=`<div class="dsection"><h3>发出 (${outEdges.length})</h3>`;
    outEdges.slice(0,20).forEach(e=>{const t=names[e.target];if(t)html+=`<div class="dconn" onclick="flyTo(${t.id})"><span class="dot" style="background:${nodeColor(t)}"></span>${esc(t.name)}<span class="etype">${e.edge_type}</span></div>`;});
    if(outEdges.length>20) html+=`<div style="font-size:11px;color:var(--fg-faint);padding:4px 8px">+${outEdges.length-20} 更多</div>`;
    html+=`</div>`;
  }
  if(inEdges.length>0) {
    html+=`<div class="dsection"><h3>被连接 (${inEdges.length})</h3>`;
    inEdges.slice(0,20).forEach(e=>{const s=names[e.source];if(s)html+=`<div class="dconn" onclick="flyTo(${s.id})"><span class="dot" style="background:${nodeColor(s)}"></span>${esc(s.name)}<span class="etype">${e.edge_type}</span></div>`;});
    if(inEdges.length>20) html+=`<div style="font-size:11px;color:var(--fg-faint);padding:4px 8px">+${inEdges.length-20} 更多</div>`;
    html+=`</div>`;
  }
  document.getElementById("detail-body").innerHTML=html||`<div class="dsection" style="color:var(--fg-faint)">无附加信息</div>`;
}
function closeDetail() { detail.classList.remove("open"); detailOpen=false; selNode=null; if(node) node.attr("opacity",1).attr("stroke",null); }
function flyTo(id) {
  if(!sim||!graphData) return;
  const n=graphData.nodes.find(x=>x.id===id); if(!n) return;
  if(node) { node.attr("opacity",d=>d.id===id?1:0.15).attr("stroke",d=>d.id===id?"#fff":null).attr("stroke-width",d=>d.id===id?2:null); }
  if(label) label.attr("opacity",d=>d.id===id?1:0.15);
  svg.transition().duration(750).call(d3.zoom().transform, d3.zoomIdentity.translate(-n.x*1+W/2,-n.y*1+H/2).scale(1));
  if(!detailOpen) openDetail(n);
  document.querySelectorAll(".nitem").forEach(el=>el.classList.toggle("hl",el.dataset.id==String(id)));
}

function onSearch(text) {
  if(!node) return;
  const q=text.toLowerCase();
  node.attr("opacity",d=>!q||d.name.toLowerCase().includes(q)||d.label.toLowerCase().includes(q)?1:0.06);
  if(label) label.attr("opacity",d=>!q||d.name.toLowerCase().includes(q)||d.label.toLowerCase().includes(q)?1:0.06);
  const list=document.getElementById("node-list");
  if(q) {
    const ms=allNodes.filter(n=>n.name.toLowerCase().includes(q)||n.label.toLowerCase().includes(q));
    list.innerHTML=ms.map(n=>`<div class="nitem" data-id="${n.id}" onclick="flyTo(${n.id})"><span class="dot" style="background:${nodeColor(n)}"></span><span class="nname">${esc(n.name)}</span><span class="nlabel">${esc(n.label)}</span></div>`).join("");
  } else {
    list.innerHTML=allNodes.map(n=>`<div class="nitem" data-id="${n.id}" onclick="flyTo(${n.id})"><span class="dot" style="background:${nodeColor(n)}"></span><span class="nname">${esc(n.name)}</span><span class="nlabel">${esc(n.label)}</span></div>`).join("");
  }
}
function esc(s) { const d=document.createElement("div"); d.textContent=s; return d.innerHTML; }

async function loadProjects() {
  try {
    const r=await fetch("/api/projects"); const ps=await r.json();
    const sel=document.getElementById("project-select");
    sel.innerHTML=ps.map(p=>`<option value="${esc(p)}">${esc(p)}</option>`).join("");
    if(ps.length>0) loadGraph();
  } catch(e) { console.error(e); }
}

async function loadGraph() {
  const project=document.getElementById("project-select").value; if(!project) return;
  try {
    const r=await fetch(`/api/graph?project=${encodeURIComponent(project)}`);
    graphData=await r.json(); renderGraph(graphData);
  } catch(e) { console.error(e); }
}

function renderGraph(data) {
  g.selectAll("*").remove(); if(!data.nodes.length) return;
  document.getElementById("stat-nodes").textContent=data.nodes.length;
  document.getElementById("stat-edges").textContent=data.links.length;

  const cc={}; data.nodes.forEach(n=>cc[n.id]=0);
  data.links.forEach(e=>{cc[e.source]=(cc[e.source]||0)+1; cc[e.target]=(cc[e.target]||0)+1;});
  const mx=Math.max(1,...Object.values(cc));
  data.nodes.forEach(n=>n.size=3+(cc[n.id]||0)/mx*14);

  // 密度自适应：边数超过阈值时自动降低不透明度
  // 抄的 codebase 的 density.ts: ~1/sqrt(n) 衰减
  const EDGE_REF=2500, linkCount=data.links.length;
  const edgeOpacity = linkCount<=EDGE_REF ? 0.3 : Math.max(0.05, 0.3 * Math.sqrt(EDGE_REF/linkCount));

  allNodes=data.nodes;
  document.getElementById("node-list").innerHTML=data.nodes.map(n=>
    `<div class="nitem" data-id="${n.id}" onclick="flyTo(${n.id})"><span class="dot" style="background:${nodeColor(n)}"></span><span class="nname">${esc(n.name)}</span><span class="nlabel">${esc(n.label)}</span></div>`
  ).join("");

  W=ga.clientWidth; H=ga.clientHeight;
  sim=d3.forceSimulation(data.nodes)
    .force("link",d3.forceLink(data.links).id(d=>d.id).distance(70).strength(0.3))
    .force("charge",d3.forceManyBody().strength(-150))
    .force("center",d3.forceCenter(W/2,H/2))
    .force("collision",d3.forceCollide().radius(d=>d.size*1.5)).alphaDecay(0.02);

  svg.select("defs").remove();
  const defs=svg.append("defs");
  defs.selectAll("marker").data(Object.keys(EDGE_C)).join("marker")
    .attr("id",d=>"a-"+d).attr("viewBox","0 -4 8 8").attr("refX",d=>d==="KNOWS"?18:14).attr("refY",0)
    .attr("markerWidth",5).attr("markerHeight",5).attr("orient","auto")
    .append("path").attr("d","M0,-4L8,0L0,4").attr("fill",d=>EDGE_C[d]||"#555");

  link=g.append("g").selectAll("line").data(data.links).join("line")
    .attr("stroke",d=>EDGE_C[d.edge_type]||"#555").attr("stroke-width",0.7).attr("stroke-opacity",edgeOpacity)
    .attr("marker-end",d=>d.edge_type==="KNOWS"?"url(#a-KNOWS)":"");

  node=g.append("g").selectAll("circle").data(data.nodes).join("circle")
    .attr("r",d=>d.size).attr("fill",d=>nodeColor(d))
    .attr("cursor","pointer")
    .on("mouseover",(e,d)=>showTip(d,e)).on("mouseout",hideTip)
    .on("click",(e,d)=>{e.stopPropagation();openDetail(d);})
    .call(d3.drag().on("start",(e,d)=>{if(!e.active)sim.alphaTarget(0.3).restart();d.fx=d.x;d.fy=d.y;})
      .on("drag",(e,d)=>{d.fx=e.x;d.fy=e.y;})
      .on("end",(e,d)=>{if(!e.active)sim.alphaTarget(0);d.fx=null;d.fy=null;}));

  label=g.append("g").selectAll("text").data(data.nodes).join("text")
    .text(d=>d.name).attr("font-size","10px").attr("dx",d=>d.size+3).attr("dy",3)
    .attr("fill","#8aa8a8").attr("pointer-events","none");

  sim.on("tick",()=>{
    link.attr("x1",d=>d.source.x).attr("y1",d=>d.source.y).attr("x2",d=>d.target.x).attr("y2",d=>d.target.y);
    node.attr("cx",d=>d.x).attr("cy",d=>d.y);
    label.attr("x",d=>d.x).attr("y",d=>d.y);
  });
  svg.on("click",()=>{if(detailOpen)closeDetail();});
}
resize();
loadProjects();

// ============================================================
// Tab: 图谱 / 统计
// ============================================================
function switchTab(name) {
  ['nodes','stats','query','timeline'].forEach(t => {
    document.getElementById('tab-'+t).className = 'tab' + (t===name ? ' active' : '');
    const panels = {
      nodes: document.getElementById('nodes-panel'),
      stats: document.getElementById('stats-panel'),
      query: document.getElementById('query-panel'),
      timeline: document.getElementById('timeline-panel'),
    };
    if (t===name) {
      const p = panels[t];
      p.style.display = t==='stats' ? '' : 'flex';
      p.style.flexDirection = 'column';
      if (t==='stats' && !p.dataset.loaded) loadStats();
      if (t==='timeline') loadTimeline();
    } else {
      panels[t].style.display = 'none';
    }
  });
}

async function loadStats() {
  const project = document.getElementById('project-select').value;
  if (!project) return;
  const sp = document.getElementById('stats-panel');
  sp.innerHTML = '<div class="empty">加载中...</div>';
  try {
    const [statsRes, tracesRes] = await Promise.all([
      fetch(`/api/stats?project=${encodeURIComponent(project)}`),
      fetch(`/api/traces?project=${encodeURIComponent(project)}`),
    ]);
    const data = await statsRes.json();
    const traces = await tracesRes.json();
    sp.dataset.loaded = '1';
    renderStats(data, traces, project);
  } catch(e) {
    sp.innerHTML = '<div class="empty">加载失败</div>';
  }
}

function renderStats(data, traces, project) {
  const s = data.summary;

  // 最新索引记录
  let traceHtml = '';
  if (traces.latest) {
    const t = traces.latest;
    const ts = t.started_at ? t.started_at.replace('T',' ').slice(0,19) : '--';
    const modeLabel = t.mode === 'incremental' ? '增量' : '全量';
    traceHtml = `<div style="font-size:10px;color:var(--fg-faint);margin-bottom:8px;padding:6px 8px;background:var(--bg-card);border:1px solid var(--border);border-radius:6px;display:flex;gap:8px;flex-wrap:wrap;">
      <span>🕐 ${ts}</span>
      <span>⏱ ${t.duration_ms}ms</span>
      <span>📄 ${t.files_scanned} 文件·${t.files_changed} 变更</span>
      <span>📦 ${t.nodes_total} 节点·${t.edges_total} 边</span>
      <span style="color:var(--accent)">${modeLabel}</span>
    </div>`;
  }

  // 摘要卡片
  let html = '<div class="card-row">' +
    `<div class="card"><div class="num">${s.total_nodes}</div><div class="lbl">总节点</div></div>` +
    `<div class="card"><div class="num">${s.total_edges}</div><div class="lbl">总边数</div></div>` +
    `<div class="card"><div class="num">${data.character_appearances.length}</div><div class="lbl">角色数</div></div>` +
    `<div class="card"><div class="num">${data.chapter_stats.length}</div><div class="lbl">章节数</div></div>` +
  '</div>';

  html = traceHtml + html; // 前置 traces 信息

  // 角色出场排行
  if (data.character_appearances.length > 0) {
    const maxApps = Math.max(1, data.character_appearances[0].appearances);
    html += '<div class="section-title">🎭 角色出场排行</div>';
    data.character_appearances.forEach(c => {
      const pct = (c.appearances / maxApps * 100).toFixed(0);
      html += `<div class="bar-row">
        <span class="bar-name" title="${esc(c.name)}">${esc(c.name)}</span>
        <span class="bar-track"><span class="bar-fill" style="width:${pct}%;background:var(--accent)"></span></span>
        <span class="bar-val">${c.appearances}</span>
      </div>`;
    });
  }

  // 节点类型分布
  if (s.node_types.length > 0) {
    html += '<div class="section-title">📦 节点类型</div>';
    s.node_types.forEach(t => {
      html += `<div class="type-item"><span class="typ-name">${esc(t.name)}</span><span class="typ-val">${t.count}</span></div>`;
    });
  }

  // 边类型分布
  if (s.edge_types.length > 0) {
    html += '<div class="section-title">🔗 关系类型</div>';
    s.edge_types.forEach(t => {
      const color = EDGE_C[t.name] || '#666';
      html += `<div class="type-item"><span class="typ-name" style="color:${color}">${esc(t.name)}</span><span class="typ-val">${t.count}</span></div>`;
    });
  }

  // 章节统计
  if (data.chapter_stats.length > 0) {
    html += '<div class="section-title">📖 章节统计</div>';
    data.chapter_stats.forEach(ch => {
      html += `<div class="type-item"><span class="typ-name">${esc(ch.name)}</span><span class="typ-val">${ch.edge_count} 边 / ${ch.character_count} 角色</span></div>`;
    });
  }

  if (!html) html = '<div class="empty">暂无数据</div>';
  document.getElementById('stats-panel').innerHTML = html;
}

// 当前查询模式
let currentQMode = 'find';

// 切换查询模式
function setQMode(mode) {
  currentQMode = mode;
  document.querySelectorAll('.qm-btn').forEach(b => {
    b.classList.toggle('active', b.dataset.mode === mode);
  });
  const showLabel = mode === 'find';
  document.getElementById('qlabel-row').style.display = showLabel ? '' : 'none';
  const hints = {
    find: '按标签和名字搜索节点',
    connections: '输入节点名，查看它关联的所有节点和边',
    shared: '输入章节名，查看该章所有登场角色',
    appears_in: '输入角色名，查看它出现在哪些章节',
    semantic: '输入自然语言描述，用向量检索语义相近的节点（SQLite / Milvus）',
  };
  document.getElementById('query-mode-hint').textContent = hints[mode] || '';
  const ph = { find: '输入搜索关键词...', connections: '输入角色/地点名...', shared: '输入章节名...', appears_in: '输入角色名...', semantic: '例如：性格孤高、结局悲惨的女性角色...' };
  document.getElementById('query-input').placeholder = ph[mode] || '输入关键词...';
}

// 节点颜色点
function nodeDot(group) {
  const c = COLORS[group] || COLORS.other;
  return `<span class="qd" style="background:${c}"></span>`;
}

// 图查询（POST /api/graph-query）
async function doQuery() {
  const project = document.getElementById('project-select').value;
  const q = document.getElementById('query-input').value.trim();
  if (!project || !q) { document.getElementById('query-result').innerHTML = '<div class="empty">请输入关键词</div>'; return; }
  const el = document.getElementById('query-result');
  el.innerHTML = '<div class="empty">搜索中...</div>';

  const labels = document.getElementById('qlabel').value;
  const body = {
    mode: currentQMode,
    name: q,
    node_name: q,
    labels: labels ? labels.split(',') : ['Character'],
    limit: 60,
  };

  try {
    const r = await fetch('/api/graph-query', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body)
    });
    const data = await r.json();

    if (!data.nodes || data.nodes.length === 0) {
      el.innerHTML = `<div class="empty">${esc(data.summary)}</div>`;
      return;
    }

    // 去重
    const seen = new Set();
    const uniqueNodes = data.nodes.filter(n => {
      const k = n.id + n.name;
      return seen.has(k) ? false : seen.add(k);
    });

    let html = `<div style="font-size:11px;color:var(--fg-dim);margin-bottom:6px">${esc(data.summary)}</div>`;

    if (currentQMode === 'find') {
      // 搜节点：列表展示
      uniqueNodes.forEach(n => {
        html += `<div class="q-item">${nodeDot(n.group)}<span class="qn">${esc(n.name)}</span><span class="ql">${esc(n.label)}</span></div>`;
      });
    } else if (currentQMode === 'semantic') {
      // 语义检索：展示相似度
      uniqueNodes.forEach(n => {
        html += `<div class="q-item">${nodeDot(n.group)}<span class="qn">${esc(n.name)}</span><span class="ql">${esc(n.label)} · ${esc(n.status || '')}</span></div>`;
      });
    } else if (currentQMode === 'connections') {
      // 关联：主节点高亮 + 关联列表
      uniqueNodes.forEach(n => {
        const isMain = q.split(/[,，\s]+/).some(t => t && n.name.includes(t));
        const style = isMain ? 'color:var(--accent);font-weight:600' : '';
        html += `<div class="q-item"><span class="qd" style="background:${COLORS[n.group]||COLORS.other}"></span><span class="qn" style="${style}">${esc(n.name)}</span><span class="ql">${esc(n.label)}</span></div>`;
      });
      if (data.edges && data.edges.length > 0) {
        html += `<div style="font-size:10px;color:var(--fg-faint);margin-top:6px;padding-top:4px;border-top:1px solid var(--border)">🔗 ${data.edges.length} 条关联边</div>`;
      }
    } else if (currentQMode === 'shared' || currentQMode === 'appears_in') {
      // 同场/出场：按角色和章节分组展示
      const chars = uniqueNodes.filter(n => n.group === 'character');
      const chaps = uniqueNodes.filter(n => n.group === 'file' || n.group === 'scene');
      if (currentQMode === 'shared') {
        // 先章节，后角色
        chaps.forEach(n => html += `<div class="q-item">📖 <span class="qn">${esc(n.name)}</span><span class="ql">章节</span></div>`);
        html += `<div style="font-size:10px;color:var(--fg-dim);margin:4px 0 2px">🎭 登场角色 (${chars.length})</div>`;
        chars.forEach(n => html += `<div class="q-item">${nodeDot(n.group)}<span class="qn">${esc(n.name)}</span><span class="ql">${esc(n.label)}</span></div>`);
      } else {
        // 先角色，后章节
        chars.forEach(n => html += `<div class="q-item">🎭 <span class="qn">${esc(n.name)}</span><span class="ql">角色</span></div>`);
        html += `<div style="font-size:10px;color:var(--fg-dim);margin:4px 0 2px">📖 出场章节 (${chaps.length})</div>`;
        chaps.forEach(n => html += `<div class="q-item">${nodeDot(n.group)}<span class="qn">${esc(n.name)}</span><span class="ql">${esc(n.label)}</span></div>`);
      }
    } else {
      // 兜底
      uniqueNodes.forEach(n => {
        html += `<div class="q-item">${nodeDot(n.group)}<span class="qn">${esc(n.name)}</span><span class="ql">${esc(n.label)}</span></div>`;
      });
    }

    el.innerHTML = html;
  } catch(e) {
    el.innerHTML = '<div class="empty">查询失败: ' + esc(e.message) + '</div>';
  }
}
// 回车触发搜索
document.addEventListener('DOMContentLoaded', () => {
  const inp = document.getElementById('query-input');
  if (inp) inp.addEventListener('keydown', e => { if (e.key === 'Enter') doQuery(); });
});

// 时间线
async function loadTimeline() {
  const project = document.getElementById('project-select').value;
  if (!project) return;
  const el = document.getElementById('timeline-panel');
  el.innerHTML = '<div class="empty">加载中...</div>';
  try {
    const r = await fetch(`/api/timeline?project=${encodeURIComponent(project)}`);
    const data = await r.json();
    if (!data.length) { el.innerHTML = '<div class="empty">暂无时间线事件</div>'; return; }
    let html = '';
    data.forEach((ev, i) => {
      html += `<div style="display:flex;gap:8px;margin-bottom:10px;position:relative;padding-left:20px">
        <div style="position:absolute;left:0;top:4px;width:10px;height:10px;border-radius:50%;
          background:${ev.label==='Timeline'?'#f59e0b':ev.label==='Scene'?'#06b6d4':'var(--accent)'};
          border:2px solid var(--bg-deep);z-index:1;"></div>
        ${i<data.length-1?'<div style="position:absolute;left:4px;top:16px;bottom:-10px;width:2px;background:var(--border);"></div>':''}
        <div style="flex:1;min-width:0">
          <div style="font-size:12px;font-weight:500;color:var(--fg)">${esc(ev.title)}</div>
          <div style="font-size:10px;color:var(--fg-faint)">${esc(ev.label)} · ${ev.rel_count} 个关联</div>
          ${ev.chars.length>0?'<div style="font-size:10px;color:var(--accent);margin-top:2px">🎭 '+ev.chars.slice(0,5).map(esc).join('、')+'</div>':''}
        </div>
      </div>`;
    });
    el.innerHTML = html;
  } catch(e) {
    el.innerHTML = '<div class="empty">加载失败</div>';
  }
}

// 切换项目时重置
const origLoadGraph = loadGraph;
loadGraph = function() {
  document.getElementById('stats-panel').dataset.loaded = '';
  document.getElementById('timeline-panel').innerHTML = '<div class="empty">选择项目后查看时间线</div>';
  return origLoadGraph.apply(this, arguments);
};
</script>
</body>
</html>"###;
