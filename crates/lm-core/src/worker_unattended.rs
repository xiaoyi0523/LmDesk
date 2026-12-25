//! 无人值守 Worker 纯逻辑：授权包校验（B 档）、无密钥子集判定（C 档）、
//! 任务发布版本与内容哈希、Ansible 式 recap/check/idempotency 声明、
//! 配置 diff、远程部署计划、学习租约与快照新鲜度、授权包加解密。
//!
//! 文件契约（数据目录下 `worker/` 子目录，GUI 写、Worker 读）：
//! - `grants/<task_id>.json` 授权包（[`Grant`]）；
//! - `revoked.json` 已吊销 task_id 数组（元素可为字符串或含 task_id 的对象）；
//! - `published/<task_id>.json` 已发布版本（[`PublishedVersion`]）；
//! - `heartbeat.json` / `results.jsonl` / `outbox.jsonl` /
//!   `learn-status.json` 由 Worker 写、GUI 读。
//!
//! 本模块除密钥文件 0600 读写外不做 IO；判定全部是纯函数，可单测。
//! 安全口径：未授权一律不跑；危险动作须单独确认；授权绑定内容哈希，
//! 任务改版即失效；密钥只以加密形态进授权包，diff 不显示密钥值。
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::Path;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::automation_backup::sha256_hex;
use crate::automation_registry::registry;
use crate::schedule_logic::danger_of;
use crate::{CoreError, Result};
// ---------------------------------------------------------------------------
// 契约数据结构
// ---------------------------------------------------------------------------
/// B 档任务级授权包：绑定任务 id + 发布版本 + 内容哈希 + 目标与动作清单
/// + 有效期。`payload_encrypted_b64` 为凭证子集经 Worker 密钥
/// AES-256-GCM 加密后的 base64（nonce‖密文），无凭证任务可空。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub task_id: String, pub version: u64, pub content_hash: String,
    #[serde(default)]
    pub asset_ids: Vec<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    /// 过期时刻（毫秒）；<=0 表示不过期（不推荐，GUI 默认给 90 天）。
    #[serde(default)]
    pub expires_at_ms: i64,
    /// 危险动作单独勾选确认（与普通授权分开记录）。
    #[serde(default)]
    pub dangerous_confirmed: bool,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub payload_encrypted_b64: Option<String>,
}
/// 不可变发布版本：草稿随便改，发布才生成；Worker 只跑已发布版本。
/// 回滚 = 把旧版本重新发布为新版本（`rollback_of` 记录来源），不改历史。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublishedVersion {
    pub task_id: String, pub version: u64, pub content_hash: String, pub published_at_ms: i64, pub definition: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_of: Option<u64>,
}
/// 解析 `revoked.json`：数组元素可为 task_id 字符串，或含 `task_id`
/// 字段的对象（吊销记录带时间/原因时用后者）。
pub fn parse_revoked_ids(text: &str) -> BTreeSet<String> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return BTreeSet::new();
    };
    items .iter() .filter_map(|it| match it {
            Value::String(s) => Some(s.clone()), Value::Object(o) => o.get("task_id").and_then(Value::as_str).map(str::to_string),
            _ => None,
        }) .collect()
}
// ---------------------------------------------------------------------------
// 内容哈希（规范化 JSON + sha256）
// ---------------------------------------------------------------------------
/// 规范化 JSON：对象键按字典序递归排序、数字归一（1.0 与 1 同形）、
/// 无空白。同一定义无论键序/格式如何，规范化结果一致。
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}
fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"), Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() < 9.0e15 {
                    out.push_str(&(f as i64).to_string());
                } else {
                    out.push_str(&n.to_string());
                }
            }
        } Value::String(s) => {
            out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()));
        } Value::Array(items) => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                } write_canonical(it, out);
            } out.push(']');
        } Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                } out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into()));
                out.push(':');
                write_canonical(&map[*k], out);
            } out.push('}');
        }
    }
}
/// 任务定义内容哈希：规范化 JSON 的 sha256（十六进制）。
/// 定义里密钥只应以 SecretRef 形态出现，明文不参与也不应存在。
pub fn content_hash(definition: &Value) -> String {
    sha256_hex(canonical_json(definition).as_bytes())
}
/// 从定义里提取动作清单：`steps[].action`（含嵌套 inner/step 递归），
/// 或顶层单动作 `action`。去重保序。
pub fn definition_actions(definition: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    fn push(out: &mut Vec<String>, a: &str) {
        if !a.is_empty() && !out.iter().any(|x| x == a) {
            out.push(a.to_string());
        }
    }
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(map) => {
                if let Some(a) = map.get("action").and_then(Value::as_str) {
                    push(out, a);
                } for key in ["steps", "inner", "step", "items", "then", "else", "body_steps"] {
                    if let Some(child) = map.get(key) {
                        walk(child, out);
                    }
                } if let Some(cfg) = map.get("config") {
                    walk(cfg, out);
                }
            } Value::Array(items) => items.iter().for_each(|it| walk(it, out)), _ => {}
        }
    } walk(definition, &mut out);
    out
}
/// 定义里声明的目标 asset_id（`asset_ids` 数组 + `targets[].asset_id`）。
pub fn definition_asset_ids(definition: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        if !s.is_empty() && !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    };
    if let Some(arr) = definition.get("asset_ids").and_then(Value::as_array) {
        for it in arr.iter().filter_map(Value::as_str) {
            push(it);
        }
    } if let Some(arr) = definition.get("targets").and_then(Value::as_array) {
        for t in arr {
            if let Some(id) = t.get("asset_id").and_then(Value::as_str) {
                push(id);
            }
        }
    } out
}
/// 定义的执行间隔秒数（`interval_secs`，缺失/非法返回 None）。
pub fn definition_interval_secs(definition: &Value) -> Option<u64> {
    definition .get("interval_secs") .and_then(Value::as_u64) .filter(|&s| s > 0)
}
/// occurrence slot 起点（毫秒）：同一间隔内所有 tick 落同一 slot，
/// Worker 据此查 results 防同一 slot 重复执行。
pub fn slot_start_ms(now_ms: i64, interval_secs: u64) -> i64 {
    let span = (interval_secs.max(1) as i64).saturating_mul(1000);
    now_ms - now_ms.rem_euclid(span)
}
// ---------------------------------------------------------------------------
// 危险动作与 C 档无密钥判定
// ---------------------------------------------------------------------------
/// 危险动作：默认不进无人值守白名单，须授权包 `dangerous_confirmed`
/// 单独确认。含删数据/重启/本机任意命令脚本/写 SQL/清理类。
pub fn is_dangerous_action(action: &str) -> bool {
    matches!( action, "cleanup_data" | "cleanup_files" | "disk_cleanup_safe" | "restart_service" | "local_command" | "script"
            | "terminal_script" | "js_script" | "python" | "sql" ) || danger_of(action) >= 2
}
/// C 档无密钥动作：不依赖连接凭证，Worker 冷启动可直接跑。
/// `backup_files` 为本机文件复制备份（本地路径，无连接凭证）。
pub const SECRETLESS_ACTIONS: &[&str] = &[ "url", "dns", "port_probe", "cert_check", "health", "check", "disk_analysis", "notify",
    "remind", "backup_files", "condition", ];
