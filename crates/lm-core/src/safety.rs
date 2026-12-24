//! 生产环境保护纯逻辑（路线图 SAFE01/02/03/05/06）。
//! 不依赖 Tauri/驱动：前端与命令层共用同一口径判定，驱动只读守卫仍在 lm-db。
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------- SAFE01 环境保护 ----------
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvKind { Local, Dev, Test, Staging, Production, #[default] Unknown }
impl EnvKind {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "本地" | "local" => Self::Local, "开发" | "dev" | "development" => Self::Dev,
            "测试" | "test" | "testing" | "qa" => Self::Test,
            "预发" | "staging" | "stage" | "preprod" | "pre-prod" => Self::Staging,
            "生产" | "production" | "prod" | "live" | "online" => Self::Production,
            _ => Self::Unknown,
        }
    }
    pub fn label(&self) -> &'static str {
        match self { Self::Local=>"本地",Self::Dev=>"开发",Self::Test=>"测试",
            Self::Staging=>"预发",Self::Production=>"生产",Self::Unknown=>"未标记" }
    }
    pub fn is_production(&self) -> bool { matches!(self, Self::Production) }
    /// 未标记按需确认保护档（36）：不得默认无保护。
    pub fn needs_protection(&self) -> bool { matches!(self, Self::Production | Self::Unknown) }
}

/// 从连接 extra.config 读环境（与前端 assetEnv 同口径）。
pub fn env_of_extra(extra: &serde_json::Value) -> EnvKind {
    extra.get("config").and_then(|c| c.get("env")).and_then(|v| v.as_str())
        .map(EnvKind::parse).unwrap_or(EnvKind::Unknown)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionMode { Off, DefaultReadonly, ConfirmWrite }
impl Default for ProtectionMode { fn default() -> Self { Self::DefaultReadonly } }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtectionPolicy {
    #[serde(default)] pub production_mode: ProtectionMode,
    /// 临时授权最长分钟数（0=不允许临时授权）。
    #[serde(default = "default_grant_max")] pub grant_max_minutes: u32,
    /// SAFE02 超过该预计影响行数再次确认（0=不设阈值）。
    #[serde(default = "default_threshold")] pub confirm_row_threshold: u64,
}
fn default_grant_max() -> u32 { 30 }
fn default_threshold() -> u64 { 1000 }
impl Default for ProtectionPolicy {
    fn default() -> Self { Self { production_mode: ProtectionMode::DefaultReadonly,
        grant_max_minutes: 30, confirm_row_threshold: 1000 } }
}

/// 临时写入授权：绑定连接 id，到期自动回收（判定不依赖前端计时器）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WriteGrant {
    pub asset_id: String, pub granted_at: i64, pub expires_at: i64,
    #[serde(default)] pub reason: String,
}
impl WriteGrant {
    pub fn new(asset_id: &str, now: i64, minutes: u32, policy: &ProtectionPolicy, reason: &str)
        -> Result<Self, String> {
        if minutes == 0 || policy.grant_max_minutes == 0 {
            return Err("临时写入授权未启用".into());
        }
        if minutes > policy.grant_max_minutes {
            return Err(format!("临时授权最长 {} 分钟", policy.grant_max_minutes));
        }
        Ok(Self { asset_id: asset_id.into(), granted_at: now,
            expires_at: now + i64::from(minutes) * 60, reason: reason.into() })
    }
    pub fn active_for(&self, asset_id: &str, now: i64) -> bool {
        // ID 类型归一化：数字 id 与字符串 id 同一连接（36）
        normalize_id(&self.asset_id) == normalize_id(asset_id) && now < self.expires_at
    }
    pub fn expired(&self, now: i64) -> bool { now >= self.expires_at }
}

