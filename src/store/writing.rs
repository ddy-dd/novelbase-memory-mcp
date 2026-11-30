//! Writing Context — 写作上下文集
//!
//! 一个 MCP 调用获取当前章节所有上下文：
//! - 角色信息（身份/性格/动机/命运）
//! - 待回收的伏笔
//! - 冲突/笔记
//! - 关联的故事线
//! - 出场地点

use super::StoreError;
use crate::models::{Node, NodeLabel, Properties};

/// 从 SQLite 行构造 Node
fn node_from_row(row: &rusqlite::Row) -> rusqlite::Result<Node> {
    let properties_str: String = row.get("properties")?;
    let properties = Properties::from_json(&properties_str)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let label_str: String = row.get("label")?;
    let label = NodeLabel::from_str(&label_str).ok_or_else(|| {
        rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("未知标签: {}", label_str),
        )))
    })?;
    Ok(Node {
        id: row.get("id")?,
        project: row.get("project")?,
        label,
        name: row.get("name")?,
        qualified_name: row.get("qualified_name")?,
        file_path: row.get("file_path")?,
        start_line: row.get("start_line")?,
        end_line: row.get("end_line")?,
        properties,
    })
}

/// 角色画像（用于写作上下文中）
#[derive(Debug, serde::Serialize, Clone)]
pub struct CharacterProfile {
    pub name: String,
    pub identity: String,
    pub personality: String,
    pub motivation: String,
    pub aliases: String,
    pub fate: String,
}

/// 伏笔条目
#[derive(Debug, serde::Serialize, Clone)]
pub struct ForeshadowEntry {
    pub name: String,
    pub description: String,
    pub status: String,
}

/// 章节上下文 — 写作时一键获取
#[derive(Debug, serde::Serialize)]
pub struct ChapterContext {
    pub chapter_name: String,
    pub characters: Vec<CharacterProfile>,
    pub locations: Vec<String>,
    pub active_foreshadows: Vec<ForeshadowEntry>,
    pub conflicts: Vec<String>,
    pub connected_plotlines: Vec<String>,
    pub recent_changes: String,
}