pub fn is_secretless_action(action: &str) -> bool {
    SECRETLESS_ACTIONS.contains(&action)
}
/// 任务是否落入 C 档：全部动作无密钥、不引用任何连接目标、
/// url 步骤只用只读方法（GET/HEAD/OPTIONS，缺省按 GET）。
pub fn is_secretless_task(definition: &Value) -> bool {
    let actions = definition_actions(definition);
    if actions.is_empty() || !actions.iter().all(|a| is_secretless_action(a)) {
        return false;
    } if !definition_asset_ids(definition).is_empty() {
        return false;
    }
    fn url_methods_ok(v: &Value) -> bool {
        match v {
            Value::Object(map) => {
                if map.get("action").and_then(Value::as_str) == Some("url") {
                    let method = map .get("config") .and_then(|c| c.get("method")) .and_then(Value::as_str) .unwrap_or("GET")
                        .trim() .to_ascii_uppercase();
                    if !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") {
                        return false;
                    }
                } map.values().all(url_methods_ok)
            } Value::Array(items) => items.iter().all(url_methods_ok), _ => true,
        }
    } url_methods_ok(definition)
}
// ---------------------------------------------------------------------------
// 授权校验
// ---------------------------------------------------------------------------
/// 未授权原因。`code()` 恒为 `unauthorized`（结果记录口径），
/// `reason()` 给具体原因，界面/日志据此提示重新授权。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnauthorizedReason {
    /// 没有授权包且任务不属于 C 档。
    NoGrant, Expired, Revoked, TaskMismatch, VersionMismatch, HashMismatch,
    /// 定义含危险动作但授权包未单独确认。
    DangerousNotConfirmed,
    /// 定义动作超出授权包动作清单。
    ActionNotGranted(String),
    /// 定义目标超出授权包目标清单。
    AssetNotGranted(String),
    /// 撤销记录不可读/解析失败，受限状态（W05）。
    RevokedStateUnknown(String),
}
impl UnauthorizedReason {
    pub fn code(&self) -> &'static str {
        "unauthorized"
    }
    pub fn reason(&self) -> String {
        match self {
            Self::NoGrant => "无授权包且不属于无密钥（C 档）任务".into(), Self::Expired => "授权已过期".into(), Self::Revoked => "授权已被吊销".into(),
            Self::TaskMismatch => "授权包任务 id 与已发布版本不一致".into(), Self::VersionMismatch => "授权绑定版本与已发布版本不一致".into(),
            Self::HashMismatch => "任务内容哈希与授权不一致（已改版，需重新授权）".into(), Self::DangerousNotConfirmed => "含危险动作但未单独确认".into(),
            Self::ActionNotGranted(a) => format!("动作 {a} 不在授权清单内"), Self::AssetNotGranted(a) => format!("目标 {a} 不在授权清单内"),
            Self::RevokedStateUnknown(r) => r.clone(),
        }
    }
}
/// 授权判定结果：经授权包（B 档）/ 无密钥直跑（C 档）/ 未授权跳过。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthDecision {
    Granted, Secretless, Unauthorized(UnauthorizedReason),
}
impl AuthDecision {
    pub fn is_authorized(&self) -> bool {
        !matches!(self, Self::Unauthorized(_))
    }
}
/// 校验授权包对已发布版本是否有效。任一不符即未授权，不尝试降级执行。
pub fn validate_grant( grant: &Grant, published: &PublishedVersion, revoked_ids: &BTreeSet<String>, now_ms: i64,
) -> std::result::Result<(), UnauthorizedReason> {
    if grant.revoked || revoked_ids.contains(&grant.task_id) {
        return Err(UnauthorizedReason::Revoked);
    } if grant.expires_at_ms > 0 && now_ms > grant.expires_at_ms {
        return Err(UnauthorizedReason::Expired);
    } if grant.task_id != published.task_id {
        return Err(UnauthorizedReason::TaskMismatch);
    } if grant.version != published.version {
        return Err(UnauthorizedReason::VersionMismatch);
    }
    // 已发布版本自带哈希也须与定义实算一致，防发布文件被改后冒用旧授权。
    if grant.content_hash != published.content_hash || published.content_hash != content_hash(&published.definition) {
        return Err(UnauthorizedReason::HashMismatch);
    } let actions = definition_actions(&published.definition);
    if !grant.actions.is_empty() {
        for a in &actions {
            if !grant.actions.iter().any(|g| g == a) {
                return Err(UnauthorizedReason::ActionNotGranted(a.clone()));
            }
        }
    } if !grant.asset_ids.is_empty() {
        for id in definition_asset_ids(&published.definition) {
            if !grant.asset_ids.iter().any(|g| g == &id) {
                return Err(UnauthorizedReason::AssetNotGranted(id));
            }
        }
    } if actions.iter().any(|a| is_dangerous_action(a)) && !grant.dangerous_confirmed {
        return Err(UnauthorizedReason::DangerousNotConfirmed);
    } Ok(())
}
/// 任务级授权判定：C 档无密钥直跑（有授权包也先走授权包校验，
/// 吊销/过期对 C 档同样生效）；否则必须有有效授权包。
pub fn authorize_task( grant: Option<&Grant>, published: &PublishedVersion, revoked_ids: &BTreeSet<String>, now_ms: i64,
) -> AuthDecision {
    if revoked_ids.contains(&published.task_id) {
        return AuthDecision::Unauthorized(UnauthorizedReason::Revoked);
    } match grant {
        Some(g) => match validate_grant(g, published, revoked_ids, now_ms) {
            Ok(()) => AuthDecision::Granted, Err(r) => AuthDecision::Unauthorized(r),
        }, None if is_secretless_task(&published.definition) => AuthDecision::Secretless,
        None => AuthDecision::Unauthorized(UnauthorizedReason::NoGrant),
    }
}
// ---------------------------------------------------------------------------
// 版本发布与回滚
// ---------------------------------------------------------------------------
/// 发布新版本：版本号在上一版基础上单调递增，内容哈希现算。
pub fn publish_version( task_id: &str, definition: Value, previous: Option<&PublishedVersion>, now_ms: i64, ) -> PublishedVersion {
    PublishedVersion {
        task_id: task_id.to_string(), version: previous.map(|p| p.version + 1).unwrap_or(1),
        content_hash: content_hash(&definition), published_at_ms: now_ms, definition, parent_version: previous.map(|p| p.version),
        rollback_of: None,
    }
}
/// 回滚：把旧版本定义重新发布为新版本（版本号取当前最大 +1），
/// 历史不改；新版本仍需重新授权（哈希回到旧值也不自动恢复旧授权）。
pub fn rollback_version( old: &PublishedVersion, current_max_version: u64, now_ms: i64, ) -> PublishedVersion {
    PublishedVersion {
        task_id: old.task_id.clone(), version: current_max_version.max(old.version) + 1,
        content_hash: content_hash(&old.definition), published_at_ms: now_ms, definition: old.definition.clone(),
        parent_version: Some(current_max_version.max(old.version)), rollback_of: Some(old.version),
    }
}
// ---------------------------------------------------------------------------
// Ansible recap
// ---------------------------------------------------------------------------
/// 步/目标级结果状态（Ansible recap 语义）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecapStatus {
    /// 已是期望状态，未产生变更。
    Ok,
    /// 产生了变更。
    Changed, Failed, Skipped,
    /// 崩溃/超时后无法确认，不假装成功也不盲目重跑。
    Unknown,
}
impl RecapStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok", Self::Changed => "changed", Self::Failed => "failed", Self::Skipped => "skipped",
            Self::Unknown => "unknown",
        }
    }
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "ok" => Some(Self::Ok), "changed" => Some(Self::Changed), "failed" => Some(Self::Failed),
            "skipped" => Some(Self::Skipped), "unknown" => Some(Self::Unknown), _ => None,
        }
    }
}
/// 一次运行的 recap 汇总；`unauthorized` 单独计数（同时计入 skipped）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recap {
    pub ok: usize, pub changed: usize, pub failed: usize, pub skipped: usize, pub unknown: usize,
    #[serde(default)]
    pub unauthorized: usize,
}
impl Recap {
    pub fn add(&mut self, status: RecapStatus) {
        match status {
            RecapStatus::Ok => self.ok += 1, RecapStatus::Changed => self.changed += 1, RecapStatus::Failed => self.failed += 1,
            RecapStatus::Skipped => self.skipped += 1, RecapStatus::Unknown => self.unknown += 1,
        }
    }
    pub fn add_unauthorized(&mut self) {
        self.unauthorized += 1;
        self.skipped += 1;
    }
    pub fn merge(&mut self, other: &Recap) {
        self.ok += other.ok;
        self.changed += other.changed;
        self.failed += other.failed;
        self.skipped += other.skipped;
        self.unknown += other.unknown;
        self.unauthorized += other.unauthorized;
    }
    pub fn total(&self) -> usize {
        self.ok + self.changed + self.failed + self.skipped + self.unknown
    }
    /// 幂等验收口径：连跑第二次应 changed=0 且无 failed/unknown。
    pub fn is_converged(&self) -> bool {
        self.changed == 0 && self.failed == 0 && self.unknown == 0
    }
    pub fn summary_line(&self) -> String {
        format!( "ok={} changed={} failed={} skipped={} unknown={}", self.ok, self.changed, self.failed, self.skipped, self.unknown
        )
    }
}
pub fn summarize_recap(statuses: impl IntoIterator<Item = RecapStatus>) -> Recap {
    let mut recap = Recap::default();
    for s in statuses {
        recap.add(s);
    } recap
}
// ---------------------------------------------------------------------------
// check_support 与 idempotency 声明表
// ---------------------------------------------------------------------------
/// 预演支持度（Ansible check mode）：不支持的动作预演时记 skipped，
/// 不假装能预判。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckSupport {
    /// 能查现状并算差异。
    Full,
    /// 只能部分预判，`note` 标注哪部分未知。
    Partial,
    /// 无法预演。
    None,
}
/// 幂等声明：天然幂等 / 带守卫参数才幂等 / 非幂等 / 无法判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Idempotency {
    Idempotent, Guarded, NonIdempotent, Unknown,
}
/// changed 判定方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedDetection {
    /// 状态比对（哈希/清单/现状）。
    StateCompare,
    /// 守卫命中（creates/removes/保留策略）。
    GuardHit,
    /// 无法判定，如实记 unknown，不默认报 changed。
    Undetectable,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionDeclaration {
    pub action: String, pub check_support: CheckSupport, pub idempotency: Idempotency, pub changed_detection: ChangedDetection,
    pub secretless: bool, pub dangerous: bool, pub note: &'static str,
} use ChangedDetection::*;
use CheckSupport as CS;
use Idempotency as ID;
/// 单动作声明。覆盖注册表全部动作 + `backup_files`；
/// 未知动作保守声明（check none、幂等 unknown），不编造支持。
pub fn action_declaration(action: &str) -> ActionDeclaration {
    let (check_support, idempotency, changed_detection, note) = match action {
        // 只读巡检/探测：查现状即结果，天然幂等。
        "url" | "dns" | "port_probe" | "cert_check" | "health" | "check"
        | "disk_analysis" | "slow_query" | "redis_bigkeys" | "condition" => {
            (CS::Full, ID::Idempotent, StateCompare, "只读探测，预演与真跑同路")
        } "patrol" => (CS::Full, ID::Idempotent, StateCompare, "只读巡检"),
        // 备份类：目标清单/哈希比对，重复跑收敛。
        "backup_files" => ( CS::Full, ID::Idempotent, StateCompare, "目标已存在同哈希报 ok 不重写", ), "backup_db" | "backup" => ( CS::Partial,
            ID::Guarded, GuardHit, "预演报目标目录与预计产物；保留份数轮换为守卫", ), "transfer" => ( CS::Full, ID::Guarded, StateCompare,
            "两端哈希比对；同哈希跳过传输", ), "compress" | "decompress" => ( CS::Partial, ID::Guarded, GuardHit, "产物已存在则跳过（creates 守卫）", ),
        "sync" => ( CS::Partial, ID::Guarded, StateCompare, "结构对比可预演，数据量只能估算；部分成功禁止整步盲重试", ),
        // 清理类：可列将删清单，保留策略为守卫。
        "cleanup_files" | "disk_cleanup_safe" => ( CS::Full, ID::Guarded, GuardHit, "预演列将删清单与总大小；保留天数/安全清单为守卫", ),
        "cleanup_data" => ( CS::Partial, ID::Guarded, GuardHit, "预演以 COUNT 预估将删行数；max_rows 为硬上限守卫", ), "restart_service" => (
            CS::Partial, ID::NonIdempotent, Undetectable, "预演只报当前服务状态；重启本身不可幂等判定", ), "sql" => ( CS::Partial, ID::NonIdempotent,
            Undetectable, "预演只报语句影响类型不执行；写 SQL 重复执行后果自负", ),
        // 命令/脚本：带 creates/removes 守卫才幂等（Ansible command 做法）。
        "local_command" | "script" | "terminal_script" | "ssh_command" | "docker_command" | "js_script" | "python" => ( CS::None,
            ID::Guarded, GuardHit, "无法预演；须 creates/removes 守卫参数才幂等，无守卫按非幂等对待", ),
        // 通知/报告：外部副作用，重复发即重复打扰。
        "notify" | "remind" => ( CS::None, ID::NonIdempotent, Undetectable, "发送即副作用，靠 occurrence 防重与幂等键对账", ), "report" => (
            CS::Partial, ID::Guarded, StateCompare, "落盘路径同内容不重写；发动态部分不可预演", ), "approval" => ( CS::None, ID::Unknown, Undetectable,
            "无人值守不自动通过，暂停等待人工审批", ), "loop" | "subtask" => ( CS::Partial, ID::Unknown, Undetectable, "幂等性取决于内层步骤，递归判定", ), _ => (
            CS::None, ID::Unknown, Undetectable, "未登记动作，保守声明不支持预演", ),
    };
    ActionDeclaration {
        action: action.to_string(), check_support, idempotency, changed_detection, secretless: is_secretless_action(action),
        dangerous: is_dangerous_action(action), note,
    }
}
/// 声明表全量：注册表动作 + backup_files，顺序与注册表一致。
pub fn action_declarations() -> Vec<ActionDeclaration> {
    let mut out: Vec<ActionDeclaration> = registry().iter().map(|s| action_declaration(s.action)).collect();
    if !out.iter().any(|d| d.action == "backup_files") {
        out.push(action_declaration("backup_files"));
    } out
}
// ---------------------------------------------------------------------------
// 配置 diff（before/after，密钥只显示将变更）
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Added, Removed, Changed,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffEntry {
    /// JSON 路径，如 `steps[0].config.path`。
    pub path: String, pub kind: DiffKind,
    /// 变更前摘要；密钥字段恒为 None（只显示「将变更」）。
    pub before: Option<String>, pub after: Option<String>, pub secret: bool,
}
fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    [ "password", "passwd", "secret", "token", "api_key", "apikey",
        "authorization", "credential", "private_key", "webhook", "cookie", ] .iter() .any(|s| k.contains(s))
}
fn summarize_value(v: &Value) -> String {
    let s = canonical_json(v);
    if s.chars().count() > 120 {
        format!("{}…", s.chars().take(120).collect::<String>())
    } else {
        s
    }
}
/// 两份 JSON 的结构化差异。对象递归比对、数组按下标比对；
/// 密钥字段只记「将变更」不带值。无差异返回空。
pub fn diff_json(before: &Value, after: &Value) -> Vec<DiffEntry> {
    let mut out = Vec::new();
    diff_at("", before, after, false, &mut out);
    out
}
fn diff_at(path: &str, before: &Value, after: &Value, secret: bool, out: &mut Vec<DiffEntry>) {
    if before == after {
        return;
    } match (before, after) {
        (Value::Object(b), Value::Object(a)) => {
            let keys: BTreeSet<&String> = b.keys().chain(a.keys()).collect();
            for k in keys {
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                let child_secret = secret || is_secret_key(k);
                match (b.get(k), a.get(k)) {
                    (Some(bv), Some(av)) => diff_at(&child, bv, av, child_secret, out), (Some(bv), None) => out.push(DiffEntry {
                        path: child, kind: DiffKind::Removed, before: (!child_secret).then(|| summarize_value(bv)), after: None,
                        secret: child_secret,
                    }), (None, Some(av)) => out.push(DiffEntry {
                        path: child, kind: DiffKind::Added, before: None, after: (!child_secret).then(|| summarize_value(av)),
                        secret: child_secret,
                    }), (None, None) => {}
                }
            }
        } (Value::Array(b), Value::Array(a)) => {
            for i in 0..b.len().max(a.len()) {
                let child = format!("{path}[{i}]");
                match (b.get(i), a.get(i)) {
                    (Some(bv), Some(av)) => diff_at(&child, bv, av, secret, out), (Some(bv), None) => out.push(DiffEntry {
                        path: child, kind: DiffKind::Removed, before: (!secret).then(|| summarize_value(bv)), after: None, secret,
                    }), (None, Some(av)) => out.push(DiffEntry {
                        path: child, kind: DiffKind::Added, before: None, after: (!secret).then(|| summarize_value(av)), secret,
                    }), (None, None) => {}
                }
            }
        } _ => out.push(DiffEntry {
            path: if path.is_empty() { "$".into() } else { path.to_string() }, kind: DiffKind::Changed,
            before: (!secret).then(|| summarize_value(before)), after: (!secret).then(|| summarize_value(after)), secret,
        }),
    }
}
/// diff 人读渲染：密钥行只显示「将变更」，不泄值。
pub fn render_diff(entries: &[DiffEntry]) -> String {
    entries .iter() .map(|e| {
            if e.secret {
                return format!("{}: 密钥将变更", e.path);
            } match e.kind {
                DiffKind::Added => format!("+ {}: {}", e.path, e.after.as_deref().unwrap_or("")), DiffKind::Removed => {
                    format!("- {}: {}", e.path, e.before.as_deref().unwrap_or(""))
                } DiffKind::Changed => format!( "~ {}: {} -> {}", e.path, e.before.as_deref().unwrap_or(""),
                    e.after.as_deref().unwrap_or("") ),
            }
        }) .collect::<Vec<_>>() .join("\n")
}
// ---------------------------------------------------------------------------
// 远程部署计划（systemd / cron 单元、路径、版本校验）
// ---------------------------------------------------------------------------
/// 语义版本比较（x.y.z，缺段按 0；非数字段按 0 保守处理）。
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn parts(v: &str) -> Vec<u64> {
        v.trim() .trim_start_matches('v') .split(['.', '-', '+']) .map(|p| p.parse::<u64>().unwrap_or(0)) .collect()
    } let (pa, pb) = (parts(a), parts(b));
    for i in 0..pa.len().max(pb.len()) {
        match pa.get(i).copied().unwrap_or(0).cmp(&pb.get(i).copied().unwrap_or(0)) {
            Ordering::Equal => continue, ord => return ord,
        }
    } Ordering::Equal
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteDeployInput {
    /// 远端主机标识（仅展示，如 ssh 连接名）。
    pub host_label: String,
    /// 远端安装目录（绝对路径，如 /home/user/.local/share/lmdesk）。
    pub install_dir: String,
    /// 将部署的 lm-worker 版本。
    pub worker_version: String,
    /// 任务所需最低 Worker 版本。
    pub min_worker_version: String,
    /// 远端已装版本（未知为 None，部署前探测后回填再校验）。
    pub remote_version: Option<String>, pub task_ids: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteDeployPlan {
    pub host_label: String, pub binary_path: String, pub data_dir: String, pub worker_dir: String, pub unit_name: String,
    /// systemd user service（常驻 daemon 形态）。
    pub systemd_service: String,
    /// 无 systemd 时的 cron 兜底行（oneshot 冷启动）。
    pub cron_line: String,
    /// 版本校验结论：远端过旧须先升级 Worker 再部署任务。
    pub version_ok: bool, pub version_note: String,
    /// 部署步骤（上层确认后经 SSH/SFTP 执行，本函数只生成计划）。
    pub steps: Vec<String>, pub errors: Vec<String>,
}
/// 生成远程部署计划：路径、systemd 单元、cron 兜底、版本校验。
/// 只生成计划不执行；部署前上层须先做 check 预览并经用户确认，
/// 凭证子集随授权包下发、远端 0600 落盘，不同步整个连接库。
pub fn remote_deploy_plan(input: &RemoteDeployInput) -> RemoteDeployPlan {
    let mut errors = Vec::new();
    let install_dir = input.install_dir.trim_end_matches('/').to_string();
    if !install_dir.starts_with('/') {
        errors.push(format!("install_dir 应为远端绝对路径：{}", input.install_dir));
    } if input.host_label.trim().is_empty() {
        errors.push("host_label 不能为空".into());
    } let binary_path = format!("{install_dir}/lm-worker");
    let data_dir = install_dir.clone();
    let worker_dir = format!("{install_dir}/worker");
    let unit_name = "lmdesk-worker.service".to_string();
    let systemd_service = format!( "[Unit]\nDescription=LmDesk 无人值守 Worker\nAfter=network-online.target\n\n\
         [Service]\nExecStart={binary_path} daemon --data-dir {data_dir}\n\
         Restart=on-failure\nRestartSec=10\n\n\
         [Install]\nWantedBy=default.target\n" );
    let cron_line = format!( "*/5 * * * * {binary_path} run --once --data-dir {data_dir} >> {worker_dir}/cron.log 2>&1" );
    let (version_ok, version_note) = match &input.remote_version {
        Some(remote) if compare_versions(remote, &input.min_worker_version) == Ordering::Less => ( false, format!(
                "远端 Worker {remote} 低于任务所需最低版本 {}，须先升级再部署任务", input.min_worker_version ), ),
        Some(remote) => (true, format!("远端 Worker {remote} 满足最低版本要求")), None => (
            compare_versions(&input.worker_version, &input.min_worker_version) != Ordering::Less,
            "远端版本未知，部署前须先探测（lm-worker status）再校验".into(), ),
    };
    if compare_versions(&input.worker_version, &input.min_worker_version) == Ordering::Less {
        errors.push(format!( "将部署的 Worker {} 低于任务所需最低版本 {}", input.worker_version, input.min_worker_version ));
    } let steps = vec![ format!("探测远端现状：已装版本、{unit_name} 状态、已有任务（check 预览）"),
        format!("上传 lm-worker {} 到 {binary_path} 并 chmod +x", input.worker_version),
        format!("创建 {worker_dir}/grants 与 {worker_dir}/published（0700）"), format!( "下发 {} 个任务的已发布版本与授权包（授权包 0600，凭证仅任务所需子集）",
            input.task_ids.len() ), format!("写入 ~/.config/systemd/user/{unit_name} 并 systemctl --user enable --now"),
        "无 systemd 时改用 cron 兜底行（run --once）".into(), "回读验证：heartbeat.json 新鲜且 status 正常才算部署完成".into(),
        "结果回传：本机定期 SFTP 拉取 results.jsonl 增量（默认）".into(), ];
    RemoteDeployPlan {
        host_label: input.host_label.clone(), binary_path, data_dir, worker_dir, unit_name, systemd_service, cron_line,
        version_ok: version_ok && errors.is_empty(), version_note, steps, errors,
    }
}
// ---------------------------------------------------------------------------
// 学习租约与快照新鲜度
// ---------------------------------------------------------------------------
/// 学习单写者租约：Worker 心跳新鲜时学习写入归 Worker，
/// GUI 退化为读卡片 + 写反馈；租约过期才可接管，防交接瞬间双写基线。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LearnLease {
    pub owner: String, pub acquired_at_ms: i64, pub heartbeat_at_ms: i64, pub expires_at_ms: i64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseDecision {
    /// 无租约，可获取。
    Acquire,
    /// 自己持有，续租。
    Renew,
    /// 他人租约已过期，可接管。
    TakeoverExpired { previous_owner: String },
    /// 他人持有且未过期，本轮只读不写。
    HeldByOther { owner: String, expires_at_ms: i64 },
}
pub fn lease_decision( existing: Option<&LearnLease>, me: &str, now_ms: i64, ) -> LeaseDecision {
    match existing {
        None => LeaseDecision::Acquire, Some(l) if l.owner == me => LeaseDecision::Renew,
        Some(l) if now_ms > l.expires_at_ms => LeaseDecision::TakeoverExpired {
            previous_owner: l.owner.clone(),
        }, Some(l) => LeaseDecision::HeldByOther {
            owner: l.owner.clone(), expires_at_ms: l.expires_at_ms,
        },
    }
}
pub fn make_lease(owner: &str, now_ms: i64, ttl_ms: i64) -> LearnLease {
    LearnLease {
        owner: owner.to_string(), acquired_at_ms: now_ms, heartbeat_at_ms: now_ms, expires_at_ms: now_ms + ttl_ms.max(1),
    }
}
/// GUI 同步的元数据快照默认新鲜期：7 天。
pub const SNAPSHOT_MAX_AGE_MS: i64 = 7 * 24 * 3600 * 1000;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotFreshness {
    Fresh { age_ms: i64 }, Stale { age_ms: i64 }, Missing,
}
impl SnapshotFreshness {
    /// 卡片依据文案：过期如实标注，不假装实时。
    pub fn label(&self) -> String {
        match self {
            Self::Fresh { .. } => "连接清单快照新鲜".into(), Self::Stale { age_ms } => {
                format!("基于 {} 天前的连接清单快照", (age_ms / 86_400_000).max(1))
            } Self::Missing => "无连接清单快照，仅本机信号".into(),
        }
    }
}
pub fn snapshot_freshness( synced_at_ms: Option<i64>, now_ms: i64, max_age_ms: i64, ) -> SnapshotFreshness {
    match synced_at_ms {
        None => SnapshotFreshness::Missing, Some(t) => {
            let age = (now_ms - t).max(0);
            if age <= max_age_ms {
                SnapshotFreshness::Fresh { age_ms: age }
            } else {
                SnapshotFreshness::Stale { age_ms: age }
            }
        }
    }
}
// ---------------------------------------------------------------------------
// 授权包加解密与 Worker 密钥文件（0600）
// ---------------------------------------------------------------------------
/// 生成 Worker 专属密钥（32 字节随机）。优先进系统钥匙串，
/// 无钥匙串环境退回 0600 文件并在界面明示降级。
pub fn generate_worker_key() -> [u8; 32] {
    use rand::RngCore as _;
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    key
}
/// 加密授权包凭证子集，返回 base64(nonce‖密文) 写进
/// `Grant.payload_encrypted_b64`。
pub fn encrypt_payload(key: &[u8; 32], plaintext: &str) -> Result<String> {
    crate::encrypt_str(key, plaintext)
}
pub fn decrypt_payload(key: &[u8; 32], encoded_b64: &str) -> Result<String> {
    crate::decrypt_str(key, encoded_b64)
}
/// 密钥文件权限语义：仅属主读写（0600）。组/其他任何位都算不合规。
pub const KEY_FILE_MODE: u32 = 0o600;
pub fn key_file_mode_ok(mode: u32) -> bool {
    mode & 0o777 == KEY_FILE_MODE
}
/// 写密钥文件（Unix 以 0600 创建并复核权限；非 Unix 靠 ACL，
/// 本函数不假装校验）。密钥只落这一份，不进日志/结果。
pub fn write_key_file(path: &Path, key: &[u8; 32]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        // A07：创建时即 0600；已存在文件先收紧权限并复核，
        // 再写入密钥，权限失败明确报错不静默降级。
        let mut f = std::fs::OpenOptions::new() .write(true) .create(true) .truncate(true) .mode(KEY_FILE_MODE) .open(path)?;
        f.set_permissions(std::fs::Permissions::from_mode(KEY_FILE_MODE))
            .map_err(|e| CoreError::Invalid(format!("设置 Worker 密钥文件私有权限失败：{e}")))?;
        let mode = f.metadata()?.permissions().mode();
        if !key_file_mode_ok(mode) {
            return Err(CoreError::Invalid(format!(
                "Worker 密钥文件权限应为 0600，当前 {:o}，拒绝写入",
                mode & 0o777
            )));
        }
        f.write_all(key)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, key)?;
    } Ok(())
}
/// 读密钥文件；Unix 下权限不是 0600 直接拒绝（防同机其他用户读密钥）。
pub fn read_key_file(path: &Path) -> Result<[u8; 32]> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(path)?.permissions().mode();
        if !key_file_mode_ok(mode) {
            return Err(CoreError::Invalid(format!( "Worker 密钥文件权限应为 0600，当前 {:o}，拒绝读取", mode & 0o777 )));
        }
    } let bytes = std::fs::read(path)?;
    bytes .try_into() .map_err(|_| CoreError::Invalid("Worker 密钥文件长度应为 32 字节".into()))
}
// ---------------------------------------------------------------------------
// W02/W04/W05：条件语义、不支持特性、撤销状态、常驻租约（审计修复）
// ---------------------------------------------------------------------------
/// 步骤条件是否允许执行，与桌面执行器同口径：空/success 看前步
/// 成功（首步无前步按成功），failure 看前步失败，always 恒跑；
/// 其它条件值是复杂条件，Worker 不臆测（发布前拒绝，见
/// [`unsupported_worker_features`]）。
pub fn step_condition_allows(condition: &str, prev_ok: Option<bool>) -> bool {
    match condition.trim() {
        "" | "success" => prev_ok.unwrap_or(true),
        "failure" => !prev_ok.unwrap_or(true),
        "always" => true,
        _ => false,
    }
}

