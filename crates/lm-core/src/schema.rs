// ---------------------------------------------------------------------------
// 连接存储
// ---------------------------------------------------------------------------

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS assets (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    kind              TEXT NOT NULL,
    grp               TEXT,
    host              TEXT,
    port              INTEGER,
    username          TEXT,
    password_enc      TEXT,
    database_name     TEXT,
    extra_enc         TEXT NOT NULL,
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL,
    last_connected_at INTEGER,
    deleted_at        INTEGER,
    favorite          INTEGER NOT NULL DEFAULT 0,
    tags              TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX IF NOT EXISTS idx_assets_kind ON assets(kind);
CREATE INDEX IF NOT EXISTS idx_assets_updated ON assets(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_assets_deleted ON assets(deleted_at);
CREATE INDEX IF NOT EXISTS idx_assets_list
    ON assets(deleted_at, favorite DESC, updated_at DESC, name ASC);
CREATE TABLE IF NOT EXISTS tunnels (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    kind         TEXT NOT NULL,
    ssh_asset_id TEXT,
    bind_host    TEXT NOT NULL,
    bind_port    INTEGER NOT NULL,
    target_host  TEXT,
    target_port  INTEGER,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS query_history (
    id          TEXT PRIMARY KEY,
    asset_id    TEXT NOT NULL,
    asset_name  TEXT NOT NULL,
    kind        TEXT NOT NULL,
    sql         TEXT NOT NULL,
    result_json TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    success     INTEGER NOT NULL DEFAULT 0,
    error       TEXT,
    favorite    INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_query_history_created
    ON query_history(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_query_history_asset
    ON query_history(asset_id, created_at DESC);
CREATE TABLE IF NOT EXISTS asset_health (
    asset_id        TEXT PRIMARY KEY,
    status          TEXT NOT NULL,
    latency_ms      INTEGER,
    error           TEXT,
    checked_at      INTEGER NOT NULL,
    last_success_at INTEGER
);
CREATE TABLE IF NOT EXISTS recent_opens (
    asset_id   TEXT PRIMARY KEY,
    opened_at  INTEGER NOT NULL,
    open_count INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_recent_opens_time ON recent_opens(opened_at DESC);
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ai_sessions (
    id         TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    model_id   TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ai_sessions_updated ON ai_sessions(updated_at DESC);
CREATE TABLE IF NOT EXISTS ai_messages (
    id                TEXT PRIMARY KEY,
    session_id        TEXT NOT NULL,
    role              TEXT NOT NULL,
    content           TEXT NOT NULL,
    created_at        INTEGER NOT NULL,
    reasoning_content TEXT NOT NULL DEFAULT '',
    images_json       TEXT NOT NULL DEFAULT '[]',
    prompt_tokens     INTEGER,
    completion_tokens INTEGER,
    total_tokens      INTEGER,
    tool_calls_json   TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX IF NOT EXISTS idx_ai_messages_session ON ai_messages(session_id, created_at);
";

pub(crate) const ASSET_COLUMNS: &str = "id, name, kind, grp, host, port, username, password_enc, \
                             database_name, extra_enc, created_at, updated_at, last_connected_at, \
                             deleted_at, favorite, tags";

pub(crate) const TUNNEL_COLUMNS: &str = "id, name, kind, ssh_asset_id, bind_host, bind_port, \
                              target_host, target_port, created_at, updated_at";

pub(crate) const HISTORY_COLUMNS: &str = "id, asset_id, asset_name, kind, sql, result_json, \
                               duration_ms, success, error, favorite, created_at";

/// 摘要列（P04）：不取 result_json 全文，只取长度。
pub(crate) const HISTORY_SUMMARY_COLUMNS: &str =
    "id, asset_id, asset_name, kind, sql, length(CAST(result_json AS BLOB)), \
     duration_ms, success, error, favorite, created_at";

pub(crate) const HEALTH_COLUMNS: &str =
    "asset_id, status, latency_ms, error, checked_at, last_success_at";

