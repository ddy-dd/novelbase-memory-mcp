//! 文件监听器 — 监控小说目录，.md 文件变更时自动重索引
//!
//! 对应 codebase 的 watcher 模块，但简化版：
//! - 使用 notify crate 监听文件系统事件
//! - .md 文件修改/新增时触发重索引
//! - 防抖：连续变更只触发一次导入

use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::Path;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

/// 文件变更事件
pub struct NovelWatcher;

impl NovelWatcher {
    /// 启动文件监听（在后台线程运行）
    ///
    /// `repo_path`: 监听的小说目录
    /// `callback`: 触发变更时的回调（参数是变动的文件名）
    /// `cancel`: 用于停止监听的标志
    pub fn start<F>(
        repo_path: &str,
        callback: F,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<()>
    where
        F: Fn(&str) + Send + 'static,
    {
        let path = Path::new(repo_path);
        if !path.exists() {
            println!("  监听目录不存在: {}", repo_path);
            return Ok(());
        }

        let (tx, rx) = mpsc::channel::<Result<Event, notify::Error>>();

        // 创建文件系统监听器
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })?;

        watcher.watch(path, RecursiveMode::Recursive)?;
        println!("👀 文件监听已启动: {}", repo_path);

        // 防抖：收集短时间内的变更，只触发一次导入
        let mut pending: Option<String> = None;
        let mut last_trigger = std::time::Instant::now();

        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                println!("👀 文件监听已停止");
                break;
            }

            // 非阻塞检查：有事件就收集，没有就等 500ms
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Ok(event)) => {
                    // 只关注 .md 文件的修改/新增
                    let is_md = event.paths.iter().any(|p| {
                        p.extension().and_then(|e| e.to_str()) == Some("md")
                    });
                    if !is_md {
                        continue;
                    }
                    let is_modify = matches!(
                        event.kind,
                        EventKind::Modify(_) | EventKind::Create(_)
                    );
                    if !is_modify {
                        continue;
                    }

                    // 记录有变更
                    if let Some(p) = event.paths.first() {
                        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                            pending = Some(name.to_string());
                            last_trigger = std::time::Instant::now();
                            print!("  📝 检测到变更: {} ", name);
                        }
                    }
                }
                Ok(Err(e)) => {
                    println!("  ⚠️ 监听错误: {}", e);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // 超时 = 没有新事件
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    println!("  ⚠️ 监听通道断开");
                    break;
                }
            }

            // 防抖触发：如果有待处理的变更且超过 2 秒没有新事件
            if pending.is_some() && last_trigger.elapsed() > Duration::from_secs(2) {
                if let Some(name) = pending.take() {
                    println!("→ 触发重索引");
                    callback(&name);
                }
            }
        }

        Ok(())
    }
}
