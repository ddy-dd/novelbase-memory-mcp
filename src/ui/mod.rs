//! Web UI — 深色主题 D3.js 力导向图可视化
//!
//! 对齐 codebase-memory-mcp 的视觉风格：
//! - 深空色背景 (#06090f)
//! - 青绿强调色 (#1DA27E)
//! - 毛玻璃侧边栏 + 详情面板
//! - 节点按连接数分大小，按类型分颜色
//! - 边按类型分颜色 + 箭头

use axum::{extract::Query, response::Html, routing::get, Json, Router};
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::Arc;
use crate::store::Store;

#[derive(Serialize)]
struct GraphNode { id: i64, name: String, label: String, group: String, props: serde_json::Value, status: String }
#[derive(Serialize)]
struct GraphLink { source: i64, target: i64, edge_type: String }
#[derive(Serialize)]
struct GraphData { nodes: Vec<GraphNode>, links: Vec<GraphLink> }
#[derive(serde::Deserialize)]
struct ProjectParam { project: Option<String> }

// 图查询参数
#[derive(serde::Deserialize)]
struct QueryParam {
    project: Option<String>,
    q: Option<String>,         // 搜索角色名
    to: Option<String>,        // 搜索关联到谁
    r#type: Option<String>,    // 关系类型过滤
}

// 查询结果：匹配的节点 + 它们的连接
#[derive(Serialize)]
struct QueryResult {
    nodes: Vec<GraphNode>,
    links: Vec<GraphLink>,
    summary: String,
}

// 时间线参数
#[derive(serde::Deserialize)]
struct TimelineParam { project: Option<String> }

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

pub struct UIServer { db_path: String }

impl UIServer {
    pub fn new(db_path: &str) -> Self { Self { db_path: db_path.to_string() } }

    pub async fn run(&self, port: u16) -> anyhow::Result<()> {
        let db_path = Arc::new(self.db_path.clone());
        let app = Router::new()
            .route("/", get(index_html))
            .route("/api/graph", get({
                let p = db_path.clone(); move |q| graph_handler(q, p.clone())
            }))
            .route("/api/projects", get({
                let p = db_path.clone(); move || projects_handler(p.clone())
            }))
            .route("/api/stats", get({
                let p = db_path.clone(); move |q| stats_handler(q, p.clone())
            }))
            .route("/api/query", get({
                let p = db_path.clone(); move |q| query_handler(q, p.clone())
            }))
            .route("/api/timeline", get({
                let p = db_path.clone(); move |q| timeline_handler(q, p.clone())
            }));
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        println!("🌐 打开浏览器: http://localhost:{}/", port);
        println!("   按 Ctrl+C 停止");
        let listener = tokio::net::TcpListener::bind(addr).await?;
        axum::serve(listener, app).await?;
        Ok(())
    }
}

async fn graph_handler(Query(params): Query<ProjectParam>, db_path: Arc<String>) -> Json<GraphData> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) { Ok(s) => s, Err(_) => return Json(GraphData { nodes: vec![], links: vec![] }) };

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
        crate::models::NodeLabel::Character, crate::models::NodeLabel::Location,
        crate::models::NodeLabel::File, crate::models::NodeLabel::Scene,
        crate::models::NodeLabel::Item, crate::models::NodeLabel::Note,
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
                    if apps == 0.0 { "unknown".to_string() }
                    else if ratio > 0.5 { "protagonist".to_string() }
                    else if ratio > 0.2 { "supporting".to_string() }
                    else { "extra".to_string() }
                } else {
                    String::new()
                };
                nodes.push(GraphNode { id: n.id, name: n.name, label: n.label.as_str().to_string(), group: group.to_string(), props: n.properties.inner, status });
            }
        }
    }
    let mut links = Vec::new();
    if let Ok(edges) = store.find_all_edges(project) {
        for e in edges { links.push(GraphLink { source: e.source_id, target: e.target_id, edge_type: e.edge_type.as_str().to_string() }); }
    }
    Json(GraphData { nodes, links })
}

async fn projects_handler(db_path: Arc<String>) -> Json<Vec<String>> {
    let store = match Store::open(db_path.as_str()) { Ok(s) => s, Err(_) => return Json(vec![]) };
    Json(store.list_projects().unwrap_or_default())
}

/// 统计 API：计算项目中的各类统计数据
async fn stats_handler(Query(params): Query<ProjectParam>, db_path: Arc<String>) -> Json<StatsResponse> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) { Ok(s) => s, Err(_) => return Json(StatsResponse {
        summary: SummaryStats { total_nodes: 0, total_edges: 0, node_types: vec![], edge_types: vec![] },
        character_appearances: vec![], chapter_stats: vec![],
    })};

    // 汇总：节点/边总数
    let total_nodes = store.conn.query_row("SELECT COUNT(*) FROM nodes WHERE project = ?1",
        rusqlite::params![project], |r| r.get::<_, i64>(0)).unwrap_or(0);
    let total_edges = store.conn.query_row("SELECT COUNT(*) FROM edges WHERE project = ?1",
        rusqlite::params![project], |r| r.get::<_, i64>(0)).unwrap_or(0);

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
         ORDER BY n.id"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok(ChapterStat {
                id: r.get::<_, i64>(0)?, name: r.get::<_, String>(1)?,
                edge_count: r.get::<_, i64>(2)?, character_count: r.get::<_, i64>(3)?,
            })
        }) {
            for row in rows.flatten() { chapter_stats.push(row); }
        }
    }

    Json(StatsResponse {
        summary: SummaryStats { total_nodes, total_edges, node_types, edge_types },
        character_appearances, chapter_stats,
    })
}

