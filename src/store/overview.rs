//! Overview — 故事全景概览查询
//!
//! 对齐 C 版 get_architecture，但面向小说领域。
//! 返回角色数/地点数/章节数/伏笔状态/边类型分布等。

use super::StoreError;

/// 标签计数
#[derive(Debug, serde::Serialize)]
pub struct LabelCount {
    pub label: String,
    pub cn_name: String,
    pub count: i64,
}

/// 角色出场统计
#[derive(Debug, serde::Serialize)]
pub struct CharAppearance {
    pub name: String,
    pub appearances: i64,
}

/// 故事概览
#[derive(Debug, serde::Serialize)]
pub struct StoryOverview {
    pub total_nodes: i64,
    pub total_edges: i64,
    pub node_type_counts: Vec<LabelCount>,
    pub edge_type_counts: Vec<LabelCount>,
    pub pending_foreshadows: i64,
    pub resolved_foreshadows: i64,
    pub top_characters: Vec<CharAppearance>,
    pub active_plotlines: Vec<String>,
    pub chapter_count: i64,
    pub scene_count: i64,
    pub location_count: i64,
}

impl super::Store {
    /// 获取故事全景概览
    pub fn get_story_overview(&self, project: &str) -> Result<StoryOverview, StoreError> {
        let total_nodes = self.count_nodes(project).unwrap_or(0);
        let total_edges = self.count_edges(project).unwrap_or(0);

        // 节点类型分布
        let mut node_type_counts = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT label, COUNT(*) as cnt FROM nodes WHERE project = ?1 GROUP BY label ORDER BY cnt DESC"
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![project], |row| {
                let label: String = row.get(0)?;
                let count: i64 = row.get(1)?;
                let cn = crate::models::NodeLabel::from_str(&label)
                    .map(|l| l.cn_name().to_string())
                    .unwrap_or_else(|| label.clone());
                Ok(LabelCount { label, cn_name: cn, count })
            }) {
                node_type_counts = rows.collect::<rusqlite::Result<Vec<_>>>().unwrap_or_default();
            }
        }

        // 边类型分布
        let mut edge_type_counts = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT type, COUNT(*) as cnt FROM edges WHERE project = ?1 GROUP BY type ORDER BY cnt DESC"
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![project], |row| {
                let label: String = row.get(0)?;
                let count: i64 = row.get(1)?;
                let cn = crate::models::EdgeType::from_str(&label)
                    .map(|l| l.cn_name().to_string())
                    .unwrap_or_else(|| label.clone());
                Ok(LabelCount { label, cn_name: cn, count })
            }) {
                edge_type_counts = rows.collect::<rusqlite::Result<Vec<_>>>().unwrap_or_default();
            }
        }

        // 伏笔状态
        let pending_foreshadows = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM nodes WHERE project = ?1 AND label = 'Note'
             AND json_extract(properties, '$.foreshadow_status') = 'pending'",
                rusqlite::params![project],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0);

        let resolved_foreshadows = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM nodes WHERE project = ?1 AND label = 'Note'
             AND json_extract(properties, '$.foreshadow_status') = 'resolved'",
                rusqlite::params![project],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0);

        // 角色出场排行 Top10
        let mut top_characters = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT n.name, COUNT(e.id) as apps FROM nodes n
             LEFT JOIN edges e ON e.source_id = n.id AND e.type = 'APPEARS_IN'
             WHERE n.project = ?1 AND n.label = 'Character'
             GROUP BY n.id ORDER BY apps DESC LIMIT 10",
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![project], |row| {
                Ok(CharAppearance {
                    name: row.get(0)?,
                    appearances: row.get(1)?,
                })
            }) {
                top_characters = rows
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap_or_default();
            }
        }

        // 活跃故事线
        let mut active_plotlines = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT name FROM nodes WHERE project = ?1 AND label = 'Plotline' ORDER BY name",
        ) {
            if let Ok(rows) =
                stmt.query_map(rusqlite::params![project], |row| row.get::<_, String>(0))
            {
                active_plotlines = rows
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap_or_default();
            }
        }

        // 章节/场景数
        let chapter_count = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM nodes WHERE project = ?1 AND label = 'Chapter'",
                rusqlite::params![project],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0);

        let scene_count = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM nodes WHERE project = ?1 AND label = 'Scene'",
                rusqlite::params![project],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0);

        let location_count = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM nodes WHERE project = ?1 AND label = 'Location'",
                rusqlite::params![project],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0);

        Ok(StoryOverview {
            total_nodes,
            total_edges,
            node_type_counts,
            edge_type_counts,
            pending_foreshadows,
            resolved_foreshadows,
            top_characters,
            active_plotlines,
            chapter_count,
            scene_count,
            location_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Store;
    use crate::models::{Edge, EdgeType, Node, NodeLabel};

    #[test]
    fn test_story_overview() {
        let store = Store::open_memory().expect("打开内存数据库");
        store.ensure_project("novel").unwrap();

        let a = store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Character,
                "张三",
                "novel.张三",
            ))
            .unwrap();
        let b = store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Character,
                "李四",
                "novel.李四",
            ))
            .unwrap();
        store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Location,
                "北京",
                "novel.北京",
            ))
            .unwrap();
        store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Chapter,
                "第一章",
                "novel.第一章",
            ))
            .unwrap();
        store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Plotline,
                "主线",
                "novel.主线",
            ))
            .unwrap();

        let ch = store
            .find_node_by_qn("novel", "novel.第一章")
            .unwrap()
            .unwrap();
        store
            .insert_edge(&Edge::new("novel", a, ch.id, EdgeType::AppearsIn))
            .unwrap();
        store
            .insert_edge(&Edge::new("novel", b, ch.id, EdgeType::AppearsIn))
            .unwrap();

        let overview = store.get_story_overview("novel").unwrap();
        assert_eq!(overview.total_nodes, 5);
        assert_eq!(overview.chapter_count, 1);
        assert_eq!(overview.location_count, 1);
        assert_eq!(overview.active_plotlines.len(), 1);
        assert_eq!(overview.active_plotlines[0], "主线");
        assert!(overview.top_characters.iter().any(|c| c.name == "张三"));
    }
}
