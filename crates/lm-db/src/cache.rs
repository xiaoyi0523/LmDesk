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
/// P09 single-flight：同键并发 miss 只建一个池（见
/// [`ConnCache::get_or_create`]），其余调用等同一把 per-key 异步锁后
/// 直接命中缓存，不再各自 TCP+TLS+认证。键含数据源指纹：同一
/// asset_id 改了 host/密码/库时是不同键，旧池不被新池顶掉、
/// 也不串到新数据源。缓存条目不保存明文密码（指纹里密码只存哈希）。
pub struct ConnCache<T> {
    pub(crate) inner: std::sync::Mutex<std::collections::HashMap<String, ConnEntry<T>>>,
    /// 在建中的键 -> per-key 异步锁（只在 miss 创建期间存在）。
    pub(crate) inflight:
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    /// clear() 代际：在建创建完成时若代际已变（切换连接库），
    /// 结果只给当前调用方、不回填缓存，防旧池复活。
    pub(crate) generation: std::sync::atomic::AtomicU64,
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
            inflight: std::sync::Mutex::new(std::collections::HashMap::new()),
            generation: std::sync::atomic::AtomicU64::new(0),
            capacity,
            idle_ttl,
        }
    }

    /// 键 = asset_id（若有）+ 数据源指纹。指纹入键后，同一资产改
    /// 参数与旧参数是两条独立条目（各自 single-flight），不会互相
    /// 替换/串用；无 asset_id 时纯指纹键，相同参数共享。
    pub(crate) fn key(params: &ConnectionParams) -> String {
        let fingerprint = params_fingerprint(params);
        match params
            .asset_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(id) => format!("asset:{id}|{fingerprint}"),
            None => format!("params:{fingerprint}"),
        }
    }

    /// P09 single-flight 取连接：命中直接返回；miss 时同键并发只让
    /// 一个调用执行 `create`，其余等 per-key 异步锁后命中缓存。
    /// 不同键互不阻塞（锁不占全局）。create 失败不缓存，下一个等待者
    /// 串行重试（天然退避，不并发风暴）。等待者自己的 create 闭包
    /// 不执行直接丢弃。
    pub async fn get_or_create<E, F, Fut>(
        &self,
        params: &ConnectionParams,
        create: F,
    ) -> std::result::Result<T, E>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = std::result::Result<T, E>>,
    {
        if let Some(value) = self.get(params) {
            return Ok(value);
        }
        let key = Self::key(params);
        let generation = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        let lock = {
            let mut guard = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .entry(key.clone())
                .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let _held = lock.lock().await;
        // 等锁期间先行者可能已建好（或本键刚被 evict 后又建好）
        let result = if let Some(value) = self.get(params) {
            Ok(value)
        } else {
            match create().await {
                Ok(value) => {
                    if self.generation.load(std::sync::atomic::Ordering::SeqCst) == generation {
                        Ok(self.insert(params, value))
                    } else {
                        Ok(value)
                    }
                }
                Err(e) => Err(e),
            }
        };
        // 清理占位：仅当 map 里还是这把锁（防误删后来者的占位）
        if let Ok(mut guard) = self.inflight.lock() {
            if guard
                .get(&key)
                .is_some_and(|current| std::sync::Arc::ptr_eq(current, &lock))
            {
                guard.remove(&key);
            }
        }
        result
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

    /// 失效缓存（连接出错/连接被删改时调用），返回是否确实移除。
    /// 带 asset_id 时按资产前缀清全部参数版本：命令层删改连接时
    /// 只有 id、拼不出真实指纹，靠前缀才能真失效；某版本连接出错
    /// 时顺带清旧版本只是下次重连，无正确性影响。
    pub fn evict(&self, params: &ConnectionParams) -> bool {
        let key = Self::key(params);
        let prefix = params
            .asset_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| format!("asset:{id}|"));
        self.inner
            .lock()
            .map(|mut guard| {
                let before = guard.len();
                guard.retain(|k, _| {
                    k != &key
                        && !prefix
                            .as_deref()
                            .is_some_and(|prefix| k.starts_with(prefix))
                });
                guard.len() != before
            })
            .unwrap_or(false)
    }

    /// 清空全部缓存（切换连接库/主密码时调用）。代际 +1 使在建
    /// 创建完成后不回填（见 get_or_create）。
    pub fn clear(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
            None => {
                // 键含指纹：同资产改了参数后旧条目键不同、永不命中，
                // 顺手清掉，避免占容量（旧语义：指纹不匹配即失效移除）
                if let Some(id) = params.asset_id.as_deref().filter(|s| !s.trim().is_empty()) {
                    let prefix = format!("asset:{}|", id.trim());
                    guard.retain(|k, _| !k.starts_with(&prefix));
                }
                None
            }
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

    /// 按连接 id 失效（命令层只有 id 时用）。键含指纹后缀
    /// （asset:{id}|{fp}），按前缀清该资产全部参数版本的条目。
    pub fn invalidate_asset(&self, asset_id: &str) -> bool {
        if asset_id.trim().is_empty() {
            return false;
        }
        let prefix = format!("asset:{}|", asset_id.trim());
        self.inner
            .lock()
            .map(|mut guard| {
                let before = guard.len();
                guard.retain(|k, _| !k.starts_with(&prefix));
                guard.len() != before
            })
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