/// 图查询 API：搜索节点名 + 返回关联关系
async fn query_handler(Query(params): Query<QueryParam>, db_path: Arc<String>) -> Json<QueryResult> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) { Ok(s) => s, Err(_) => return Json(QueryResult { nodes: vec![], links: vec![], summary: String::new() }) };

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

    Json(QueryResult { nodes, links, summary })
}

/// 时间线 API：按章节和时间线事件排序
async fn timeline_handler(Query(params): Query<TimelineParam>, db_path: Arc<String>) -> Json<Vec<TimelineEvent>> {
    let project = params.project.as_deref().unwrap_or("default");
    let store = match Store::open(db_path.as_str()) { Ok(s) => s, Err(_) => return Json(vec![]) };

    let mut events = Vec::new();

    // 构建角色名索引
    let char_names: std::collections::HashMap<i64, String> = {
        let mut m = std::collections::HashMap::new();
        if let Ok(chars) = store.find_nodes_by_label(project, crate::models::NodeLabel::Character) {
            for c in chars { m.insert(c.id, c.name); }
        }
        m
    };

    if let Ok(mut stmt) = store.conn.prepare(
        "SELECT id, name, label FROM nodes \
         WHERE project = ?1 AND label IN ('Chapter','Scene','Timeline') \
         ORDER BY id"
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![project], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }) {
            for row in rows.flatten() {
                let (id, name, label) = row;
                let mut chars = Vec::new();
                let mut rel_count = 0i64;
                if let Ok(edges) = store.find_edges_for_node(id) {
                    rel_count = edges.len() as i64;
                    for e in &edges {
                        let other_id = if e.source_id == id { e.target_id } else { e.source_id };
                        if let Some(cname) = char_names.get(&other_id) {
                            if !chars.contains(cname) { chars.push(cname.clone()); }
                        }
                    }
                }
                events.push(TimelineEvent { id, title: name, label, chars, rel_count });
            }
        }
    }
    Json(events)
}

async fn index_html() -> Html<&'static str> { Html(HTML_PAGE) }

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
  <div id="query-panel" style="display:none;flex:1;overflow-y:auto;padding:8px 12px;">
    <input id="query-input" type="text" placeholder="输入角色名搜索..." style="width:100%;padding:6px 10px;background:var(--bg-card);color:var(--fg);border:1px solid var(--border);border-radius:6px;font-size:12px;outline:none;margin-bottom:8px;">
    <button onclick="doQuery()" style="width:100%;padding:5px;background:var(--accent);color:#fff;border:none;border-radius:6px;font-size:12px;cursor:pointer;margin-bottom:8px;">🔍 搜索</button>
    <div id="query-result" class="empty">输入角色名搜索关联关系</div>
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
  if(d.props&&typeof d.props==="object") {
    const entries=Object.entries(d.props).filter(([k,v])=>v&&v!=="{}"&&v!=="");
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
    const r = await fetch(`/api/stats?project=${encodeURIComponent(project)}`);
    const data = await r.json();
    sp.dataset.loaded = '1';
    renderStats(data, project);
  } catch(e) {
    sp.innerHTML = '<div class="empty">加载失败</div>';
  }
}

function renderStats(data, project) {
  const s = data.summary;
  // 摘要卡片
  let html = '<div class="card-row">' +
    `<div class="card"><div class="num">${s.total_nodes}</div><div class="lbl">总节点</div></div>` +
    `<div class="card"><div class="num">${s.total_edges}</div><div class="lbl">总边数</div></div>` +
    `<div class="card"><div class="num">${data.character_appearances.length}</div><div class="lbl">角色数</div></div>` +
    `<div class="card"><div class="num">${data.chapter_stats.length}</div><div class="lbl">章节数</div></div>` +
  '</div>';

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

// 图查询
async function doQuery() {
  const project = document.getElementById('project-select').value;
  const q = document.getElementById('query-input').value.trim();
  if (!project || !q) { document.getElementById('query-result').innerHTML = '<div class="empty">请输入角色名</div>'; return; }
  const el = document.getElementById('query-result');
  el.innerHTML = '<div class="empty">搜索中...</div>';
  try {
    const r = await fetch(`/api/query?project=${encodeURIComponent(project)}&q=${encodeURIComponent(q)}`);
    const data = await r.json();
    if (data.nodes.length === 0) {
      el.innerHTML = `<div class="empty">${esc(data.summary)}</div>`;
      return;
    }
    let html = `<div style="font-size:11px;color:var(--fg-dim);margin-bottom:6px">${esc(data.summary)}</div>`;
    data.nodes.forEach(n => {
      html += `<div class="type-item"><span class="typ-name">${esc(n.name)}</span><span class="typ-val">${esc(n.label)}</span></div>`;
    });
    if (data.links.length > 0) {
      html += '<div style="font-size:10px;color:var(--fg-faint);margin-top:6px">关联边: '+data.links.length+' 条</div>';
      data.links.slice(0,20).forEach(l => {
        html += `<div style="font-size:10px;color:var(--fg-faint);padding:1px 0">#${l.source} --[${l.edge_type}]--> #${l.target}</div>`;
      });
    }
    el.innerHTML = html;
  } catch(e) {
    el.innerHTML = '<div class="empty">查询失败</div>';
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
