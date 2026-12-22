//! 驱动连接缓存与元数据缓存。

use super::*;

// ---------------------------------------------------------------------------
// 连接缓存
// ---------------------------------------------------------------------------

/// 驱动连接/连接池缓存：按连接 id（优先）或连接参数指纹复用已建立的连接，
/// 避免每次操作都重新 TCP+TLS+认证握手。
///
/// - 键：`asset_id` 非空时用它；同一连接参数被改过（host/密码/extra 变化）
///   时指纹比对不命中，旧连接被新连接替换（连接编辑即失效）；
/// - 无 `asset_id` 时按参数指纹作键（相同参数共享）；
/// - 容量上限内保留，超限淘汰任意旧条目（被淘汰连接随引用计数归零关闭）；
/// - 调用方在连接类错误后应 [`ConnCache::evict`]，下次操作自动重连；
///   sqlx/Mongo/Cassandra 等自带连接池的驱动内部也会回收死连接。
///
/// 并发同键首次创建可能重复建连，后插入者胜出、先建者随即释放，
/// 不影响正确性。缓存条目不保存明文密码（指纹里密码只存哈希）。
pub struct ConnCache<T> {
    pub(crate) inner: std::sync::Mutex<std::collections::HashMap<String, ConnEntry<T>>>,
    pub(crate) capacity: usize,
    pub(crate) idle_ttl: std::time::Duration,
}

pub(crate) struct ConnEntry<T> {
    pub(crate) fingerprint: String,
    pub(crate) value: T,
    pub(crate) last_used: std::time::Instant,
}

/// 连接缓存默认空闲回收时长：30 分钟未用即淘汰（下次操作自动重连），
/// 避免托盘常驻时连接池/隧道无限期占用服务端连接数。
pub const CONN_CACHE_IDLE_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

impl<T: Clone> ConnCache<T> {
    pub fn new(capacity: usize) -> Self {
        Self::with_idle_ttl(capacity, CONN_CACHE_IDLE_TTL)
    }

    /// 自定义空闲回收时长（`Duration::ZERO` = 不回收，仅容量淘汰）。
    pub fn with_idle_ttl(capacity: usize, idle_ttl: std::time::Duration) -> Self {
        ConnCache {
            inner: std::sync::Mutex::new(std::collections::HashMap::new()),
            capacity,
            idle_ttl,
        }
    }