impl super::Store {
    /// 获取写作上下文 — 一键重建某章节的全貌
    pub fn get_writing_context(
        &self,
        project: &str,
        chapter_name: &str,
    ) -> Result<ChapterContext, StoreError> {
        let pattern = format!("%{}%", chapter_name);

        // 找章节节点
        let chapter = {
            let mut stmt = self.conn.prepare(
                "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
                 FROM nodes WHERE project = ?1 AND name LIKE ?2 AND label = 'Chapter' LIMIT 1"
            )?;
            let mut rows = stmt.query_map(rusqlite::params![project, pattern], node_from_row)?;
            rows.next()
                .transpose()?
                .ok_or_else(|| StoreError::Other(format!("未找到章节: {}", chapter_name)))?
        };

        // 出场角色（查询 APPEARS_IN 边 → source 节点）
        let mut characters = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT DISTINCT n.id, n.project, n.label, n.name, n.qualified_name,
                    n.file_path, n.start_line, n.end_line, n.properties
             FROM edges e JOIN nodes n ON e.source_id = n.id
             WHERE e.target_id = ?1 AND e.type = 'APPEARS_IN' AND n.project = ?2
               AND n.label = 'Character'
             ORDER BY n.name",
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![chapter.id, project], node_from_row)
            {
                for row in rows.flatten() {
                    characters.push(CharacterProfile {
                        name: row.name.clone(),
                        identity: row.properties.get_str("identity").unwrap_or("").to_string(),
                        personality: row
                            .properties
                            .get_str("personality")
                            .unwrap_or("")
                            .to_string(),
                        motivation: row
                            .properties
                            .get_str("motivation")
                            .unwrap_or("")
                            .to_string(),
                        aliases: row.properties.get_str("aliases").unwrap_or("").to_string(),
                        fate: row.properties.get_str("fate").unwrap_or("").to_string(),
                    });
                }
            }
        }

        // 出场地点
        let mut locations = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT DISTINCT n.name
             FROM edges e JOIN nodes n ON e.source_id = n.id
             WHERE e.target_id = ?1 AND e.type = 'APPEARS_IN' AND n.project = ?2 AND n.label = 'Location'
             ORDER BY n.name"
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![chapter.id, project], |row| row.get::<_, String>(0)) {
                locations = rows.collect::<rusqlite::Result<Vec<_>>>().unwrap_or_default();
            }
        }

        // 待回收伏笔（Note 节点 + foreshadow_status = pending）
        let mut active_foreshadows = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT DISTINCT n.name,
                    COALESCE(json_extract(n.properties, '$.description'), '') as desc,
                    COALESCE(json_extract(n.properties, '$.foreshadow_status'), 'pending') as status
             FROM edges e JOIN nodes n ON e.source_id = n.id
             WHERE e.target_id = ?1 AND n.project = ?2 AND n.label = 'Note'
               AND json_extract(n.properties, '$.foreshadow_status') = 'pending'
             ORDER BY n.name",
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![chapter.id, project], |row| {
                Ok(ForeshadowEntry {
                    name: row.get(0)?,
                    description: row.get::<_, String>(1)?,
                    status: row.get::<_, String>(2)?,
                })
            }) {
                for row in rows.flatten() {
                    active_foreshadows.push(row);
                }
            }
        }

        // 冲突/笔记（Note 中既非伏笔也非标签的）
        let mut conflicts = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT DISTINCT n.name FROM edges e JOIN nodes n ON e.source_id = n.id
             WHERE e.target_id = ?1 AND n.project = ?2 AND n.label = 'Note'
               AND (json_extract(n.properties, '$.foreshadow_status') IS NULL
                    OR json_extract(n.properties, '$.foreshadow_status') = '')
             ORDER BY n.name",
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![chapter.id, project], |row| {
                row.get::<_, String>(0)
            }) {
                conflicts = rows
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap_or_default();
            }
        }

        // 关联的故事线（PART_OF 边 → Plotline）
        let mut connected_plotlines = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT DISTINCT n.name
             FROM edges e JOIN nodes n ON e.target_id = n.id
             WHERE e.source_id = ?1 AND n.project = ?2 AND n.label = 'Plotline'
             ORDER BY n.name",
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![chapter.id, project], |row| {
                row.get::<_, String>(0)
            }) {
                connected_plotlines = rows
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap_or_default();
            }
        }

        let char_count = characters.len();
        let loc_count = locations.len();
        let fw_count = active_foreshadows.len();

        Ok(ChapterContext {
            chapter_name: chapter.name.clone(),
            characters,
            locations,
            active_foreshadows,
            conflicts,
            connected_plotlines,
            recent_changes: format!(
                "本章包含 {} 个角色, {} 个地点, {} 个活跃伏笔",
                char_count, loc_count, fw_count
            ),
        })
    }

    /// 获取文件的 git 变更（检测自某个 git ref 以来的变化）
    pub fn get_recent_changes(
        &self,
        project: &str,
        since_ref: &str,
    ) -> Result<Vec<serde_json::Value>, StoreError> {
        // 找到项目对应的目录
        let root_path = self
            .conn
            .query_row(
                "SELECT root_path FROM projects WHERE name = ?1",
                rusqlite::params![project],
                |row| row.get::<_, String>(0),
            )
            .unwrap_or_else(|_| ".".to_string());

        // 尝试多个可能的目录结构
        let candidates = vec![root_path.clone(), format!("{}/novelbase", root_path)];

        let mut results = Vec::new();
        for dir in &candidates {
            let p = std::path::Path::new(dir);
            if !p.exists() {
                continue;
            }
            if !p.join(".git").exists() {
                continue;
            }

            let output = std::process::Command::new("git")
                .args(["-C", dir, "diff", "--name-status", since_ref, "--", "*.md"])
                .output();

            if let Ok(output) = output {
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    for line in stdout.lines() {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        if let Some((status, file_path)) = line.split_once('\t') {
                            let status_label = match status {
                                "A" => "新增",
                                "M" => "修改",
                                "D" => "删除",
                                "R" => "重命名",
                                _ => status,
                            };
                            results.push(serde_json::json!({
                                "status": status,
                                "status_label": status_label,
                                "file_path": file_path,
                            }));
                        }
                    }
                    break; // 第一个成功的 git 命令
                }
            }
        }

        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Store;
    use crate::models::{Edge, EdgeType, Node, NodeLabel};

    #[test]
    fn test_writing_context() {
        let store = Store::open_memory().expect("打开内存数据库");
        store.ensure_project("novel").unwrap();

        let ch = store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Chapter,
                "第一章",
                "novel.第一章",
            ))
            .unwrap();
        let zs = store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Character,
                "张三",
                "novel.张三",
            ))
            .unwrap();
        let loc = store
            .upsert_node(&Node::new(
                "novel",
                NodeLabel::Location,
                "北京",
                "novel.北京",
            ))
            .unwrap();

        store
            .insert_edge(&Edge::new("novel", zs, ch, EdgeType::AppearsIn))
            .unwrap();
        store
            .insert_edge(&Edge::new("novel", loc, ch, EdgeType::AppearsIn))
            .unwrap();

        let ctx = store.get_writing_context("novel", "第一章").unwrap();
        assert_eq!(ctx.chapter_name, "第一章");
        assert_eq!(ctx.characters.len(), 1);
        assert_eq!(ctx.characters[0].name, "张三");
        assert_eq!(ctx.locations.len(), 1);
        assert_eq!(ctx.locations[0], "北京");
    }

    #[test]
    fn test_writing_context_not_found() {
        let store = Store::open_memory().expect("打开内存数据库");
        store.ensure_project("novel").unwrap();
        let result = store.get_writing_context("novel", "不存在的章节");
        assert!(result.is_err());
    }
}
