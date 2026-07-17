-- 项目表
CREATE TABLE IF NOT EXISTS projects (
                                        name TEXT PRIMARY KEY,
                                        root_path TEXT NOT NULL,
                                        indexed_at TEXT NOT NULL DEFAULT (datetime('now'))
    );

-- 节点表（角色、地点、场景……）
CREATE TABLE IF NOT EXISTS nodes (
                                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                                     project TEXT NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
    label TEXT NOT NULL,
    name TEXT NOT NULL,
    qualified_name TEXT NOT NULL,
    file_path TEXT,
    start_line INTEGER,
    end_line INTEGER,
    properties TEXT NOT NULL DEFAULT '{}',
    UNIQUE(project, qualified_name)
    );

-- 边表（节点之间的关系）
-- key_ext 用于细粒度去重：如果 properties 里有 "dedup_key"，
-- 则作为唯一约束的一部分，允许同一对节点之间有多个同类型的边
CREATE TABLE IF NOT EXISTS edges (
                                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                                     project TEXT NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
    source_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    target_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    type TEXT NOT NULL,
    properties TEXT NOT NULL DEFAULT '{}',
    key_ext TEXT NOT NULL DEFAULT '',
    UNIQUE(source_id, target_id, type, key_ext)
    );

-- 文件哈希表（用于增量导入时跳过未修改的文件）
CREATE TABLE IF NOT EXISTS file_hashes (
                                              project TEXT NOT NULL,
                                              rel_path TEXT NOT NULL,
                                              sha256 TEXT NOT NULL,
    mtime_ns INTEGER NOT NULL,
    size INTEGER NOT NULL,
    PRIMARY KEY (project, rel_path)
    );


-- 索引（带 project 前缀，匹配查询模式）
CREATE INDEX IF NOT EXISTS idx_nodes_label ON nodes(project, label);
CREATE INDEX IF NOT EXISTS idx_nodes_name ON nodes(project, name);
CREATE INDEX IF NOT EXISTS idx_nodes_file ON nodes(project, file_path);
CREATE INDEX IF NOT EXISTS idx_nodes_qualified_name ON nodes(project, qualified_name);
CREATE INDEX IF NOT EXISTS idx_edges_source ON edges(source_id, type);
CREATE INDEX IF NOT EXISTS idx_edges_target ON edges(target_id, type);
CREATE INDEX IF NOT EXISTS idx_edges_type ON edges(project, type);

-- 索引历史记录表
CREATE TABLE IF NOT EXISTS traces (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT NOT NULL,
    started_at TEXT NOT NULL DEFAULT (datetime('now')),
    duration_ms INTEGER NOT NULL DEFAULT 0,
    files_scanned INTEGER NOT NULL DEFAULT 0,
    files_changed INTEGER NOT NULL DEFAULT 0,
    nodes_total INTEGER NOT NULL DEFAULT 0,
    edges_total INTEGER NOT NULL DEFAULT 0,
    mode TEXT NOT NULL DEFAULT 'full'
);
CREATE INDEX IF NOT EXISTS idx_traces_project ON traces(project, started_at);

-- 伏笔状态表达式索引（json_extract 无法直接索引，用表达式索引加速）
-- 覆盖 tools.rs/overview.rs/writing.rs 中 6 处 foreshadow_status 查询
CREATE INDEX IF NOT EXISTS idx_nodes_fs_status
    ON nodes(label, json_extract(properties, '$.foreshadow_status'));

-- 配置表（项目级别的键值存储）
CREATE TABLE IF NOT EXISTS config (
    project TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (project, key)
);