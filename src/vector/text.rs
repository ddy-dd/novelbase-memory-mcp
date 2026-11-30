//! 节点 → 可嵌入文本
//!
//! 语义检索的质量取决于“把节点的哪些信息送进模型”。
//! 这里把名称、类型和所有属性拼成一段中文描述，角色、地点、场景、章节、
//! 伏笔、冲突等节点都能被检索到。

use crate::models::{Node, NodeLabel};
use serde_json::Value;

/// 单条文本最多保留的字符数。过长的属性对检索收益有限，还会增加 token 成本。
const MAX_TEXT_CHARS: usize = 2000;

/// File / Project 是结构性节点，不参与语义检索。
pub fn is_embeddable(label: &NodeLabel) -> bool {
    !matches!(label, NodeLabel::Project | NodeLabel::File)
}

/// 把用户传入的标签转成 Milvus 中存储的规范形式（如 `character` → `Character`）。
pub fn canonical_label(label: &str) -> Option<String> {
    NodeLabel::from_str(label).map(|l| l.as_str().to_string())
}

/// 节点的来源（原著 / 续写）。旧数据没有该属性时使用默认值。
pub fn node_source(node: &Node, default_source: &str) -> String {
    node.properties
        .get_str("source")
        .filter(|s| !s.is_empty())
        .unwrap_or(default_source)
        .to_string()
}

/// 生成用于 embedding 的节点描述。
pub fn embedding_text(node: &Node) -> String {
    let mut parts = Vec::new();
    parts.push(node.name.clone());
    parts.push(node.label.cn_name().to_string());
    parts.push(node.label.as_str().to_string());

    if let Some(object) = node.properties.inner.as_object() {
        for (key, value) in object {
            // 行号对语义没有帮助，反而会引入噪声。
            if key == "source_line" {
                continue;
            }
            append_value(&mut parts, key, value);
        }
    }

    let text = parts
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("。");

    text.chars().take(MAX_TEXT_CHARS).collect()
}

fn append_value(parts: &mut Vec<String>, key: &str, value: &Value) {
    match value {
        Value::String(s) if !s.trim().is_empty() => {
            parts.push(format!("{key}: {s}"));
        }
        Value::Array(items) => {
            let values: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect();
            if !values.is_empty() {
                parts.push(format!("{key}: {}", values.join("、")));
            }
        }
        Value::Number(n) => parts.push(format!("{key}: {n}")),
        Value::Bool(true) => parts.push(key.to_string()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NodeLabel;

    fn character() -> Node {
        let mut node = Node::new("红楼梦", NodeLabel::Character, "林黛玉", "红楼梦.林黛玉");
        node.properties.insert("aliases", "颦儿、潇湘妃子");
        node.properties.insert("identity", "小姐");
        node.properties.insert("personality", "多愁善感");
        node.properties.insert("fate", "泪尽而逝");
        node.properties.insert("source", "original");
        node.properties.insert("source_line", 12);
        node
    }

    #[test]
    fn text_contains_name_and_properties() {
        let text = embedding_text(&character());
        assert!(text.contains("林黛玉"));
        assert!(text.contains("多愁善感"));
        assert!(text.contains("泪尽而逝"));
        assert!(text.contains("颦儿"));
        assert!(!text.contains("source_line"));
    }

    #[test]
    fn file_and_project_are_not_embeddable() {
        assert!(!is_embeddable(&NodeLabel::File));
        assert!(!is_embeddable(&NodeLabel::Project));
        assert!(is_embeddable(&NodeLabel::Character));
        assert!(is_embeddable(&NodeLabel::Note));
    }

    #[test]
    fn text_is_truncated_by_chars() {
        let mut node = Node::new("p", NodeLabel::Location, "地点", "p.地点");
        node.properties
            .insert("description", "长".repeat(MAX_TEXT_CHARS * 2));
        assert_eq!(embedding_text(&node).chars().count(), MAX_TEXT_CHARS);
    }

    #[test]
    fn label_is_canonicalized() {
        assert_eq!(canonical_label("character").as_deref(), Some("Character"));
        assert_eq!(canonical_label("Note").as_deref(), Some("Note"));
        assert!(canonical_label("unknown").is_none());
    }
}
