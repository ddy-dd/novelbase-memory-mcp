//! DiscoverPass — 发现项目中的小说文件
//!
//! 扫描项目目录，找到所有 .md 文件，计算 hash 对比是否已处理。
//! 没变化的文件跳过（增量导入），新增或修改过的才创建 File 节点。
//! 读取 .novelignore 文件，匹配规则的文件被跳过。
//!
//! # 学习重点
//! - 为 struct 实现 trait（impl PipelinePass for DiscoverPass）
//! - std::fs::read_dir — 遍历目录
//! - 文件 hash 计算 + 增量检查
//! - .novelignore 忽略规则匹配

use crate::models::{Node, NodeLabel};
use crate::pipeline::novelignore::NovelIgnore;
use crate::pipeline::{Context, PipelineError, PipelinePass};
use crate::store::file_hashes::FileHash;
use rayon::prelude::*;
use std::path::Path;

/// 待处理的文件条目
struct MdEntry {
    file_name: String,
    rel_str: String,
    file_path: std::path::PathBuf,
}

/// 文件发现 pass
///
/// 扫描项目目录，找到 .md 文件，对比 file_hashes 表跳过未修改的
/// 读取 .novelignore 跳过草稿/废弃目录
///
/// 🔥 并行优化：文件哈希计算用 rayon par_iter 并行执行
///    - Phase 1（串行）：收集文件路径
///    - Phase 2（并行）：计算 SHA-256（纯 I/O，线程安全）
///    - Phase 3（串行）：对比数据库 + 创建节点
pub struct DiscoverPass;

impl PipelinePass for DiscoverPass {
    fn name(&self) -> &'static str {
        "discover"
    }

    fn run(&self, ctx: &mut Context) -> Result<(), PipelineError> {
        let path = ctx.repo_path;
        println!("  扫描目录: {}", path);

        // 读取 .novelignore 忽略规则
        let repo_root = Path::new(ctx.repo_path);
        let ignore = NovelIgnore::from_root(repo_root);
        let mut ignored_count = 0;

        // ═══════ Phase 1: 收集文件路径（串行） ═══════
        let entries = std::fs::read_dir(path)?;
        let mut md_files: Vec<MdEntry> = Vec::new();

        for entry in entries {
            let entry = entry?;
            let file_path = entry.path();

            // 只处理 .md 文件
            if file_path.extension().map(|e| e == "md").unwrap_or(false) {
                ctx.files_scanned += 1;
                let file_name = file_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown")
                    .to_string();
                let rel_path = file_path.strip_prefix(path).unwrap_or(&file_path);
                let rel_str = rel_path.to_string_lossy().to_string();

                // 检查 .novelignore
                if ignore.is_ignored(&rel_str) {
                    ignored_count += 1;
                    continue;
                }

                md_files.push(MdEntry {
                    file_name,
                    rel_str,
                    file_path,
                });
            }
        }

        // ═══════ Phase 2: 并行计算文件哈希 ═══════
        let project = ctx.project_name.to_string();
        let hash_results: Vec<Option<(FileHash, String)>> = md_files
            .par_iter()
            .map(|f| {
                let qn = format!("{}.{}", project, f.rel_str);
                FileHash::compute(&project, &f.rel_str, &f.file_path)
                    .ok()
                    .map(|hash| (hash, qn))
            })
            .collect();

        // ═══════ Phase 3: 串行处理结果（需要访问 Store） ═══════
        let mut new_count = 0;
        let mut skip_count = 0;

        for (md_file, hash_res) in md_files.iter().zip(hash_results.iter()) {
            match hash_res {
                Some((hash, qn)) => {
                    // 从数据库查这个文件的旧 hash
                    let existing = ctx
                        .store
                        .get_file_hash(ctx.project_name, &md_file.rel_str)?;
                    if let Some(old) = existing {
                        if old.sha256 == hash.sha256 {
                            if ctx.is_incremental {
                                // 增量模式：完全跳过没变化的文件
                                skip_count += 1;
                                continue;
                            }
                            // 全量模式：保留旧行为，创建一个 File 节点
                            let mut node = Node::new(
                                ctx.project_name,
                                NodeLabel::File,
                                &md_file.file_name,
                                qn,
                            )
                            .with_file(&md_file.rel_str);
                            node.properties.insert("source", ctx.source);
                            ctx.graph.upsert_node(node);
                            skip_count += 1;
                            continue;
                        }
                    }

                    // 新文件或已修改 → 创建节点，更新 hash 记录
                    let mut node =
                        Node::new(ctx.project_name, NodeLabel::File, &md_file.file_name, qn)
                            .with_file(&md_file.rel_str);
                    node.properties.insert("source", ctx.source);
                    let id = ctx.graph.upsert_node(node);
                    ctx.store.upsert_file_hash(hash)?;
                    new_count += 1;
                    // 记录这个文件有变动（后续需要清理旧边 + 重新解析）
                    ctx.changed_file_qns.push(qn.clone());
                    println!("  新/修改: {} (ID: {})", md_file.file_name, id);
                }
                None => {
                    // 文件读不了就跳过（可能是权限问题）
                    println!("  跳过文件 {}: 无法读取", md_file.file_name);
                }
            }
        }

        println!(
            "  结果: {} 个新文件, {} 个跳过, {} 个被忽略",
            new_count, skip_count, ignored_count
        );
        Ok(())
    }
}
