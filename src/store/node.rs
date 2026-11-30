use crate::models::{Node, NodeLabel, Properties};

/// 从 SQLite 行数据构造 Node
///
/// 💡 query_map 要求行处理函数返回 `rusqlite::Result<Node>`
///    即错误类型必须是 `rusqlite::Error`，不能是自定义的 `StoreError`
///
/// 那非 SQLite 的错误怎么办？
/// - JSON 解析失败 → ToSqlConversionFailure 包一下
/// - 未知标签 → 同理包一下
fn row_2_node(row: &rusqlite::Row) -> rusqlite::Result<Node> {
    let properties_str: String = row.get("properties")?;
    let properties = Properties::from_json(&properties_str)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;

    // 💡 注意列名是 "label" 不是 "labels"——schema.sql 里定义的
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

impl super::Store {
    //插入或更新节点
    ///
    /// 💡 冲突时的行为（C 版取经）：
    ///    - name: 更新（可能有更完整的名字）
    ///    - label/file_path/行号: 保留旧的（首次写入优先）
    ///    - properties: json_patch 合并（两章的数据都保留）
    pub fn upsert_node(&self, node: &Node) -> Result<i64, super::StoreError> {
        // 💡 RETURNING id 一次 SQL 完成插入/更新 + 返回 ID
        //    比 execute + SELECT 两次查询更高效
        let id: i64 = self.conn.query_row(
            "INSERT INTO nodes (project, label, name, qualified_name, file_path, start_line, end_line, properties)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
               ON CONFLICT(project, qualified_name) DO UPDATE SET
                   name = excluded.name,
                   label = COALESCE(NULLIF(excluded.label, ''), nodes.label),
                   file_path = COALESCE(excluded.file_path, nodes.file_path),
                   start_line = COALESCE(excluded.start_line, nodes.start_line),
                   end_line = COALESCE(excluded.end_line, nodes.end_line),
                   properties = json_patch(nodes.properties, excluded.properties)
               RETURNING id",
            rusqlite::params![
                  node.project,
                  node.label.as_str(),
                  node.name,
                  node.qualified_name,
                  node.file_path,
                  node.start_line,
                  node.end_line,
                  node.properties.to_json(),
              ],
            |row| row.get::<_, i64>(0),
        )?;

        // 同步 FTS 全文搜索索引
        // 💡 trigram tokenizer 会自动把中文拆成重叠三字组
        //    "张三" → 可以搜 "张"、"三"、"张三"
        self.conn.execute(
            "INSERT OR REPLACE INTO nodes_fts(rowid, name, qualified_name, label, file_path, project)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![id, node.name, node.qualified_name, node.label.as_str(), node.file_path, node.project],
        )?;

        Ok(id)
    }

    //按qn查找节点
    pub fn find_node_by_qn(
        &self,
        project: &str,
        qn: &str,
    ) -> Result<Option<Node>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
               FROM nodes WHERE project = ?1 AND qualified_name = ?2",
        )?;

        let mut rows = stmt.query_map(rusqlite::params![project, qn], row_2_node)?;
        let node = rows.next().transpose()?;
        Ok(node)
    }

    //按id查找
    pub fn find_node_by_id(&self, id: i64) -> Result<Option<Node>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
               FROM nodes WHERE id = ?1",
        )?;

        let mut rows = stmt.query_map(rusqlite::params![id], row_2_node)?;
        let node = rows.next().transpose()?;
        Ok(node)
    }

    //按标签查找
    pub fn find_nodes_by_label(
        &self,
        project: &str,
        label: NodeLabel,
    ) -> Result<Vec<Node>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
               FROM nodes WHERE project = ?1 AND label = ?2
               ORDER BY name",
        )?;

        let rows = stmt.query_map(rusqlite::params![project, label.as_str()], row_2_node)?;

        // 💡 collect() 收集迭代器到 Vec
        //    但 rows 是 Result 的迭代器，collect 还需要处理错误
        //    用 collect::<Result<Vec<_>, _>>() 这种"魔术"写法
        // 💡 collect 到这里是 Result<Vec<Node>, rusqlite::Error>
        //    用 ? 自动转成 StoreError（thiserror 的 #[from] 处理了转换）
        let nodes: Vec<Node> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(nodes)
    }

    /// 查找需要写入 Milvus 的节点（排除 File / Project 结构性节点）。
    pub fn find_nodes_for_embedding(&self, project: &str) -> Result<Vec<Node>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
               FROM nodes
              WHERE project = ?1 AND label NOT IN ('File', 'Project')
              ORDER BY id",
        )?;
        let rows = stmt.query_map(rusqlite::params![project], row_2_node)?;
        let nodes: Vec<Node> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(nodes)
    }

    /// 项目中所有应存在于 Milvus 的节点 ID。用于清理孤儿向量。
    pub fn find_embedding_node_ids(&self, project: &str) -> Result<Vec<i64>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM nodes
              WHERE project = ?1 AND label NOT IN ('File', 'Project')
              ORDER BY id",
        )?;
        let rows = stmt.query_map(rusqlite::params![project], |row| row.get(0))?;
        let ids: Vec<i64> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids)
    }

    /// 按一组 ID 批量读取节点（语义检索结果回填详情用）。
    pub fn find_nodes_by_ids(
        &self,
        project: &str,
        ids: &[i64],
    ) -> Result<Vec<Node>, super::StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
               FROM nodes
              WHERE project = ?1 AND id IN ({placeholders})
              ORDER BY name"
        );
        let mut stmt = self.conn.prepare(&sql)?;

        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::with_capacity(ids.len() + 1);
        params.push(Box::new(project.to_string()));
        for id in ids {
            params.push(Box::new(*id));
        }
        let refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let rows = stmt.query_map(refs.as_slice(), row_2_node)?;
        let nodes: Vec<Node> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(nodes)
    }

    /// 按名字模糊搜索节点（LIKE 查询）
    ///
    /// 💡 SQL 的 LIKE + % 通配符
    ///    查询 "三" → 匹配 "张三"、"三体"、"三个火枪手"
    ///    对应 search 命令的 query 参数
    pub fn find_nodes_by_name(
        &self,
        project: &str,
        name_pattern: &str,
    ) -> Result<Vec<Node>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project, label, name, qualified_name, file_path, start_line, end_line, properties
             FROM nodes WHERE project = ?1 AND name LIKE ?2
             ORDER BY name",
        )?;

        // 把 "张三" 变成 "%张三%"——SQL 的 LIKE 通配符
        let pattern = format!("%{}%", name_pattern);
        let rows = stmt.query_map(rusqlite::params![project, pattern], row_2_node)?;
        let nodes: Vec<Node> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(nodes)
    }

    /// FTS5 全文搜索
    ///
    /// 💡 unicode61 tokenizer 把中文每个字当独立 token
    ///    搜 "三" → 用 MATCH '三*' → 匹配 "张三"、"第三章"
    ///    搜 "张三" → 用 MATCH '张三*' → 优先匹配精确开头
    ///
    ///    比 LIKE %xxx% 搜索更智能：
    ///    - 按相关度排序（BM25 算法），匹配度高的在前
    ///    - 全文索引速度更快（不用全表扫描）
    pub fn search_fts(&self, project: &str, query: &str) -> Result<Vec<Node>, super::StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.project, n.label, n.name, n.qualified_name,
                    n.file_path, n.start_line, n.end_line, n.properties
             FROM nodes n
             JOIN nodes_fts fts ON n.id = fts.rowid
             WHERE nodes_fts MATCH ?1 AND n.project = ?2
             ORDER BY rank
             LIMIT 30",
        )?;

        // FTS5 需要 * 后缀做前缀匹配
        // "三" → "三*" 匹配所有以"三"开头的 token（含"张三"中的"三"）
        // "张三" → "张三*" 优先匹配"张三"开头的
        let fts_query = format!("{}*", query);
        let rows = stmt.query_map(rusqlite::params![fts_query, project], row_2_node)?;
        let nodes: Vec<Node> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(nodes)
    }

    /// 删除节点（同时清理 FTS 索引）
    pub fn delete_node(&self, id: i64) -> Result<bool, super::StoreError> {
        // 先删 FTS 索引，再删数据
        self.conn.execute(
            "DELETE FROM nodes_fts WHERE rowid = ?1",
            rusqlite::params![id],
        )?;
        let affected = self
            .conn
            .execute("DELETE FROM nodes WHERE id = ?1", rusqlite::params![id])?;
        Ok(affected > 0) // 如果影响了 0 行，说明没找到
    }
}