/// 定义里 Worker 顺序解释器暂不支持、发布前必须拒绝的特性清单
/// （空 = 可发布）。含：依赖边/汇合、并行组、审批、复杂条件、
/// 回滚、重试、loop/subtask 嵌套、非字面 condition 表达式。
/// 这些任务仍由桌面执行器执行，Worker 不得降级顺序乱跑。
pub fn unsupported_worker_features(definition: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String, out: &mut Vec<String>| {
        if !out.contains(&s) { out.push(s); }
    };
    // 顶层/规格层依赖边
    for ptr in ["/edges", "/dependencies", "/spec/edges",
        "/spec/dependencies", "/payload/spec/edges",
        "/payload/spec/dependencies"] {
        if definition.pointer(ptr).and_then(Value::as_array)
            .map(|a| !a.is_empty()).unwrap_or(false)
        {
            push("依赖边/汇合（DAG）".into(), &mut out);
        }
    }
    let steps = definition.get("steps").and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .or_else(|| definition.pointer("/payload/spec/steps")
            .and_then(Value::as_array));
    if let Some(steps) = steps {
        for (i, step) in steps.iter().enumerate() {
            let label = step.get("name").and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("第 {} 步", i + 1));
            let action = step.get("action").and_then(Value::as_str)
                .unwrap_or("");
            if action == "approval"
                || step.get("approval").and_then(Value::as_bool) == Some(true)
            {
                push(format!("{label}：审批屏障"), &mut out);
            }
            if step.get("parallel_group").and_then(Value::as_str)
                .map(|s| !s.trim().is_empty()).unwrap_or(false)
            {
                push(format!("{label}：并行组"), &mut out);
            }
            for key in ["depends_on", "dependencies", "join", "join_policy"] {
                let v = step.get(key);
                let present = match v {
                    Some(Value::Array(a)) => !a.is_empty(),
                    Some(Value::String(s)) => !s.trim().is_empty()
                        && s.trim() != "all",
                    Some(Value::Null) | None => false,
                    Some(_) => true,
                };
                if present {
                    push(format!("{label}：依赖边/汇合策略"), &mut out);
                }
            }
            let cond = step.get("condition").and_then(Value::as_str)
                .unwrap_or("").trim();
            if !matches!(cond, "" | "success" | "failure" | "always") {
                push(format!("{label}：复杂条件「{cond}」"), &mut out);
            }
            let rollback = step.get("rollback");
            let has_rollback = match rollback {
                Some(Value::String(s)) => !s.trim().is_empty(),
                Some(Value::Object(_)) => true,
                _ => false,
            };
            if has_rollback {
                push(format!("{label}：失败回滚/补偿"), &mut out);
            }
            if step.get("retry_count").and_then(Value::as_u64)
                .unwrap_or(0) > 0
                || step.pointer("/config/retry_count")
                    .and_then(Value::as_u64).unwrap_or(0) > 0
            {
                push(format!("{label}：失败重试策略"), &mut out);
            }
            if matches!(action, "loop" | "subtask") {
                push(format!("{label}：{action} 嵌套执行"), &mut out);
            }
            if action == "condition" {
                let expr = step.pointer("/config/expr")
                    .or_else(|| step.pointer("/config/expression"))
                    .and_then(Value::as_str).unwrap_or("")
                    .trim().to_ascii_lowercase();
                if !matches!(expr.as_str(), "true" | "false") {
                    push(format!("{label}：条件表达式求值"), &mut out);
                }
            }
        }
    }
    out
}

