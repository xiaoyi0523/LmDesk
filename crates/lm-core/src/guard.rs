//! 安全守卫后端权威层（审计三·33/34/35/38/39 + 持久化总览）：
//! 统一脱敏引擎、加密状态 KV（乐观锁）、加密快照库、changeset 恢复计划。
//! 敏感状态一律经 secret_setting（AES-256-GCM，主密码派生）落连接库，
//! 未解锁时上层 with_store 直接拒绝，绝不回退 localStorage 明文。
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------------- 脱敏引擎（34/38/6/26 共用） ----------------
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CustomRedactRule {
    #[serde(default)] pub name: String,
    /// 字段名（命中该字段整值掩码）；与 pattern 至少填一个。
    #[serde(default)] pub field: String,
    /// 正则（命中片段整体掩码）。
    #[serde(default)] pub pattern: String,
}
impl CustomRedactRule {
    pub fn validate(&self, sample: &str) -> std::result::Result<usize, String> {
        if self.field.trim().is_empty() && self.pattern.trim().is_empty() {
            return Err("自定义脱敏规则须填字段名或正则".into());
        }
        if self.pattern.trim().is_empty() { return Ok(0); }
        let re = regex::Regex::new(&self.pattern)
            .map_err(|e| format!("自定义脱敏正则无效：{e}"))?;
        if re.as_str().len() > 512 { return Err("自定义脱敏正则过长".into()); }
        Ok(re.find_iter(sample).count())
    }
}

const SECRET_KEYS: &[&str] = &["password","passwd","pwd","pass","token","access_token",
    "refresh_token","secret","client_secret","api_key","apikey","api-key","access_key",
    "secret_key","authorization","auth","private_key","credential","credentials","session",
    "cookie","set-cookie","passphrase","signing_key","密码","令牌","密钥","口令"];

fn mask_token(cat: &str) -> String { format!("***[{cat}]") }

/// 身份证校验：出生日期合法 + GB11643 校验码，防 18 位雪花 ID 误伤。
pub fn is_valid_id_card(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 18 || b[0] == b'0' || !b[..17].iter().all(|c| c.is_ascii_digit())
        || !(b[17].is_ascii_digit() || b[17] == b'X' || b[17] == b'x') { return false; }
    let num = |a: usize, z: usize| s[a..z].parse::<u32>().unwrap_or(0);
    let (y, mo, d) = (num(6, 10), num(10, 12), num(12, 14));
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let dim = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1900..=2099).contains(&y) || !(1..=12).contains(&mo)
        || d == 0 || d > dim[(mo - 1) as usize] { return false; }
    let w = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    let sum: u32 = w.iter().zip(b).map(|(wi, c)| wi * u32::from(c - b'0')).sum();
    "10X98765432".as_bytes()[(sum % 11) as usize] == b[17].to_ascii_uppercase()
}
/// 银行卡校验：Luhn，防 16~19 位雪花/订单 ID 误伤。
pub fn is_valid_bank_card(s: &str) -> bool {
    if !(16..=19).contains(&s.len()) || !s.bytes().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let sum: u32 = s.bytes().rev().enumerate().map(|(i, c)| {
        let mut d = u32::from(c - b'0');
        if i % 2 == 1 { d *= 2; if d > 9 { d -= 9; } }
        d
    }).sum();
    sum % 10 == 0
}

