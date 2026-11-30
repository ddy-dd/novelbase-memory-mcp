//! .novelignore — 小说项目的忽略文件
//!
//! 从项目根目录读取 .novelignore，用 gitignore-style 模式匹配跳过文件。
//! 放在 discover pass 之前执行，匹配的文件不会被导入。
//!
//! # 语法
//! - `#` 开头的行是注释
//! - 空行跳过
//! - `*` 匹配任意字符（不含 `/`）
//! - `?` 匹配单个字符
//! - 匹配成功则跳过该文件

use std::path::Path;

/// 忽略规则
pub struct NovelIgnore {
    patterns: Vec<IgnorePattern>,
}

struct IgnorePattern {
    /// 原始模式字符串（如 "*.bak"、"草稿/"）
    raw: String,
    /// 是否取反（! 开头）
    negated: bool,
}

impl NovelIgnore {
    /// 从项目根目录读取 .novelignore
    pub fn from_root(root: &Path) -> Self {
        let ignore_path = root.join(".novelignore");
        if !ignore_path.exists() {
            return Self { patterns: vec![] };
        }

        let content = match std::fs::read_to_string(&ignore_path) {
            Ok(c) => c,
            Err(_) => return Self { patterns: vec![] },
        };

        let patterns: Vec<IgnorePattern> = content
            .lines()
            .filter(|l| {
                let trimmed = l.trim();
                !trimmed.is_empty() && !trimmed.starts_with('#')
            })
            .map(|l| {
                let trimmed = l.trim();
                if let Some(rest) = trimmed.strip_prefix('!') {
                    IgnorePattern {
                        raw: rest.to_string(),
                        negated: true,
                    }
                } else {
                    IgnorePattern {
                        raw: trimmed.to_string(),
                        negated: false,
                    }
                }
            })
            .collect();

        if patterns.is_empty() {
            return Self { patterns: vec![] };
        }
        println!("  .novelignore 已加载 ({} 条规则)", patterns.len());
        Self { patterns }
    }

    /// 判断相对路径是否被忽略
    ///
    /// 匹配逻辑（gitignore 风格）：
    /// - 最后一个匹配的模式决定结果
    /// - 没有匹配 = 不忽略
    pub fn is_ignored(&self, rel_path: &str) -> bool {
        if self.patterns.is_empty() {
            return false;
        }

        let mut ignored = false;
        for p in &self.patterns {
            if self::match_pattern(rel_path, &p.raw) {
                ignored = !p.negated;
            }
        }
        ignored
    }
}

/// 简单 glob 匹配（支持 * 和 ?）
fn match_pattern(path: &str, pattern: &str) -> bool {
    let pat = pattern.strip_suffix('/').unwrap_or(pattern);
    let path_lower = path.to_lowercase();
    let pat_lower = pat.to_lowercase();

    // 精确匹配
    if path_lower == pat_lower {
        return true;
    }

    // 目录匹配：如果 pattern 不含 /，匹配路径中的任意段
    if !pat_lower.contains('/') {
        // 匹配末尾段: "草稿/第一章.md".ends_with("第一章.md") → 检查是否以 "/草稿" 结尾或者就是 "草稿"
        if path_lower == pat_lower || path_lower.ends_with(&format!("/{}", pat_lower)) {
            return true;
        }
        // 匹配中间段: 按 / 分割后检查
        for segment in path_lower.split('/') {
            if segment == pat_lower {
                return true;
            }
        }
    }

    // 路径前缀匹配：如果 path 以 pat/ 开头
    if path_lower.starts_with(&format!("{}/", pat_lower)) {
        return true;
    }

    // 通配符匹配
    if pat_lower.contains('*') || pat_lower.contains('?') {
        return wildcard_match(&path_lower, &pat_lower);
    }

    false
}

/// 通配符匹配（* = 任意字符, ? = 单个字符）
fn wildcard_match(path: &str, pattern: &str) -> bool {
    let pat_chars: Vec<char> = pattern.chars().collect();
    let path_chars: Vec<char> = path.chars().collect();
    wildcard_recursive(&path_chars, &pat_chars, 0, 0)
}

fn wildcard_recursive(path: &[char], pat: &[char], pi: usize, pp: usize) -> bool {
    if pp == pat.len() {
        return pi == path.len();
    }

    if pat[pp] == '*' {
        // * 可以匹配 0 到多个字符（但不跨 /）
        let mut i = pi;
        while i <= path.len() && (i == pi || (i > 0 && path[i - 1] != '/')) {
            if wildcard_recursive(path, pat, i, pp + 1) {
                return true;
            }
            if i < path.len() && path[i] == '/' {
                break;
            }
            i += 1;
        }
        false
    } else if pi < path.len() && (pat[pp] == '?' || pat[pp] == path[pi]) {
        wildcard_recursive(path, pat, pi + 1, pp + 1)
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_ignore() {
        let ig = NovelIgnore { patterns: vec![] };
        assert!(!ig.is_ignored("第一章.md"));
    }

    #[test]
    fn test_ignore_extension() {
        let ig = NovelIgnore {
            patterns: vec![IgnorePattern {
                raw: "*.bak".to_string(),
                negated: false,
            }],
        };
        assert!(ig.is_ignored("chapter.bak"));
        assert!(!ig.is_ignored("chapter.md"));
    }

    #[test]
    fn test_ignore_directory() {
        let ig = NovelIgnore {
            patterns: vec![IgnorePattern {
                raw: "草稿".to_string(),
                negated: false,
            }],
        };
        assert!(ig.is_ignored("草稿"));
        assert!(ig.is_ignored("草稿/第一章.md"));
    }

    #[test]
    fn test_negation() {
        let ig = NovelIgnore {
            patterns: vec![
                IgnorePattern {
                    raw: "*.md".to_string(),
                    negated: false,
                },
                IgnorePattern {
                    raw: "重要.md".to_string(),
                    negated: true,
                },
            ],
        };
        assert!(!ig.is_ignored("重要.md"));
        assert!(ig.is_ignored("普通.md"));
    }

    #[test]
    fn test_wildcard() {
        assert!(match_pattern("草稿/ch1.md", "草稿/*"));
        assert!(!match_pattern("正式/ch1.md", "草稿/*"));
    }
}