/// 撤销名单读取状态（W05）：区分未建立/无记录/正常/不可读/
/// 解析失败。不可读与解析失败进受限状态，绝不当空集合放行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevokedState {
    /// revoked.json 不存在：从未建立过撤销记录。
    NotEstablished,
    /// 文件存在且为空集合。
    Empty,
    Loaded(BTreeSet<String>),
    Unreadable(String),
    ParseFailed(String),
}
impl RevokedState {
    pub fn ids(&self) -> BTreeSet<String> {
        match self {
            Self::Loaded(s) => s.clone(),
            _ => BTreeSet::new(),
        }
    }
    /// 受限原因（不可读/解析失败时 Some，执行必须停）。
    pub fn restricted_reason(&self) -> Option<String> {
        match self {
            Self::Unreadable(e) => Some(format!(
                "撤销记录不可读（{e}），Worker 进入受限状态，未执行")),
            Self::ParseFailed(e) => Some(format!(
                "撤销记录解析失败（{e}），Worker 进入受限状态，未执行")),
            _ => None,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotEstablished => "not_established",
            Self::Empty => "empty",
            Self::Loaded(_) => "loaded",
            Self::Unreadable(_) => "unreadable",
            Self::ParseFailed(_) => "parse_failed",
        }
    }
}
/// 严格解析 revoked.json 文本：数组（元素为 task_id 字符串或含
/// task_id 的对象）或 {revoked:[...]} 包装；任何坏元素都报错，
/// 不静默跳过（跳过一条撤销记录等于放行一个已撤销任务）。
pub fn parse_revoked_ids_strict(text: &str)
    -> std::result::Result<BTreeSet<String>, String>
{
    let v: Value = serde_json::from_str(text)
        .map_err(|e| format!("JSON 无效：{e}"))?;
    let items = match &v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => match o.get("revoked") {
            Some(Value::Array(a)) => a.clone(),
            _ => return Err("顶层须为数组或 {revoked:[...]}".into()),
        },
        _ => return Err("顶层须为数组或 {revoked:[...]}".into()),
    };
    let mut out = BTreeSet::new();
    for (i, it) in items.iter().enumerate() {
        match it {
            Value::String(s) if !s.trim().is_empty() => {
                out.insert(s.clone());
            }
            Value::Object(o) => {
                let id = o.get("task_id").and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| format!("第 {} 条撤销记录缺 task_id", i + 1))?;
                out.insert(id.to_string());
            }
            _ => return Err(format!("第 {} 条撤销记录形状无效", i + 1)),
        }
    }
    Ok(out)
}
/// 带撤销状态的授权判定：受限状态一律未授权（fail-closed）。
pub fn authorize_task_with_revoked_state(
    grant: Option<&Grant>, published: &PublishedVersion,
    revoked: &RevokedState, now_ms: i64,
) -> AuthDecision {
    if let Some(reason) = revoked.restricted_reason() {
        return AuthDecision::Unauthorized(
            UnauthorizedReason::RevokedStateUnknown(reason));
    }
    authorize_task(grant, published, &revoked.ids(), now_ms)
}