/// grant/asset ID 归一化：去空白、纯数字去前导零（"001"=="1"）。
pub fn normalize_id(id: &str) -> String {
    let t = id.trim();
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        let s = t.trim_start_matches('0');
        return if s.is_empty() { "0".into() } else { s.into() };
    }
    t.into()
}
/// 授权分钟校验：正数且不超上限（负数/零在 JSON 层以 i64 传入时拒绝，36）。
pub fn validate_grant_minutes(minutes: i64, policy: &ProtectionPolicy) -> Result<u32, String> {
    if minutes <= 0 { return Err("临时授权时长必须为正数分钟".into()); }
    if minutes > i64::from(policy.grant_max_minutes) {
        return Err(format!("临时授权最长 {} 分钟", policy.grant_max_minutes));
    }
    Ok(minutes as u32)
}
/// 清理过期 grant（不占位堵确认，36），返回保留的。
pub fn prune_expired_grants(grants: Vec<WriteGrant>, now: i64) -> Vec<WriteGrant> {
    grants.into_iter().filter(|g| !g.expired(now)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteDecision { Allowed, AllowedByGrant, NeedsConfirm, BlockedReadonly, BlockedGrantExpired }

/// SAFE01 判定。`explicit_readonly` 为连接自身只读开关（最优先，授权不能绕过）。
pub fn evaluate_write(env: EnvKind, explicit_readonly: bool, policy: &ProtectionPolicy,
    grant: Option<&WriteGrant>, asset_id: &str, now: i64) -> WriteDecision {
    if explicit_readonly { return WriteDecision::BlockedReadonly; }
    if env == EnvKind::Unknown {
        // 未标记默认需确认（36），授权有效则放行
        if let Some(g) = grant { if g.active_for(asset_id, now) {
            return WriteDecision::AllowedByGrant; } }
        return WriteDecision::NeedsConfirm;
    }
    if !env.is_production() || policy.production_mode == ProtectionMode::Off {
        return WriteDecision::Allowed;
    }
    if let Some(g) = grant {
        if g.active_for(asset_id, now) { return WriteDecision::AllowedByGrant; }
        // 过期 grant 不占位：confirm 模式回落确认，readonly 模式报过期（36）
        if normalize_id(&g.asset_id) == normalize_id(asset_id)
            && policy.production_mode == ProtectionMode::DefaultReadonly {
            return WriteDecision::BlockedGrantExpired;
        }
    }
    match policy.production_mode {
        ProtectionMode::DefaultReadonly => WriteDecision::BlockedReadonly,
        ProtectionMode::ConfirmWrite => WriteDecision::NeedsConfirm,
        ProtectionMode::Off => WriteDecision::Allowed,
    }
}

/// 目标身份文案：同名连接靠 环境+连接名+主机/库 区分（查询/表格/终端/确认框共用）。
pub fn target_label(env: EnvKind, name: &str, host: Option<&str>, database: Option<&str>) -> String {
    let mut s = format!("[{}] {}", env.label(), name);
    if let Some(h) = host.filter(|h| !h.trim().is_empty()) { s.push_str(&format!(" · {h}")); }
    if let Some(d) = database.filter(|d| !d.trim().is_empty()) { s.push_str(&format!(" / {d}")); }
    s
}

// ---------- SAFE02 变更预览 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: String,
    #[serde(default)] pub before: Option<String>,
    #[serde(default)] pub after: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangePreview {
    pub asset_id: String, pub asset_name: String, pub env: EnvKind,
    #[serde(default)] pub database: String, #[serde(default)] pub schema: String,
    #[serde(default)] pub table: String,
    #[serde(default)] pub changes: Vec<FieldChange>,
    #[serde(default)] pub delete_count: u64,
    /// None=未知，绝不显示为 0。
    #[serde(default)] pub estimated_rows: Option<u64>,
    #[serde(default)] pub filter: String,
    /// 关键参数（语句/参数 JSON 等，37：全部进指纹）。
    #[serde(default)] pub params: String,
    #[serde(default)] pub env_label: String,
    pub created_at: i64,
}
impl ChangePreview {
    /// 指纹绑定目标+筛选+变更内容：任一变化旧预览失效。
    pub fn fingerprint(&self) -> String {
        let mut parts = vec![self.asset_id.clone(), self.asset_name.clone(),
            format!("{:?}", self.env), self.database.clone(),
            self.schema.clone(), self.table.clone(), self.filter.clone(),
            self.params.clone(), self.env_label.clone(),
            self.delete_count.to_string(),
            self.estimated_rows.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into())];
        for c in &self.changes {
            parts.push(format!("{}={:?}->{:?}", c.field, c.before, c.after));
        }
        // FNV-1a，稳定且无外部依赖（仅失效判定，非安全用途）
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in parts.join("\u{1f}").bytes() { h ^= u64::from(b); h = h.wrapping_mul(0x100_0000_01b3); }
        format!("{h:016x}")
    }
    pub fn is_stale_against(&self, current: &ChangePreview) -> bool {
        self.fingerprint() != current.fingerprint()
    }
    pub fn estimated_rows_label(&self) -> String {
        match self.estimated_rows { Some(n) => format!("预计影响 {n} 行"),
            None => "预计影响行数未知".into() }
    }
    /// 超阈值或行数未知且含删除时需再次确认。
    pub fn needs_reconfirm(&self, policy: &ProtectionPolicy) -> bool {
        if policy.confirm_row_threshold > 0 {
            if let Some(n) = self.estimated_rows {
                if n > policy.confirm_row_threshold { return true; }
            }
        }
        self.estimated_rows.is_none() && self.delete_count > 0
    }
}