#[cfg(test)]
mod tests {
    use super::super::Store;
    use crate::models::{Node, NodeLabel};

    #[test]
    fn test_upsert_and_find_by_qn() {
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("test_project").unwrap();

        let node = Node::new(
            "test_project",
            NodeLabel::Character,
            "张三",
            "test_project.张三",
        );
        let id = store.upsert_node(&node).expect("插入节点");

        let found = store
            .find_node_by_qn("test_project", "test_project.张三")
            .expect("查询应该成功")
            .expect("应该找到节点");

        assert_eq!(found.name, "张三");
        assert_eq!(found.label, NodeLabel::Character);
        assert_eq!(found.id, id);
    }

    #[test]
    fn test_find_nonexistent() {
        let store = Store::open_memory().expect("创建内存数据库");

        let result = store
            .find_node_by_qn("test_project", "不存在的")
            .expect("查询应该成功");

        assert!(result.is_none());
    }

    #[test]
    fn test_find_by_label() {
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("p1").unwrap();

        // 插入两个角色和一个地点
        store
            .upsert_node(&Node::new("p1", NodeLabel::Character, "张三", "p1.张三"))
            .unwrap();
        store
            .upsert_node(&Node::new("p1", NodeLabel::Character, "李四", "p1.李四"))
            .unwrap();
        store
            .upsert_node(&Node::new("p1", NodeLabel::Location, "北京", "p1.北京"))
            .unwrap();

        let chars = store
            .find_nodes_by_label("p1", NodeLabel::Character)
            .expect("查询角色");

        assert_eq!(chars.len(), 2);
        assert!(chars.iter().any(|n| n.name == "张三"));
        assert!(chars.iter().any(|n| n.name == "李四"));
    }