/// 常驻租约判定（W04）：只有 daemon 模式、心跳新鲜、租约未过期、
/// 具备 schedule 能力、版本与 GUI 一致、且不是 GUI 自己写的
/// 心跳，才算 Worker 在线可让位。oneshot 心跳永远不构成租约。
pub fn worker_lease_online(hb: &Value, now_ms: i64, gui_pid: u64,
    expected_version: Option<&str>) -> bool {
    if hb.get("mode").and_then(Value::as_str) != Some("daemon") {
        return false;
    }
    let pid = hb.get("pid").and_then(Value::as_u64).unwrap_or(0);
    if pid == 0 || pid == gui_pid {
        return false;
    }
    let at = hb.get("heartbeat_at_ms").and_then(Value::as_i64)
        .unwrap_or(0);
    if at <= 0 || now_ms - at > 30_000 || at > now_ms + 60_000 {
        return false;
    }
    let lease_until = hb.get("lease_until_ms").and_then(Value::as_i64)
        .unwrap_or(0);
    if lease_until <= now_ms {
        return false;
    }
    let caps = hb.get("capabilities").and_then(Value::as_array);
    let has_schedule = caps.map(|a| a.iter()
        .any(|c| c.as_str() == Some("schedule"))).unwrap_or(false);
    if !has_schedule {
        return false;
    }
    if let Some(want) = expected_version {
        if hb.get("version").and_then(Value::as_str) != Some(want) {
            return false;
        }
    }
    true
}
// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn def_url() -> Value {
        json!({"interval_secs": 300, "steps": [ {"action": "url", "config": {"url": "https://example.com", "method": "GET"}}
        ]})
    }
    fn grant_for(p: &PublishedVersion) -> Grant {
        Grant {
            task_id: p.task_id.clone(), version: p.version, content_hash: p.content_hash.clone(), asset_ids: vec![],
            actions: vec!["url".into()], expires_at_ms: 10_000, dangerous_confirmed: false, revoked: false,
            payload_encrypted_b64: None,
        }
    }
    #[test]
    fn canonical_hash_ignores_key_order_and_number_form() {
        let a = json!({"b": 1, "a": [1.0, {"y": 2, "x": "s"}]});
        let b = json!({"a": [1, {"x": "s", "y": 2}], "b": 1.0});
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(content_hash(&a), content_hash(&b));
        assert_ne!(content_hash(&a), content_hash(&json!({"a": 1})));
        assert_eq!(content_hash(&a).len(), 64);
    }
    #[test]
    fn grant_validation_paths() {
        let p = publish_version("t1", def_url(), None, 1000);
        let g = grant_for(&p);
        let none = BTreeSet::new();
        assert!(validate_grant(&g, &p, &none, 2000).is_ok());
        // 过期 / 吊销 / 哈希不符 / 版本不符
        assert_eq!(validate_grant(&g, &p, &none, 10_001), Err(UnauthorizedReason::Expired));
        let revoked: BTreeSet<String> = ["t1".to_string()].into_iter().collect();
        assert_eq!(validate_grant(&g, &p, &revoked, 2000), Err(UnauthorizedReason::Revoked));
        let mut bad = g.clone();
        bad.content_hash = "0".repeat(64);
        assert_eq!(validate_grant(&bad, &p, &none, 2000), Err(UnauthorizedReason::HashMismatch));
        // 发布文件定义被改、哈希未更新 -> 同样哈希不符
        let mut tampered = p.clone();
        tampered.definition = json!({"steps": [{"action": "local_command", "config": {}}]});
        assert_eq!( validate_grant(&g, &tampered, &none, 2000), Err(UnauthorizedReason::HashMismatch) );
        let mut bad_v = g.clone();
        bad_v.version = 9;
        assert_eq!(validate_grant(&bad_v, &p, &none, 2000), Err(UnauthorizedReason::VersionMismatch));
        // 动作超出清单
        let mut narrow = g.clone();
        narrow.actions = vec!["dns".into()];
        assert!(matches!( validate_grant(&narrow, &p, &none, 2000), Err(UnauthorizedReason::ActionNotGranted(_)) ));
    }
    #[test]
    fn dangerous_needs_separate_confirmation() {
        let def = json!({"steps": [{"action": "cleanup_data", "config": {"table": "t"}}]});
        let p = publish_version("t2", def, None, 0);
        let mut g = grant_for(&p);
        g.actions = vec!["cleanup_data".into()];
        g.expires_at_ms = 0;
        assert_eq!( validate_grant(&g, &p, &BTreeSet::new(), 1), Err(UnauthorizedReason::DangerousNotConfirmed) );
        g.dangerous_confirmed = true;
        assert!(validate_grant(&g, &p, &BTreeSet::new(), 1).is_ok());
        assert!(is_dangerous_action("local_command"));
        assert!(!is_dangerous_action("url"));
    }
    #[test]
    fn secretless_tier判定() {
        assert!(is_secretless_task(&def_url()));
        // url 写方法不算无密钥直跑
        let post = json!({"steps": [{"action": "url", "config": {"method": "POST"}}]});
        assert!(!is_secretless_task(&post));
        // 引用连接目标不算 C 档
        let with_asset = json!({"asset_ids": ["a1"], "steps": [{"action": "health", "config": {}}]});
        assert!(!is_secretless_task(&with_asset));
        let cmd = json!({"steps": [{"action": "local_command", "config": {}}]});
        assert!(!is_secretless_task(&cmd));
        // 无授权包：C 档直跑、非 C 档 unauthorized；吊销对 C 档也生效
        let p = publish_version("t1", def_url(), None, 0);
        assert_eq!(authorize_task(None, &p, &BTreeSet::new(), 1), AuthDecision::Secretless);
        let revoked: BTreeSet<String> = ["t1".to_string()].into_iter().collect();
        assert!(matches!( authorize_task(None, &p, &revoked, 1), AuthDecision::Unauthorized(UnauthorizedReason::Revoked) ));
        let p2 = publish_version("t3", cmd, None, 0);
        assert_eq!( authorize_task(None, &p2, &BTreeSet::new(), 1), AuthDecision::Unauthorized(UnauthorizedReason::NoGrant) );
    }
    #[test]
    fn publish_and_rollback_as_new_version() {
        let v1 = publish_version("t", json!({"steps": []}), None, 100);
        let v2 = publish_version("t", json!({"steps": [{"action": "dns"}]}), Some(&v1), 200);
        assert_eq!((v1.version, v2.version, v2.parent_version), (1, 2, Some(1)));
        let back = rollback_version(&v1, v2.version, 300);
        assert_eq!(back.version, 3);
        assert_eq!(back.rollback_of, Some(1));
        assert_eq!(back.content_hash, v1.content_hash);
        assert_eq!(back.definition, v1.definition);
    }
    #[test]
    fn recap汇总() {
        let mut r = summarize_recap([RecapStatus::Ok, RecapStatus::Changed, RecapStatus::Ok]);
        r.add_unauthorized();
        assert_eq!((r.ok, r.changed, r.skipped, r.unauthorized), (2, 1, 1, 1));
        assert!(!r.is_converged());
        assert!(summarize_recap([RecapStatus::Ok, RecapStatus::Skipped]).is_converged());
        assert_eq!(r.summary_line(), "ok=2 changed=1 failed=0 skipped=1 unknown=0");
        assert_eq!(RecapStatus::from_str("changed"), Some(RecapStatus::Changed));
    }
    #[test]
    fn declarations_cover_registry() {
        let decls = action_declarations();
        for spec in registry() {
            assert!(decls.iter().any(|d| d.action == spec.action), "缺声明 {}", spec.action);
        } assert!(decls.iter().any(|d| d.action == "backup_files"));
        let bf = action_declaration("backup_files");
        assert_eq!(bf.check_support, CheckSupport::Full);
        assert_eq!(bf.idempotency, Idempotency::Idempotent);
        assert!(bf.secretless);
        assert_eq!(action_declaration("notify").check_support, CheckSupport::None);
        assert_eq!(action_declaration("不存在").idempotency, Idempotency::Unknown);
    }
    #[test]
    fn diff_hides_secrets() {
        let before = json!({"steps": [{"action": "url", "config": {"url": "a", "api_key": "old"}}], "n": 1});
        let after = json!({"steps": [{"action": "url", "config": {"url": "b", "api_key": "new"}}], "n": 1, "extra": true});
        let entries = diff_json(&before, &after);
        let rendered = render_diff(&entries);
        assert!(rendered.contains("密钥将变更"), "{rendered}");
        assert!(!rendered.contains("old") && !rendered.contains("new\""), "{rendered}");
        assert!(entries.iter().any(|e| e.path == "extra" && e.kind == DiffKind::Added));
        assert!(diff_json(&before, &before).is_empty());
    }
    #[test]
    fn remote_plan_and_version_check() {
        let plan = remote_deploy_plan(&RemoteDeployInput {
            host_label: "prod-1".into(), install_dir: "/home/u/.local/share/lmdesk".into(), worker_version: "0.2.0".into(),
            min_worker_version: "0.1.6".into(), remote_version: Some("0.1.0".into()), task_ids: vec!["t1".into()],
        });
        assert!(!plan.version_ok);
        assert!(plan.systemd_service.contains("daemon --data-dir"));
        assert!(plan.cron_line.contains("run --once"));
        assert_eq!(plan.binary_path, "/home/u/.local/share/lmdesk/lm-worker");
        assert_eq!(compare_versions("v0.10.0", "0.9.9"), Ordering::Greater);
        assert_eq!(compare_versions("1.0", "1.0.0"), Ordering::Equal);
        let bad = remote_deploy_plan(&RemoteDeployInput {
            host_label: String::new(), install_dir: "relative".into(), worker_version: "0.1.0".into(),
            min_worker_version: "0.2.0".into(), remote_version: None, task_ids: vec![],
        });
        assert!(!bad.errors.is_empty() && !bad.version_ok);
    }
    #[test]
    fn lease_and_snapshot() {
        let lease = make_lease("worker", 1000, 60_000);
        assert_eq!(lease_decision(None, "worker", 0), LeaseDecision::Acquire);
        assert_eq!(lease_decision(Some(&lease), "worker", 2000), LeaseDecision::Renew);
        assert!(matches!( lease_decision(Some(&lease), "gui", 2000), LeaseDecision::HeldByOther { .. } ));
        assert!(matches!( lease_decision(Some(&lease), "gui", 100_000), LeaseDecision::TakeoverExpired { .. } ));
        assert!(matches!( snapshot_freshness(Some(0), 1000, SNAPSHOT_MAX_AGE_MS), SnapshotFreshness::Fresh { .. } ));
        let stale = snapshot_freshness(Some(0), SNAPSHOT_MAX_AGE_MS + 86_400_000, SNAPSHOT_MAX_AGE_MS);
        assert!(stale.label().contains("天前"));
        assert_eq!(snapshot_freshness(None, 0, 1), SnapshotFreshness::Missing);
    }
    #[test]
    fn payload_crypto_and_key_file() {
        let key = generate_worker_key();
        let enc = encrypt_payload(&key, "{\"password\":\"x\"}").unwrap();
        assert!(!enc.contains("password"));
        assert_eq!(decrypt_payload(&key, &enc).unwrap(), "{\"password\":\"x\"}");
        assert!(decrypt_payload(&generate_worker_key(), &enc).is_err());
        assert!(key_file_mode_ok(0o600));
        assert!(!key_file_mode_ok(0o644));
        let dir = std::env::temp_dir().join(format!("lm-worker-key-{}", uuid::Uuid::new_v4()));
        let path = dir.join("worker.key");
        write_key_file(&path, &key).unwrap();
        assert_eq!(read_key_file(&path).unwrap(), key);
        // A07：已存在宽权限文件重写时先收紧到 0600 再写入
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read_key_file(&path).is_err());
            write_key_file(&path, &key).unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert!(key_file_mode_ok(mode), "{:o}", mode & 0o777);
            assert_eq!(read_key_file(&path).unwrap(), key);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read_key_file(&path).is_err());
        } let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn revoked_parse_and_slot() {
        let ids = parse_revoked_ids(r#"["a", {"task_id": "b", "at_ms": 1}, 42]"#);
        assert_eq!(ids.len(), 2);
        assert!(parse_revoked_ids("not json").is_empty());
        assert_eq!(slot_start_ms(305_000, 300), 300_000);
        assert_eq!(definition_interval_secs(&def_url()), Some(300));
    }

    #[test]
    fn condition_semantics_match_desktop() {
        assert!(step_condition_allows("", None));
        assert!(step_condition_allows("success", Some(true)));
        assert!(!step_condition_allows("success", Some(false)));
        assert!(step_condition_allows("failure", Some(false)));
        assert!(!step_condition_allows("failure", None));
        assert!(step_condition_allows("always", Some(false)));
        assert!(!step_condition_allows("prev.output > 1", Some(true)));
    }
    #[test]
    fn unsupported_features_detected() {
        let ok = json!({"steps": [
            {"action": "condition", "config": {"expr": "false"}},
            {"action": "notify", "condition": "success", "config": {}},
            {"action": "notify", "condition": "failure", "config": {}}]});
        assert!(unsupported_worker_features(&ok).is_empty(),
            "{:?}", unsupported_worker_features(&ok));
        for (def, needle) in [
            (json!({"steps": [{"action": "notify", "parallel_group": "g"}]}), "并行组"),
            (json!({"steps": [{"action": "approval"}]}), "审批"),
            (json!({"steps": [{"action": "notify", "approval": true}]}), "审批"),
            (json!({"steps": [{"action": "notify", "depends_on": ["s1"]}]}), "依赖边"),
            (json!({"steps": [{"action": "notify", "condition": "x>1"}]}), "复杂条件"),
            (json!({"steps": [{"action": "notify", "rollback": "s0"}]}), "回滚"),
            (json!({"steps": [{"action": "notify", "retry_count": 2}]}), "重试"),
            (json!({"steps": [{"action": "loop", "config": {}}]}), "嵌套"),
            (json!({"steps": [{"action": "condition",
                "config": {"expr": "cpu > 90"}}]}), "条件表达式"),
            (json!({"payload": {"spec": {"edges": [{"from": "a"}],
                "steps": [{"action": "notify"}]}},
                "steps": [{"action": "notify"}]}), "依赖边"),
        ] {
            let f = unsupported_worker_features(&def);
            assert!(f.iter().any(|x| x.contains(needle)),
                "{needle} not in {f:?}");
        }
    }
    #[test]
    fn revoked_strict_and_restricted() {
        assert_eq!(parse_revoked_ids_strict(r#"["a", {"task_id": "b"}]"#)
            .unwrap().len(), 2);
        assert_eq!(parse_revoked_ids_strict(r#"{"revoked": ["a"]}"#)
            .unwrap().len(), 1);
        assert!(parse_revoked_ids_strict("[]").unwrap().is_empty());
        assert!(parse_revoked_ids_strict("not json").is_err());
        assert!(parse_revoked_ids_strict(r#"[{"at_ms": 1}]"#).is_err());
        assert!(parse_revoked_ids_strict(r#"[42]"#).is_err());
        assert!(parse_revoked_ids_strict(r#"{"x": 1}"#).is_err());
        let p = publish_version("t1", def_url(), None, 1000);
        let g = grant_for(&p);
        for state in [RevokedState::Unreadable("权限".into()),
                      RevokedState::ParseFailed("坏 JSON".into())] {
            assert!(state.restricted_reason().is_some());
            assert!(!authorize_task_with_revoked_state(
                Some(&g), &p, &state, 2000).is_authorized());
            // C 档同样受限
            assert!(!authorize_task_with_revoked_state(
                None, &p, &state, 2000).is_authorized());
        }
        assert!(authorize_task_with_revoked_state(
            Some(&g), &p, &RevokedState::NotEstablished, 2000)
            .is_authorized());
        assert!(authorize_task_with_revoked_state(
            Some(&g), &p, &RevokedState::Empty, 2000).is_authorized());
    }
    #[test]
    fn lease_requires_daemon_capability_version() {
        let now = 1_000_000i64;
        let hb = json!({"mode": "daemon", "pid": 42,
            "heartbeat_at_ms": now - 1000, "lease_until_ms": now + 14_000,
            "capabilities": ["schedule", "learn"], "version": "0.1.6"});
        assert!(worker_lease_online(&hb, now, 7, Some("0.1.6")));
        let mut oneshot = hb.clone();
        oneshot["mode"] = json!("oneshot");
        assert!(!worker_lease_online(&oneshot, now, 7, Some("0.1.6")),
            "oneshot 心跳不构成租约");
        let mut expired = hb.clone();
        expired["lease_until_ms"] = json!(now - 1);
        assert!(!worker_lease_online(&expired, now, 7, None));
        let mut nocap = hb.clone();
        nocap["capabilities"] = json!(["learn"]);
        assert!(!worker_lease_online(&nocap, now, 7, None));
        assert!(!worker_lease_online(&hb, now, 7, Some("0.1.7")),
            "版本不一致不让位");
        assert!(!worker_lease_online(&hb, now, 42, None),
            "GUI 自己写的心跳不算 Worker 在线");
        assert!(!worker_lease_online(&hb, now + 60_000, 7, None),
            "心跳过期不在线");
    }
}
