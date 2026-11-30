//! WorkerPool — 并发 Worker 池
//!
//! 封装 rayon 的全局线程池，提供：
//! - 配置并行线程数
//! - 报告当前并行度
//!
//! # 用法
//! ```ignore
//! let pool = WorkerPool::new(4);  // 4 个线程
//! pool.parallelize(items, |item| { /* 并行处理 */ });
//! ```

/// Worker 池 — 控制并行度
pub struct WorkerPool {
    /// 使用的线程数
    pub thread_count: usize,
}

impl WorkerPool {
    /// 创建 Worker 池并配置 rayon 全局线程数
    ///
    /// `thread_count`: 并行线程数（0 = 使用 CPU 核数）
    ///
    /// 💡 rayon 的全局线程池只能配置一次（全局静态），
    ///    多次调用 WorkerPool::new() 只有第一次生效。
    ///    但这样设计已经够用了——程序启动时配置一次即可。
    pub fn new(thread_count: usize) -> Self {
        let count = if thread_count == 0 {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
        } else {
            thread_count.max(1).min(64)
        };

        // 尝试配置 rayon 全局池（静默失败=已初始化）
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(count)
            .build_global();

        Self {
            thread_count: count,
        }
    }

    /// 获取默认 Worker 池（使用 CPU 核数）
    pub fn default_pool() -> Self {
        Self::new(0)
    }
}