/// 全量脱敏：返回 (掩码文本, [(类别,命中数)])。掩码不保留首尾字符。
pub fn redact_full(input: &str, custom: &[CustomRedactRule]) -> (String, Vec<(String, usize)>) {
    let mut hits: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = input.to_string();
    fn apply(hits: &mut BTreeMap<String, usize>, out: &mut String, cat: &str,
        re: &regex::Regex, repl: &str) {
        let n = re.find_iter(out).count();
        if n > 0 { *hits.entry(cat.into()).or_default() += n;
            *out = re.replace_all(out, repl).into_owned(); }
    }
    fn apply_validated(hits: &mut BTreeMap<String, usize>, out: &mut String,
        cat: &str, re: &regex::Regex, valid: fn(&str) -> bool) {
        let token = mask_token(cat);
        let mut n = 0;
        *out = re.replace_all(out, |c: &regex::Captures| {
            if valid(&c[0]) { n += 1; token.clone() } else { c[0].to_string() }
        }).into_owned();
        if n > 0 { *hits.entry(cat.into()).or_default() += n; }
    }
    // PEM 私钥块全文
    apply(&mut hits, &mut out, "私钥", &regex::Regex::new(
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----").unwrap(),
        &mask_token("私钥"));
    // Bearer / Basic 后 token 整体
    apply(&mut hits, &mut out, "令牌", &regex::Regex::new(
        r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{4,}").unwrap(), "$1 ***[令牌]");
    // JWT 三段式
    apply(&mut hits, &mut out, "JWT", &regex::Regex::new(
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b").unwrap(),
        &mask_token("JWT"));
    // 云厂商与常见 token 前缀
    for (cat, pat) in [
        ("云密钥", r"\b(AKIA|ASIA|AKID|AIza)[A-Za-z0-9_-]{8,}\b"),
        ("令牌", r"\b(sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{16,}|xox[baprs]-[A-Za-z0-9-]{8,}|glpat-[A-Za-z0-9_-]{8,})\b"),
    ] { apply(&mut hits, &mut out, cat, &regex::Regex::new(pat).unwrap(), &mask_token(cat)); }
    // URL / 连接串 userinfo：scheme://user:pass@host
    apply(&mut hits, &mut out, "连接串凭据", &regex::Regex::new(
        r"([a-zA-Z][a-zA-Z0-9+.-]*://)[^/@\s:]+:[^/@\s]+@").unwrap(), "$1***@");
    // JSON / 键值对敏感键（"key": "v" / key=v / key: v）
    let keys = SECRET_KEYS.join("|");
    let kv = regex::Regex::new(&format!(
    // 键名可带前缀/后缀段（TAURI_SIGNING_PRIVATE_KEY、DB_PASSWORD 等），段间以 _/- 分隔
        r#"(?i)("(?:[A-Za-z0-9]+[_-])*(?:{keys})(?:[_-][A-Za-z0-9]+)*"\s*:\s*")[^"]*(")|((?:[A-Za-z0-9]+[_-])*(?:{keys})(?:[_-][A-Za-z0-9]+)*\s*[:=]\s*['"]?)[^\s"',;\}}\]]+"#)).unwrap();
    {
        let n = kv.find_iter(&out).count();
        if n > 0 { *hits.entry("凭据字段".into()).or_default() += n;
            out = kv.replace_all(&out, |c: &regex::Captures| {
                if let (Some(a), Some(b)) = (c.get(1), c.get(2)) {
                    format!("{}***[凭据]{}", a.as_str(), b.as_str())
                } else if let Some(a) = c.get(3) {
                    format!("{}***[凭据]", a.as_str())
                } else { c[0].to_string() }
            }).into_owned(); }
    }
    // 自定义规则
    for rule in custom {
        if !rule.pattern.trim().is_empty() {
            if let Ok(re) = regex::Regex::new(&rule.pattern) {
                apply(&mut hits, &mut out, if rule.name.is_empty() { "自定义" } else { &rule.name },
                    &re, &mask_token("自定义"));
            }
        }
        if !rule.field.trim().is_empty() {
            let f = regex::escape(rule.field.trim());
            if let Ok(re) = regex::Regex::new(&format!(
                r#"(?i)("{f}"\s*:\s*")[^"]*(")|(\b{f}\b\s*[:=]\s*['"]?)[^\s"',;\}}\]]+"#)) {
                let n = re.find_iter(&out).count();
                if n > 0 { *hits.entry("自定义字段".into()).or_default() += n;
                    out = re.replace_all(&out, |c: &regex::Captures| {
                        if let (Some(a), Some(b)) = (c.get(1), c.get(2)) {
                            format!("{}***[自定义]{}", a.as_str(), b.as_str())
                        } else if let Some(a) = c.get(3) {
                            format!("{}***[自定义]", a.as_str())
                        } else { c[0].to_string() }
                    }).into_owned(); }
            }
        }
    }
    // 个人信息形态（手机号/身份证/邮箱）：整段掩码不留首尾。
    // 长数字不按长度一刀切：18 位雪花 ID 与身份证同形、16~19 位雪花/订单
    // ID 与银行卡同形，必须过校验位（身份证 GB11643+出生日期、银行卡
    // Luhn）才掩码，与前端 safety.js maskText 同口径。
    apply(&mut hits, &mut out, "手机号", &regex::Regex::new(r"\b1[3-9]\d{9}\b").unwrap(),
        &mask_token("手机号"));
    apply_validated(&mut hits, &mut out, "身份证",
        &regex::Regex::new(r"\b[1-9]\d{16}[\dXx]\b").unwrap(), is_valid_id_card);
    apply_validated(&mut hits, &mut out, "银行卡",
        &regex::Regex::new(r"\b\d{16,19}\b").unwrap(), is_valid_bank_card);
    apply(&mut hits, &mut out, "邮箱", &regex::Regex::new(
        r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b").unwrap(), &mask_token("邮箱"));
    (out, hits.into_iter().collect())
}
pub fn redact_str(input: &str) -> String { redact_full(input, &[]).0 }

/// 出口清单（38）：新增出口必须登记并接入 redact_full，测试逐项核销。
pub const REDACT_EXITS: &[&str] = &["ai_tool_result","diag_query_text","audit_detail",
    "crash_log","task_log","alert_webhook","export","copy","screen","ai_prompt"];

// ---------------- 加密状态 KV + 乐观锁（持久化总览） ----------------
/// 允许落加密库的状态键白名单（防前端任意写）。
pub const GUARD_STATE_KEYS: &[&str] = &[
    "safety_policy","safety_grants","privacy_policy","redact_custom_rules",
    "ai_silent_perms","ai_always_allow","ai_agent_settings","ai_raw_exempt_assets",
    "alert_state","check_state","space_state","monitor_sampler_config",
    "schedule_last_run","snapshot_policy","webhook_config",
    // 定时任务大模块：版本/回收站/模板/全局变量/触发器运行状态（加密存）
    "schedule_versions","schedule_trash","schedule_templates",
    "schedule_global_vars","schedule_state",
    // AUTO-02：防重入排队项持久化，重启后恢复续跑（加密存）
    "schedule_pending_queue",
];
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardState {
    pub key: String,
    pub value: serde_json::Value,
    pub version: u64,
    pub updated_at: i64,
}
impl AssetStore {
    /// R04：guard_state 独立表（version 独立列）+ 旧 settings
    /// `guard:<key>` 加密 KV 一次性迁移。迁移与后续 CAS 写在
    /// 同一 BEGIN IMMEDIATE 内，两进程同时首开也不会丢版本。
    fn ensure_guard_table(&self) -> Result<()> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        let legacy: Vec<(String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT key,value FROM settings WHERE key LIKE 'guard:%'")?;
            let rows = stmt.query_map([], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows
        };
        for (full_key, raw) in legacy {
            let key = full_key.trim_start_matches("guard:");
            let encoded = raw.strip_prefix("enc:").ok_or_else(|| {
                CoreError::Invalid(format!(
                    "敏感设置 {full_key} 格式不正确（缺少 enc: 前缀）")) })?;
            let plain = decrypt_with(&self.cipher, encoded)?;
            let old: GuardState = serde_json::from_str(&plain)?;
            let value_enc = encrypt_with(&self.cipher,
                &serde_json::to_string(&old.value)?)?;
            // 已有新表行（另一进程已迁移并更新）时不覆盖
            self.conn.execute(
                "INSERT OR IGNORE INTO guard_state(key,version,updated_at,value_enc)                  VALUES(?1,?2,?3,?4)",
                params![key, old.version as i64, old.updated_at, value_enc])?;
            self.conn.execute(
                "DELETE FROM settings WHERE key=?1", params![full_key])?;
        }
        Ok(())
    }
    fn guard_read_row(&self, key: &str) -> Result<Option<GuardState>> {
        let row: Option<(i64, i64, String)> = self.conn.query_row(
            "SELECT version,updated_at,value_enc FROM guard_state WHERE key=?1",
            params![key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        match row {
            None => Ok(None),
            Some((version, updated_at, enc)) => {
                let plain = decrypt_with(&self.cipher, &enc).map_err(|_| {
                    CoreError::Invalid(format!(
                        "安全状态「{key}」解密失败（密文被篡改或主密码不符）")) })?;
                Ok(Some(GuardState { key: key.into(),
                    value: serde_json::from_str(&plain)?,
                    version: version.max(0) as u64, updated_at }))
            }
        }
    }
    pub fn guard_state_get(&self, key: &str) -> Result<Option<GuardState>> {
        if !GUARD_STATE_KEYS.contains(&key) {
            return Err(CoreError::Invalid(format!("未知的安全状态键：{key}")));
        }
        // 迁移写与读同事务，避免读到迁移一半的旧 KV
        self.immediate_tx(|_| {
            self.ensure_guard_table()?;
            self.guard_read_row(key)
        })
    }
    /// expected_version=None 强制写；Some(v) 真 CAS：检查与更新在
    /// 同一 BEGIN IMMEDIATE 事务内，更新带 `WHERE version=?` 条件，
    /// 两连接/两进程同 expected_version 只有一个成功，另一个得
    /// CoreError::Conflict（按类型重试，不靠文本判断）。
    pub fn guard_state_set(&self, key: &str, value: serde_json::Value,
        expected_version: Option<u64>) -> Result<GuardState> {
        if !GUARD_STATE_KEYS.contains(&key) {
            return Err(CoreError::Invalid(format!("未知的安全状态键：{key}")));
        }
        // 自定义脱敏规则保存前校验
        if key == "redact_custom_rules" {
            let rules: Vec<CustomRedactRule> = serde_json::from_value(value.clone())?;
            for r in &rules { r.validate("sample password=abc").map_err(|e| CoreError::Invalid(e))?; }
        }
        self.immediate_tx(|_| {
            self.ensure_guard_table()?;
            self.guard_write_locked(key, value, expected_version)
        })
    }
    /// 已在 BEGIN IMMEDIATE 内调用：条件 UPDATE 做真 CAS。
    fn guard_write_locked(&self, key: &str, value: serde_json::Value,
        expected_version: Option<u64>) -> Result<GuardState> {
        let cur = self.guard_read_row(key)?;
        let cur_v = cur.as_ref().map(|c| c.version).unwrap_or(0);
        if let Some(exp) = expected_version {
            if exp != cur_v {
                return Err(CoreError::Conflict(format!(
                    "状态「{key}」已被其他窗口修改（当前版本 {cur_v}，你基于 {exp}），请刷新后合并或覆盖")));
            }
        }
        let state = GuardState { key: key.into(), value,
            version: cur_v + 1, updated_at: now_secs() };
        let value_enc = encrypt_with(&self.cipher,
            &serde_json::to_string(&state.value)?)?;
        let changed = if cur.is_some() {
            self.conn.execute(
                "UPDATE guard_state SET version=?3,updated_at=?4,value_enc=?5                  WHERE key=?1 AND version=?2",
                params![key, cur_v as i64, state.version as i64,
                    state.updated_at, value_enc])?
        } else {
            // 不存在时 INSERT 即唯一约束 CAS：并发插入只有一个成功
            match self.conn.execute(
                "INSERT INTO guard_state(key,version,updated_at,value_enc)                  VALUES(?1,?2,?3,?4)",
                params![key, state.version as i64, state.updated_at,
                    value_enc]) {
                Ok(n) => n,
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::ConstraintViolation =>
                    return Err(CoreError::Conflict(format!(
                        "状态「{key}」已被其他窗口修改，请刷新后合并或覆盖"))),
                Err(e) => return Err(e.into()),
            }
        };
        if changed != 1 {
            return Err(CoreError::Conflict(format!(
                "状态「{key}」已被其他窗口修改，请刷新后合并或覆盖")));
        }
        Ok(state)
    }
    /// 原子读-改-写：整个更新在同一 BEGIN IMMEDIATE 内完成，
    /// occurrence claim/事件状态等不再靠调用方 CAS 重试循环。
    pub fn guard_state_update<T>(&self, key: &str,
        f: impl FnOnce(&mut serde_json::Value) -> T)
        -> Result<(T, GuardState)> {
        if !GUARD_STATE_KEYS.contains(&key) {
            return Err(CoreError::Invalid(format!("未知的安全状态键：{key}")));
        }
        self.immediate_tx(|_| {
            self.ensure_guard_table()?;
            let cur = self.guard_read_row(key)?;
            let cur_v = cur.as_ref().map(|c| c.version).unwrap_or(0);
            let mut root = cur.map(|c| c.value)
                .unwrap_or_else(|| serde_json::json!({}));
            let out = f(&mut root);
            let state = self.guard_write_locked(key, root, Some(cur_v))?;
            Ok((out, state))
        })
    }
    pub fn custom_redact_rules(&self) -> Vec<CustomRedactRule> {
        self.guard_state_get("redact_custom_rules").ok().flatten()
            .and_then(|s| serde_json::from_value(s.value).ok()).unwrap_or_default()
    }
}

// ---------------- 加密快照库（35/39） ----------------
pub const SNAPSHOT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const SNAPSHOT_TOTAL_MAX_BYTES: usize = 128 * 1024 * 1024;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub id: String, pub created_at: i64, pub bytes: usize,
    #[serde(default)] pub title: String,
    #[serde(default)] pub asset_id: String,
    #[serde(default)] pub status: String,
    pub hash: String,
}
pub fn fnv_hex(data: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data { h ^= u64::from(*b); h = h.wrapping_mul(0x100_0000_01b3); }
    // 双轮扩散降低碰撞（完整性主防线是 AES-GCM，此为展示/比对指纹）
    let mut h2 = h ^ 0x9e37_79b9_7f4a_7c15;
    for b in data.iter().rev() { h2 ^= u64::from(*b); h2 = h2.wrapping_mul(0x100_0000_01b3); }
    format!("{h:016x}{h2:016x}")
}
fn ensure_snapshot_table(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS change_snapshots(
        id TEXT PRIMARY KEY, created_at INTEGER NOT NULL, bytes INTEGER NOT NULL,
        title TEXT NOT NULL DEFAULT '', asset_id TEXT NOT NULL DEFAULT '',
        status TEXT NOT NULL DEFAULT 'pending', hash TEXT NOT NULL,
        payload_enc TEXT NOT NULL);")?;
    Ok(())
}
impl AssetStore {
    pub fn snapshot_usage(&self) -> Result<(usize, usize)> {
        ensure_snapshot_table(&self.conn)?;
        let (n, bytes): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(bytes),0) FROM change_snapshots", [],
            |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((n as usize, bytes as usize))
    }
    /// 超限明确拒绝（不留假快照、不静默淘汰）；接近上限由 UI 按 usage 提示清理。
    pub fn snapshot_save(&self, id: &str, title: &str, asset_id: &str,
        payload: &serde_json::Value) -> Result<SnapshotMeta> {
        ensure_snapshot_table(&self.conn)?;
        let plain = serde_json::to_string(payload)?;
        if plain.len() > SNAPSHOT_MAX_BYTES {
            return Err(CoreError::Invalid(format!(
                "快照 {} 字节超过单条上限 {} 字节，未创建（请缩小变更范围后重试）",
                plain.len(), SNAPSHOT_MAX_BYTES)));
        }
        let (_, used) = self.snapshot_usage()?;
        let id = if id.trim().is_empty() { uuid::Uuid::new_v4().to_string() }
            else { id.trim().to_string() };
        let old_bytes: i64 = self.conn.query_row(
            "SELECT COALESCE(bytes,0) FROM change_snapshots WHERE id=?1",
            params![id], |r| r.get(0)).unwrap_or(0);
        if used - old_bytes as usize + plain.len() > SNAPSHOT_TOTAL_MAX_BYTES {
            return Err(CoreError::Invalid(format!(
                "快照库已用 {used} 字节，接近上限 {SNAPSHOT_TOTAL_MAX_BYTES}，请先在审计面板清理旧快照再重试")));
        }
        let meta = SnapshotMeta { id: id.clone(), created_at: now_secs(),
            bytes: plain.len(), title: title.into(), asset_id: asset_id.into(),
            status: "pending".into(), hash: fnv_hex(plain.as_bytes()) };
        let enc = encrypt_with(&self.cipher, &plain)?;
        self.conn.execute("INSERT OR REPLACE INTO change_snapshots\
            (id,created_at,bytes,title,asset_id,status,hash,payload_enc) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![meta.id, meta.created_at, meta.bytes as i64, meta.title,
                meta.asset_id, meta.status, meta.hash, enc])?;
        Ok(meta)
    }
    pub fn snapshot_list(&self) -> Result<Vec<SnapshotMeta>> {
        ensure_snapshot_table(&self.conn)?;
        let mut stmt = self.conn.prepare("SELECT id,created_at,bytes,title,asset_id,status,hash \
            FROM change_snapshots ORDER BY created_at DESC")?;
        let rows = stmt.query_map([], |r| Ok(SnapshotMeta {
            id: r.get(0)?, created_at: r.get(1)?, bytes: r.get::<_, i64>(2)? as usize,
            title: r.get(3)?, asset_id: r.get(4)?, status: r.get(5)?, hash: r.get(6)? }))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
    pub fn snapshot_get(&self, id: &str) -> Result<Option<serde_json::Value>> {
        ensure_snapshot_table(&self.conn)?;
        let row: Option<(String, String)> = self.conn.query_row(
            "SELECT payload_enc, hash FROM change_snapshots WHERE id=?1", params![id],
            |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((enc, hash)) = row else { return Ok(None) };
        let plain = decrypt_with(&self.cipher, &enc)
            .map_err(|_| CoreError::Invalid("快照完整性校验失败（密文被篡改或主密码不符），不可恢复".into()))?;
        if fnv_hex(plain.as_bytes()) != hash {
            return Err(CoreError::Invalid("快照哈希不匹配，已拦截恢复".into()));
        }
        Ok(Some(serde_json::from_str(&plain)?))
    }
    pub fn snapshot_update_status(&self, id: &str, status: &str) -> Result<bool> {
        ensure_snapshot_table(&self.conn)?;
        Ok(self.conn.execute("UPDATE change_snapshots SET status=?2 WHERE id=?1",
            params![id, status])? > 0)
    }
    pub fn snapshot_delete(&self, id: &str) -> Result<bool> {
        ensure_snapshot_table(&self.conn)?;
        Ok(self.conn.execute("DELETE FROM change_snapshots WHERE id=?1", params![id])? > 0)
    }
}

// ---------------- changeset 恢复计划（39） ----------------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind { Insert, Update, Delete }
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RowChange {
    pub kind: ChangeKind,
    pub table: String,
    /// 变更前主键（插入为新行主键）。
    pub pk: BTreeMap<String, String>,
    /// 主键变更：旧主键 -> 新主键（更新时）。
    #[serde(default)] pub pk_after: Option<BTreeMap<String, String>>,
    #[serde(default)] pub before: Option<BTreeMap<String, Option<String>>>,
    #[serde(default)] pub after: Option<BTreeMap<String, Option<String>>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreOp {
    pub action: String, // delete_inserted / restore_deleted / rollback_update
    pub table: String,
    pub pk: BTreeMap<String, String>,
    #[serde(default)] pub values: Option<BTreeMap<String, Option<String>>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestorePlan {
    pub ops: Vec<RestoreOp>,
    pub conflicts: Vec<String>,
    pub insert_count: usize, pub update_count: usize, pub delete_count: usize,
}
/// current: "table|pk_json" -> 当前行（None=不存在）。
/// 冲突：插入行已被改、删除行已重现且不同、更新行当前值既非 after 也非 before。
pub fn changeset_restore_plan(changes: &[RowChange],
    current: &BTreeMap<String, Option<BTreeMap<String, Option<String>>>>) -> RestorePlan {
    let key = |t: &str, pk: &BTreeMap<String, String>| format!("{t}|{}", serde_json::to_string(pk).unwrap_or_default());
    let mut ops = Vec::new(); let mut conflicts = Vec::new();
    let (mut ins, mut upd, mut del) = (0, 0, 0);
    for ch in changes.iter().rev() {
        match ch.kind {
            ChangeKind::Insert => { ins += 1;
                if let Some(Some(cur)) = current.get(&key(&ch.table, &ch.pk)) {
                    if ch.after.as_ref() != Some(cur) {
                        conflicts.push(format!("{} 插入行已被再次修改", ch.table));
                    }
                }
                ops.push(RestoreOp { action: "delete_inserted".into(),
                    table: ch.table.clone(), pk: ch.pk.clone(), values: None });
            }
            ChangeKind::Delete => { del += 1;
                if let Some(Some(cur)) = current.get(&key(&ch.table, &ch.pk)) {
                    if ch.before.as_ref() != Some(cur) {
                        conflicts.push(format!("{} 被删行已重现且内容不同", ch.table));
                    }
                }
                ops.push(RestoreOp { action: "restore_deleted".into(),
                    table: ch.table.clone(), pk: ch.pk.clone(), values: ch.before.clone() });
            }
            ChangeKind::Update => { upd += 1;
                let cur_pk = ch.pk_after.clone().unwrap_or_else(|| ch.pk.clone());
                if let Some(cur) = current.get(&key(&ch.table, &cur_pk)) {
                    match cur {
                        None => conflicts.push(format!("{} 更新行当前不存在", ch.table)),
                        Some(cur) if ch.after.as_ref() != Some(cur)
                            && ch.before.as_ref() != Some(cur) =>
                            conflicts.push(format!("{} 更新行已被再次修改", ch.table)),
                        _ => {}
                    }
                }
                ops.push(RestoreOp { action: "rollback_update".into(),
                    table: ch.table.clone(), pk: ch.pk.clone(), values: ch.before.clone() });
            }
        }
    }
    RestorePlan { ops, conflicts, insert_count: ins, update_count: upd, delete_count: del }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redact_covers_all_forms_no_residue() {
        let s = "Authorization: Bearer abcDEF123456token\n{\"password\":\"hunter2secret\",\"api_key\": \"k-123456\"}\n\
            mysql://root:p4ssw0rd@db:3306/app jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.signaturepart \
            AKIAIOSFODNN7EXAMPLE sk-abcdefgh12345678 phone 13800138000 mail a.b@example.com\n\
            -----BEGIN RSA PRIVATE KEY-----\nMIIsecret\n-----END RSA PRIVATE KEY-----";
        let (out, hits) = redact_full(s, &[]);
        for leak in ["abcDEF123456token","hunter2secret","k-123456","p4ssw0rd",
            "eyJhbGciOiJIUzI1NiJ9","AKIAIOSFODNN7EXAMPLE","sk-abcdefgh12345678",
            "13800138000","a.b@example.com","MIIsecret"] {
            assert!(!out.contains(leak), "残留 {leak}: {out}");
        }
        assert!(hits.len() >= 5);
        // 普通业务文本不误伤
        let (plain, _) = redact_full("订单 20261222 金额 199.00 状态 completed", &[]);
        assert_eq!(plain, "订单 20261222 金额 199.00 状态 completed");
    }
    #[test]
    fn redact_long_numeric_id_not_masked() {
        // 18/19 位雪花 ID 与身份证/银行卡同形但校验不合法，出口不误伤
        for id in ["187654321098765432", "1876543210987654321"] {
            assert_eq!(redact_str(&format!("id {id}")), format!("id {id}"));
        }
        // 校验合法的身份证/银行卡仍掩码
        let out = redact_str("身份证 110101199001011237 卡 6222021234567890128");
        assert!(!out.contains("110101199001011237"), "{out}");
        assert!(!out.contains("6222021234567890128"), "{out}");
        assert!(is_valid_id_card("110101199001011237"));
        assert!(!is_valid_id_card("187654321098765432"));
        assert!(is_valid_bank_card("6222021234567890128"));
        assert!(!is_valid_bank_card("1876543210987654321"));
    }
    #[test]
    fn custom_rule_validate_and_apply() {
        let rule = CustomRedactRule { name: "工号".into(), field: "".into(),
            pattern: r"EMP-\d+".into() };
        assert_eq!(rule.validate("EMP-123 EMP-9").unwrap(), 2);
        assert!(CustomRedactRule { pattern: "(".into(), ..Default::default() }
            .validate("x").is_err());
        let (out, _) = redact_full("工号 EMP-12345 正常", &[rule]);
        assert!(!out.contains("EMP-12345"));
    }
    #[test]
    fn changeset_plan_four_kinds_and_conflict() {
        let pk = |v: &str| BTreeMap::from([("id".into(), v.into())]);
        let row = |v: &str| BTreeMap::from([("name".into(), Some(v.into()))]);
        let changes = vec![
            RowChange { kind: ChangeKind::Insert, table: "t".into(), pk: pk("1"),
                pk_after: None, before: None, after: Some(row("a")) },
            RowChange { kind: ChangeKind::Delete, table: "t".into(), pk: pk("2"),
                pk_after: None, before: Some(row("b")), after: None },
            RowChange { kind: ChangeKind::Update, table: "t".into(), pk: pk("3"),
                pk_after: Some(pk("30")), before: Some(row("c")), after: Some(row("d")) },
        ];
        let mut current = BTreeMap::new();
        current.insert(format!("t|{}", serde_json::to_string(&pk("1")).unwrap()), Some(row("改过")));
        let plan = changeset_restore_plan(&changes, &current);
        assert_eq!(plan.ops.len(), 3);
        assert_eq!(plan.ops[0].action, "rollback_update"); // 逆序
        assert_eq!(plan.ops[0].pk, pk("3")); // 主键还原
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!((plan.insert_count, plan.update_count, plan.delete_count), (1, 1, 1));
    }
}