// ---------- SAFE03 高风险统一确认 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskAction { SqlWrite, TableEdit, Sync, RedisOverwrite, FileReplace,
    ContainerDelete, AiTool, DropObject, Truncate, DeleteRows }
impl RiskAction {
    pub fn label(&self) -> &'static str {
        match self { Self::SqlWrite=>"执行写入 SQL",Self::TableEdit=>"提交表格修改",
            Self::Sync=>"执行同步",Self::RedisOverwrite=>"覆盖 Redis 数据",
            Self::FileReplace=>"替换文件",Self::ContainerDelete=>"删除容器",
            Self::AiTool=>"执行 AI 工具",Self::DropObject=>"删除对象",
            Self::Truncate=>"清空表",Self::DeleteRows=>"删除数据" }
    }
    /// 删除/整表覆盖类默认不勾选（调用方不得预选）。
    pub fn destructive(&self) -> bool {
        matches!(self, Self::ContainerDelete|Self::DropObject|Self::Truncate
            |Self::DeleteRows|Self::RedisOverwrite|Self::FileReplace)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfirmSpec {
    pub action: RiskAction, pub title: String, pub target: String,
    pub require_typed_confirm: bool, pub default_checked: bool,
    pub cancel_means_no_write: bool,
}
/// 同一动作任何入口都走此规格；生产环境破坏性动作要求输入连接名确认。
pub fn confirm_spec(action: RiskAction, env: EnvKind, target: &str) -> ConfirmSpec {
    ConfirmSpec { action, title: format!("{}：{}", action.label(), target),
        target: target.into(),
        require_typed_confirm: env.needs_protection() && action.destructive(),
        default_checked: false, cancel_means_no_write: true }
}

// ---------- SAFE05 隐私脱敏 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataExit { Screen, Copy, Export, Ai }
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PrivacyPolicy {
    // 屏幕默认关：用户看自己的数据不脱敏；复制/导出/AI 默认开（与前端同口径）
    #[serde(default)] pub screen: bool, #[serde(default = "yes")] pub copy: bool,
    #[serde(default = "yes")] pub export: bool, #[serde(default = "yes")] pub ai: bool,
}
fn yes() -> bool { true }
impl Default for PrivacyPolicy {
    fn default() -> Self { Self { screen: false, copy: true, export: true, ai: true } }
}
impl PrivacyPolicy {
    pub fn masks(&self, exit: DataExit) -> bool {
        match exit { DataExit::Screen=>self.screen, DataExit::Copy=>self.copy,
            DataExit::Export=>self.export, DataExit::Ai=>self.ai }
    }
}
// 敏感列名按分词匹配，不做子串匹配：hotel 不命中 tel、bank_balance（余额）
// 不命中银行卡；bank_card / card_no / id_card / api_key 按词组命中（与前端同口径）。
const SENSITIVE_TOKENS: &[&str] = &["phone","mobile","tel","telephone","email",
    "idcard","password","passwd","token","secret","apikey"];
const SENSITIVE_PHRASES: &[&[&str]] = &[&["id","card"],&["bank","card"],
    &["bank","account"],&["card","no"],&["card","number"],&["credit","card"],
    &["api","key"]];
const SENSITIVE_CN: &[&str] = &["身份证","手机","电话","邮箱","银行卡","密码"];
pub fn is_sensitive_field(field: &str) -> bool {
    if SENSITIVE_CN.iter().any(|h| field.contains(h)) { return true; }
    let mut spaced = String::with_capacity(field.len() + 4);
    let mut prev_lower = false;
    for c in field.chars() {
        if c.is_ascii_uppercase() && prev_lower { spaced.push('_'); }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        spaced.push(c);
    }
    let tokens: Vec<String> = spaced.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty()).map(str::to_string).collect();
    if tokens.iter().any(|t| SENSITIVE_TOKENS.contains(&t.as_str())) { return true; }
    SENSITIVE_PHRASES.iter().any(|p| tokens.windows(p.len())
        .any(|w| w.iter().map(String::as_str).collect::<Vec<_>>() == *p))
}
/// 脱敏单个值：手机号 138****5678、邮箱 a***@x.com、长数字保留首尾、其余中段星号。
pub fn mask_value(field: &str, value: &str) -> String {
    let v = value.trim();
    if v.is_empty() { return value.into(); }
    if let Some((a, b)) = v.split_once('@') {
        if !a.is_empty() && b.contains('.') {
            return format!("{}***@{b}", &a[..a.char_indices().nth(1).map(|(i,_)|i).unwrap_or(a.len())]);
        }
    }
    let digits: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
    let mostly_digits = digits.len() >= 7 && digits.len() * 2 >= v.chars().count();
    if mostly_digits {
        if digits.len() == 11 { return format!("{}****{}", &digits[..3], &digits[7..]); }
        let (head, tail) = if digits.len() >= 10 { (4, 4) } else { (2, 2) };
        return format!("{}{}{}", &digits[..head], "*".repeat(digits.len()-head-tail),
            &digits[digits.len()-tail..]);
    }
    let chars: Vec<char> = v.chars().collect();
    if chars.len() <= 2 { return "*".repeat(chars.len()); }
    let _ = field;
    format!("{}{}{}", chars[0], "*".repeat(chars.len()-2), chars[chars.len()-1])
}
pub fn mask_for_exit(field: &str, value: &str, exit: DataExit, policy: &PrivacyPolicy) -> String {
    if policy.masks(exit) && (is_sensitive_field(field) || looks_sensitive(value)) {
        mask_value(field, value)
    } else { value.into() }
}
fn looks_sensitive(v: &str) -> bool {
    let d: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
    (d.len() == 11 && d.starts_with('1')) || (v.contains('@') && v.contains('.'))
}
/// 脱敏展示值不得当真实值保存：含星号掩码且原值敏感时拦截回写。
pub fn is_masked_value(original: &str, candidate: &str) -> bool {
    candidate.contains('*') && candidate != original
        && mask_value("", original) == candidate
}
pub fn guard_save_masked(field: &str, original: &str, candidate: &str) -> Result<(), String> {
    if is_masked_value(original, candidate) {
        return Err(format!("字段「{field}」当前为脱敏展示，不能把脱敏值保存为真实值"));
    }
    Ok(())
}

