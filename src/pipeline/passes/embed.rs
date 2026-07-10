//! EmbeddingPass — 生成节点向量（语义搜索）
//!
//! 对齐 C 版：
//!   1. TextEmbedding（fastembed）生成 f32 向量
//!   2. int8 量化压缩后存入 node_vectors 表
//!   3. 后续查询时先用 cbm_cosine_i8 SQL 函数预过滤
//!      再用 min_cosine_score 多关键词重排序
//!
//! 🔥 批量优化：一次性收集所有文本 → 一次模型调用
//!    之前是一个节点一次 model.embed() 调用，改成批量后
//!    模型能利用 batch 并行加速，快 N 倍（N = 节点数）

use crate::pipeline::{Context, PipelinePass, PipelineError};
use crate::store::vectors;
use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};

pub struct EmbeddingPass;

impl PipelinePass for EmbeddingPass {
    fn name(&self) -> &'static str {
        "embedding"
    }

    fn run(&self, ctx: &mut Context) -> Result<(), PipelineError> {
        // 收集需要生成向量的节点
        let nodes: Vec<_> = ctx
            .graph
            .find_by_label(crate::models::NodeLabel::Character)
            .into_iter()
            .chain(ctx.graph.find_by_label(crate::models::NodeLabel::Location))
            .cloned()
            .collect();

        if nodes.is_empty() {
            println!("  Embedding: 无节点");
            return Ok(());
        }

        // 构建批量输入文本
        let mut batch: Vec<(i64, String)> = Vec::new(); // (node_id, text)
        for node in &nodes {
            let text = if node.label == crate::models::NodeLabel::Character {
                format!(
                    "{}。{}。{}。{}。{}",
                    node.name,
                    node.properties.get_str("identity").unwrap_or(""),
                    node.properties.get_str("personality").unwrap_or(""),
                    node.properties.get_str("motivation").unwrap_or(""),
                    node.properties.get_str("fate").unwrap_or(""),
                )
            } else {
                format!(
                    "{}。{}",
                    node.name,
                    node.properties.get_str("description").unwrap_or("")
                )
            };

            if !text.trim().is_empty() {
                batch.push((node.id, text));
            }
        }

        if batch.is_empty() {
            return Ok(());
        }

        println!("  Embedding: 初始化模型（首次运行自动下载 ~30MB）...");

        let model = match TextEmbedding::try_new(
            InitOptions::new(EmbeddingModel::BGESmallZHV15)
                .with_show_download_progress(true),
        ) {
            Ok(m) => m,
            Err(e) => {
                println!("  跳过 EmbeddingPass（模型下载失败，需要网络）: {}", e);
                return Ok(());
            }
        };

        // 🔥 批量嵌入：一次模型调用处理所有文本
        let project = nodes[0].project.clone();
        let text_list: Vec<&str> = batch.iter().map(|(_, t)| t.as_str()).collect();
        let batch_size = text_list.len();
        println!("  Embedding: 批量生成 {} 个向量...", batch_size);

        match model.embed(text_list, Some(batch_size.max(1))) {
            Ok(embeddings) => {
                for ((node_id, _), embedding) in batch.iter().zip(embeddings.iter()) {
                    if let Err(e) = ctx.store.upsert_node_vector(*node_id, &project, embedding) {
                        eprintln!("  存储失败 node {}: {}", node_id, e);
                    }
                }
                println!("  Embedding: 完成 {} 个向量（{} 维，int8 量化）", embeddings.len(), vectors::VEC_DIM);
            }
            Err(e) => {
                eprintln!("  批量嵌入失败: {}", e);
            }
        }

        Ok(())
    }
}