    #[test]
    fn test_upsert_updates_existing() {
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("p1").unwrap();

        store
            .upsert_node(&Node::new("p1", NodeLabel::Character, "张三", "p1.张三"))
            .unwrap();

        // 改名字再插入（same qualified_name = 更新）
        let mut node = Node::new("p1", NodeLabel::Character, "张三（改）", "p1.张三");
        node.properties.insert("alias", "小张");
        store.upsert_node(&node).unwrap();

        let found = store
            .find_node_by_qn("p1", "p1.张三")
            .expect("查询成功")
            .expect("应该存在");

        assert_eq!(found.name, "张三（改）");
        assert_eq!(found.properties.get_str("alias"), Some("小张"));
    }

    #[test]
    fn test_upsert_merges_properties() {
        // 验证 json_patch 合并：两次插入同一个节点，属性应该合并不覆盖
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("p1").unwrap();

        let mut node1 = Node::new("p1", NodeLabel::Character, "张三", "p1.张三");
        node1.properties.insert("appearance", "高大");
        store.upsert_node(&node1).unwrap();

        let mut node2 = Node::new("p1", NodeLabel::Character, "张三", "p1.张三");
        node2.properties.insert("personality", "勇敢");
        store.upsert_node(&node2).unwrap();

        let found = store
            .find_node_by_qn("p1", "p1.张三")
            .expect("查询成功")
            .expect("应该存在");

        // 第一次的属性被保留了
        assert_eq!(found.properties.get_str("appearance"), Some("高大"));
        // 第二次的属性也合并进来了
        assert_eq!(found.properties.get_str("personality"), Some("勇敢"));
    }

    #[test]
    fn test_delete_node() {
        let store = Store::open_memory().expect("创建内存数据库");
        store.ensure_project("p1").unwrap();
        let id = store
            .upsert_node(&Node::new("p1", NodeLabel::Character, "张三", "p1.张三"))
            .unwrap();

        assert!(store.delete_node(id).expect("删除应该成功"));
        assert!(store.find_node_by_id(id).expect("查询成功").is_none());
        // 删不存在的节点返回 false
        assert!(!store
            .delete_node(999)
            .expect("删除不存在节点应该返回 false"));
    }
}