// ---------- SAFE06 变更恢复 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoverySupport { TransactionRollback, SnapshotRestore, Unsupported }
impl RecoverySupport {
    pub fn pre_execution_note(&self) -> &'static str {
        match self { Self::TransactionRollback=>"支持事务回滚",
            Self::SnapshotRestore=>"执行前已保存变更前快照，可预览后恢复",
            Self::Unsupported=>"该操作不支持回滚，执行后无法自动恢复" }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowSnapshot {
    pub primary_key: BTreeMap<String, String>,
    pub values: BTreeMap<String, Option<String>>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryPlan {
    pub support: RecoverySupport,
    #[serde(default)] pub snapshots: Vec<RowSnapshot>,
    /// 与当前值比对后冲突的字段（后续已被他人修改）。
    #[serde(default)] pub conflicts: Vec<String>,
}
/// 生成恢复计划：current 为当前行值，expected_after 为本次变更后值；
/// 当前值既不等于变更后值也不等于原值 => 后续修改冲突，禁止静默覆盖。
pub fn recovery_plan(support: RecoverySupport, snapshots: Vec<RowSnapshot>,
    expected_after: &BTreeMap<String, Option<String>>,
    current: &BTreeMap<String, Option<String>>) -> RecoveryPlan {
    let mut conflicts = Vec::new();
    if support == RecoverySupport::SnapshotRestore {
        for snap in &snapshots {
            for (field, original) in &snap.values {
                let cur = current.get(field);
                let after = expected_after.get(field);
                if cur != after && cur != Some(original) {
                    conflicts.push(field.clone());
                }
            }
        }
        conflicts.sort(); conflicts.dedup();
    }
    RecoveryPlan { support, snapshots, conflicts }
}
impl RecoveryPlan {
    pub fn can_restore(&self) -> bool {
        self.support != RecoverySupport::Unsupported && self.conflicts.is_empty()
    }
}