    pub(crate) fn key(params: &ConnectionParams) -> String {
        match params
            .asset_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(id) => format!("asset:{id}"),
            None => format!("params:{}", params_fingerprint(params)),
        }
    }

    pub(crate) fn expired(&self, entry: &ConnEntry<T>, now: std::time::Instant) -> bool {
        !self.idle_ttl.is_zero() && now.duration_since(entry.last_used) >= self.idle_ttl
    }

    /// 取缓存连接（参数指纹须一致且未空闲过期，否则淘汰返回 None）。
    /// 命中刷新最近使用时间（LRU 依据）。
    pub fn get(&self, params: &ConnectionParams) -> Option<T> {
        let key = Self::key(params);
        let fingerprint = params_fingerprint(params);
        let now = std::time::Instant::now();
        let mut guard = self.inner.lock().ok()?;
        // 顺手回收全部过期条目，免得冷连接长期占位
        let ttl = self.idle_ttl;
        if !ttl.is_zero() {
            guard.retain(|_, e| now.duration_since(e.last_used) < ttl);
        }
        match guard.get_mut(&key) {
            Some(entry) if entry.fingerprint == fingerprint => {
                entry.last_used = now;
                Some(entry.value.clone())
            }
            _ => None,
        }
    }

    /// 放入缓存并返回该连接（同键旧连接被替换释放；超容量淘汰最久未用）。
    pub fn insert(&self, params: &ConnectionParams, value: T) -> T {
        let key = Self::key(params);
        if let Ok(mut guard) = self.inner.lock() {
            let now = std::time::Instant::now();
            let ttl = self.idle_ttl;
            if !ttl.is_zero() {
                guard.retain(|_, e| now.duration_since(e.last_used) < ttl);
            }
            if !guard.contains_key(&key) {
                while guard.len() >= self.capacity.max(1) {
                    let lru = guard
                        .iter()
                        .min_by_key(|(_, e)| e.last_used)
                        .map(|(k, _)| k.clone());
                    match lru {
                        Some(k) => {
                            guard.remove(&k);
                        }
                        None => break,
                    }
                }
            }
            guard.insert(
                key,
                ConnEntry {
                    fingerprint: params_fingerprint(params),
                    value: value.clone(),
                    last_used: now,
                },
            );
        }
        value
    }

    /// 主动回收空闲过期条目，返回淘汰数（命令层可周期调用；get/insert 也会顺手回收）。
    pub fn evict_idle(&self) -> usize {
        if self.idle_ttl.is_zero() {
            return 0;
        }
        let now = std::time::Instant::now();
        if let Ok(mut guard) = self.inner.lock() {
            let before = guard.len();
            guard.retain(|_, e| !self.expired(e, now));
            return before - guard.len();
        }
        0
    }

    /// 失效一条缓存（连接出错/连接被删改时调用），返回是否确实移除。
    pub fn evict(&self, params: &ConnectionParams) -> bool {
        let key = Self::key(params);
        self.inner
            .lock()
            .map(|mut guard| guard.remove(&key).is_some())
            .unwrap_or(false)
    }

    /// 清空全部缓存（切换连接库/主密码时调用）。
    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map(|guard| guard.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ---------------------------------------------------------------------------
// 元数据缓存
// ---------------------------------------------------------------------------

/// 元数据树缓存：按连接 id/参数指纹缓存 `metadata_tree` 结果，TTL 内
/// 直接返回克隆，免每次展开连接都全量拉库/表/列。DDL 执行、连接删改
/// 时由命令层 [`MetadataCache::invalidate`]；TTL 到期自动失效重拉。
/// 默认 TTL 60 秒、容量 32 个连接（超限淘汰最久未用）。
pub struct MetadataCache {
    pub(crate) inner: std::sync::Mutex<std::collections::HashMap<String, MetadataEntry>>,
    pub(crate) capacity: usize,
    pub(crate) ttl: std::time::Duration,
}

pub(crate) struct MetadataEntry {
    pub(crate) fingerprint: String,
    pub(crate) tree: Vec<TreeNode>,
    pub(crate) stored_at: std::time::Instant,
    pub(crate) last_used: std::time::Instant,
}

pub const METADATA_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

impl Default for MetadataCache {
    fn default() -> Self {
        Self::new()
    }
}

impl MetadataCache {
    pub fn new() -> Self {
        Self::with_ttl(32, METADATA_CACHE_TTL)
    }

    pub fn with_ttl(capacity: usize, ttl: std::time::Duration) -> Self {
        MetadataCache {
            inner: std::sync::Mutex::new(std::collections::HashMap::new()),
            capacity,
            ttl,
        }
    }

    pub(crate) fn key(params: &ConnectionParams) -> String {
        ConnCache::<()>::key(params)
    }

    /// 取缓存元数据（指纹一致且未过期）；`ttl_override` 为调用方按连接
    /// 配置给的 TTL（None 用默认，ZERO = 不用缓存直接返回 None）。
    pub fn get(&self, params: &ConnectionParams) -> Option<Vec<TreeNode>> {
        self.get_with_ttl(params, None)
    }

    pub fn get_with_ttl(
        &self,
        params: &ConnectionParams,
        ttl_override: Option<std::time::Duration>,
    ) -> Option<Vec<TreeNode>> {
        let ttl = ttl_override.unwrap_or(self.ttl);
        if ttl.is_zero() {
            return None;
        }
        let key = Self::key(params);
        let fingerprint = params_fingerprint(params);
        let now = std::time::Instant::now();
        let mut guard = self.inner.lock().ok()?;
        match guard.get_mut(&key) {
            Some(entry)
                if entry.fingerprint == fingerprint
                    && now.duration_since(entry.stored_at) < ttl =>
            {
                entry.last_used = now;
                Some(entry.tree.clone())
            }
            Some(_) => {
                guard.remove(&key);
                None
            }
            None => None,
        }
    }

    pub fn insert(&self, params: &ConnectionParams, tree: Vec<TreeNode>) {
        let key = Self::key(params);
        if let Ok(mut guard) = self.inner.lock() {
            let now = std::time::Instant::now();
            if !guard.contains_key(&key) {
                while guard.len() >= self.capacity.max(1) {
                    let lru = guard
                        .iter()
                        .min_by_key(|(_, e)| e.last_used)
                        .map(|(k, _)| k.clone());
                    match lru {
                        Some(k) => {
                            guard.remove(&k);
                        }
                        None => break,
                    }
                }
            }
            guard.insert(
                key,
                MetadataEntry {
                    fingerprint: params_fingerprint(params),
                    tree,
                    stored_at: now,
                    last_used: now,
                },
            );
        }
    }

    /// 失效一条（连接删改/DDL 后调用），返回是否确实移除。
    pub fn invalidate(&self, params: &ConnectionParams) -> bool {
        let key = Self::key(params);
        self.inner
            .lock()
            .map(|mut guard| guard.remove(&key).is_some())
            .unwrap_or(false)
    }

    /// 按连接 id 失效（命令层只有 id 时用；与 asset: 键口径一致）。
    pub fn invalidate_asset(&self, asset_id: &str) -> bool {
        if asset_id.trim().is_empty() {
            return false;
        }
        let key = format!("asset:{}", asset_id.trim());
        self.inner
            .lock()
            .map(|mut guard| guard.remove(&key).is_some())
            .unwrap_or(false)
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map(|guard| guard.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// SQL 是否为改变元数据结构的 DDL（命令层执行后据此失效元数据缓存）。
/// 只看每条语句首个关键词（去注释/空白后），宁可多失效不可漏。
pub fn sql_changes_metadata(sql: &str) -> bool {
    sql.split(';').any(|stmt| {
        let mut text = stmt.trim_start();
        loop {
            if let Some(rest) = text.strip_prefix("--") {
                text = rest.split_once('\n').map(|(_, r)| r).unwrap_or("").trim_start();
            } else if let Some(rest) = text.strip_prefix("/*") {
                text = rest.split_once("*/").map(|(_, r)| r).unwrap_or("").trim_start();
            } else {
                break;
            }
        }
        let keyword: String = text
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect::<String>()
            .to_ascii_uppercase();
        matches!(
            keyword.as_str(),
            "CREATE" | "DROP" | "ALTER" | "RENAME" | "TRUNCATE" | "COMMENT"
        )
    })
}

/// 连接参数指纹：host/port/username/database/extra 原样，密码只存
/// FNV-1a 哈希（缓存里不留明文密码；哈希碰撞概率可忽略且仅影响复用命中）。
pub(crate) fn params_fingerprint(params: &ConnectionParams) -> String {
    fn fnv1a(data: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in data {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
    let password_hash = params
        .password
        .as_deref()
        .map(|pw| format!("{:016x}", fnv1a(pw.as_bytes())))
        .unwrap_or_default();
    format!(
        "{}|{}|{}|{}|{}|{}|pool={}",
        params.host.as_deref().unwrap_or_default(),
        params.port.map(|p| p.to_string()).unwrap_or_default(),
        params.username.as_deref().unwrap_or_default(),
        password_hash,
        params.database.as_deref().unwrap_or_default(),
        params.extra,
        params.pool_size_or_default(),
    )
}
