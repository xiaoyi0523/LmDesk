//! 无人值守 Worker 的 GUI 侧：任务发布版本、逐任务授权/吊销、
//! 心跳与学习状态、执行结果 recap、配置差异预览（check，零副作用）、
//! 远程部署计划预览。方案见《LmDesk无人值守Worker方案》。
//!
//! 文件契约（数据目录 worker/ 子目录，数据目录解析复用
//! settings_backend::lmdesk_home，与连接库/worker-status.json 同根）：
//! - published/<task_id>.json {task_id,version,content_hash,
//!   published_at_ms,definition}：不可变发布版本，definition 为
//!   SecretRef 形态（明文密钥已掩码），content_hash 为规范化 JSON
//!   （键排序、去易变字段）的 sha256 十六进制。
//! - grants/<task_id>.json {task_id,version,content_hash,asset_ids,
//!   actions,expires_at_ms,dangerous_confirmed,revoked,
//!   payload_encrypted_b64,...}：逐任务授权包，0600 落盘。
//!   payload 明文为 {assets:[目标连接凭证子集],resolved_payload:
//!   任务密钥还原后的 payload,manifest:[凭证清单语义]}，经
//!   lm_core::worker_unattended::encrypt_payload 用 Worker 专属
//!   密钥 AES-256-GCM 加密（base64(nonce‖密文)）；密钥在
//!   worker/worker.key（32 字节随机，0600，首次授权时生成，与
//!   授权包分离存放）。内容哈希/危险判定/check 声明/diff/远程
//!   计划均复用 lm_core::worker_unattended 纯逻辑，与 Worker
//!   本体同口径；不明文存主密码、不解锁整个连接库。
//!   definition 为 Worker 形状 {name,kind,interval_secs,steps,
//!   targets,asset_ids,action/config,payload,schedule,...}：
//!   steps/targets/asset_ids 展平到顶层供 Worker 直接执行，
//!   payload 保留 SecretRef 形态全量定义。
//! - revoked.json：[{task_id,revoked_at_ms,version,content_hash}]
//!   吊销记录（读时兼容 {revoked:[...]} 形状）。
//! - heartbeat.json / learn-status.json / results.jsonl /
//!   outbox.jsonl：由 Worker 写入，本侧只读展示（字段解析做兼容）。
use crate::*;
use lm_core::worker_unattended as wu;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// 与调度让位同一口径：心跳线程每 5 秒写，30 秒内算在线。
const HEARTBEAT_FRESH_MS: i64 = 30_000;
const DEFAULT_GRANT_DAYS: u32 = 90;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
fn worker_dir() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("worker")
}
/// task_id 直接拼文件名：只允许安全字符，拒绝路径穿越。
fn task_file(dir: &Path, task_id: &str) -> Result<PathBuf, String> {
    let id = task_id.trim();
    if id.is_empty() || id == "." || id == ".."
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!("任务 id 不适合作为文件名：{task_id}"));
    }
    Ok(dir.join(format!("{id}.json")))
}
fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}
fn write_json_atomic(path: &Path, value: &Value, private: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(friendly)?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(value).map_err(friendly)?;
    // A07：私有文件创建时即 0600，已存在先收紧复核再写内容，
    // 权限失败明确报错（不再写后尝试设权限且忽略失败）。
    {
        use std::io::Write as _;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(friendly)?;
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::PermissionsExt as _;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("设置授权文件私有权限失败：{e}"))?;
            let mode = f.metadata().map_err(friendly)?.permissions().mode();
            if mode & 0o777 != 0o600 {
                return Err(format!(
                    "授权文件权限应为 0600，当前 {:o}，拒绝写入",
                    mode & 0o777
                ));
            }
        }
        f.write_all(body.as_bytes()).map_err(friendly)?;
    }
    std::fs::rename(&tmp, path).map_err(friendly)
}
fn list_json_dir(dir: &Path) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") { continue; }
            if let (Some(stem), Some(v)) = (
                p.file_stem().and_then(|x| x.to_str()).map(str::to_string),
                read_json(&p),
            ) {
                let id = v.get("task_id").and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty()).unwrap_or(&stem).to_string();
                out.insert(id, v);
            }
        }
    }
    out
}
fn published_map() -> BTreeMap<String, Value> { list_json_dir(&worker_dir().join("published")) }
fn grants_map() -> BTreeMap<String, Value> { list_json_dir(&worker_dir().join("grants")) }
fn revoked_list() -> Vec<Value> {
    match read_json(&worker_dir().join("revoked.json")) {
        Some(Value::Array(a)) => a,
        Some(v) => v.get("revoked").and_then(|x| x.as_array()).cloned().unwrap_or_default(),
        None => Vec::new(),
    }
}
/// 撤销记录状态（W05）：区分未建立/空/正常/不可读/解析失败，
/// 与 Worker 同口径严格解析。
fn revoked_state() -> wu::RevokedState {
    match std::fs::read_to_string(worker_dir().join("revoked.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            wu::RevokedState::NotEstablished
        }
        Err(e) => wu::RevokedState::Unreadable(e.to_string()),
        Ok(text) => match wu::parse_revoked_ids_strict(&text) {
            Ok(ids) if ids.is_empty() => wu::RevokedState::Empty,
            Ok(ids) => wu::RevokedState::Loaded(ids),
            Err(e) => wu::RevokedState::ParseFailed(e),
        },
    }
}
/// 写 revoked.json 前守卫：现有文件损坏/不可读时拒绝覆盖，
/// 保留证据供人工修复，不把受限状态静默洗成空集合。
fn ensure_revoked_writable() -> Result<(), String> {
    match revoked_state() {
        wu::RevokedState::Unreadable(e) => Err(format!(
            "撤销记录不可读（{e}），拒绝覆盖；请先人工修复 worker/revoked.json")),
        wu::RevokedState::ParseFailed(e) => Err(format!(
            "撤销记录已损坏（{e}），拒绝覆盖；请先人工修复 worker/revoked.json")),
        _ => Ok(()),
    }
}
/// JSONL 尾部读取（W08）：只读文件尾部窗口解析最近行，
/// 历史再长也不全量加载。返回 (rows, bad, windowed)。
fn jsonl_tail(name: &str, max_lines: usize) -> (Vec<Value>, usize, bool) {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let path = worker_dir().join(name);
    let Ok(mut f) = std::fs::File::open(&path) else {
        return (Vec::new(), 0, false);
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let window = (max_lines as u64).saturating_mul(8192).max(262_144);
    let start = len.saturating_sub(window);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return (Vec::new(), 0, false);
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return (Vec::new(), 0, false);
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines()
        .filter(|l| !l.trim().is_empty()).collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(max_lines);
    let mut rows = Vec::new();
    let mut bad = 0usize;
    for line in lines.into_iter().skip(skip) {
        match serde_json::from_str::<Value>(line) {
            Ok(v) => rows.push(v),
            Err(_) => bad += 1,
        }
    }
    (rows, bad, start > 0)
}
// ---------- 定义规范化 / 哈希 / 动作与目标提取 ----------
fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    ["password", "passwd", "pwd", "token", "secret", "api_key", "apikey",
     "authorization", "private_key", "credential", "cookie", "passphrase"]
        .iter().any(|p| k.contains(p))
}
/// 掩码明文密钥但保留 SecretRef 引用（发布定义不含密钥明文，
/// Worker 凭授权包内的凭证子集执行）。
fn mask_secrets(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let secret_var = o.get("secret").and_then(|x| x.as_bool()) == Some(true)
                && o.contains_key("value");
            Value::Object(o.iter().map(|(k, x)| {
                let mask = !k.ends_with("secret_ref") && x.is_string()
                    && !x.as_str().unwrap_or("").is_empty()
                    && (is_secret_key(k) || (secret_var && k == "value"));
                (k.clone(), if mask { json!("") } else { mask_secrets(x) })
            }).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(mask_secrets).collect()),
        other => other.clone(),
    }
}
/// 任务当前定义（Worker 形状）：steps/targets/asset_ids 展平到
/// 顶层，payload 保留 SecretRef 形态全量定义，明文密钥掩码。
/// interval_secs 供 Worker 到期判定兜底；schedule 全字段一并
/// 发布，Worker 按 kind 语义到期（daily/weekly 墙钟对齐、
/// once 只跑 run_at 一次、interval 按 anchor_at 网格、
/// enabled=false 不跑），口径见 lm_core::worker_due。
fn definition_of(schedule: &lm_core::Schedule) -> Value {
    let payload = mask_secrets(&schedule.payload);
    let spec = payload.get("spec").cloned().unwrap_or_else(|| json!({}));
    let steps = spec.get("steps").cloned().unwrap_or_else(|| json!([]));
    let targets = spec.get("targets").cloned().unwrap_or_else(|| json!([]));
    let action = payload.get("action").and_then(|x| x.as_str())
        .unwrap_or("").to_string();
    let interval_secs: u64 = match schedule.kind.as_str() {
        "interval" => u64::from(schedule.interval_minutes.max(1)) * 60,
        "daily" => 86_400,
        "weekly" => 604_800,
        "cron" => {
            let mut probe = schedule.clone();
            probe.enabled = true;
            let now = now_ms() / 1000;
            match probe.next_run(now).and_then(|t| probe.next_run(t).map(|u| u - t)) {
                Some(d) if d > 0 => (d as u64).clamp(60, 604_800),
                _ => 300,
            }
        }
        _ => 86_400,
    };
    let single_config = payload.get("config").cloned()
        .unwrap_or_else(|| payload.clone());
    let mut def = json!({
        "task_id": schedule.id, "name": schedule.name,
        "kind": schedule.kind, "enabled": schedule.enabled,
        "interval_secs": interval_secs,
        "schedule": {
            "kind": schedule.kind, "cron_expr": schedule.cron_expr(),
            "hour": schedule.hour, "minute": schedule.minute,
            "weekday": schedule.weekday, "run_at": schedule.run_at(),
            "interval_minutes": schedule.interval_minutes,
            "anchor_at": schedule.anchor_at,
            "tz_name": schedule.tz_name,
            "tz_offset_minutes": schedule.tz_offset_minutes,
            "spec_schedule": spec.get("schedule").cloned().unwrap_or(Value::Null),
        },
        "steps": steps, "targets": targets,
        "variables": spec.get("variables").cloned().unwrap_or(Value::Null),
        "payload": payload,
        "timeout_secs": schedule.timeout_secs,
        "notify_on_failure": schedule.notify_on_failure,
    });
    if action != "pipeline" && !action.is_empty() {
        def["action"] = json!(action);
        def["config"] = single_config;
    }
    let (_, asset_ids) = collect_actions_assets(&def);
    def["asset_ids"] = json!(asset_ids);
    def
}
fn steps_of(definition: &Value) -> Vec<Value> {
    definition.get("steps")
        .or_else(|| definition.pointer("/payload/spec/steps"))
        .or_else(|| definition.pointer("/payload/steps"))
        .and_then(|v| v.as_array()).cloned().unwrap_or_default()
}
fn collect_actions_assets(definition: &Value) -> (Vec<String>, Vec<String>) {
    let mut actions = BTreeSet::new();
    let mut assets = BTreeSet::new();
    fn walk(v: &Value, actions: &mut BTreeSet<String>, assets: &mut BTreeSet<String>) {
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    match k.as_str() {
                        "action" => {
                            if let Some(a) = x.as_str().filter(|s| !s.is_empty() && *s != "pipeline") {
                                actions.insert(a.to_string());
                            }
                        }
                        "asset_id" | "assetId" => {
                            if let Some(a) = x.as_str().filter(|s| !s.is_empty()) {
                                assets.insert(a.to_string());
                            }
                        }
                        _ => {}
                    }
                    walk(x, actions, assets);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, actions, assets)),
            _ => {}
        }
    }
    walk(definition, &mut actions, &mut assets);
    // 动作清单以 core 口径为准（Worker 校验同一函数），递归扫描
    // 只补 asset_ids；core 为空时（旧形状定义）才用扫描结果。
    let core_actions = wu::definition_actions(definition);
    let actions = if core_actions.is_empty() {
        actions.into_iter().collect()
    } else { core_actions };
    (actions, assets.into_iter().collect())
}
fn dangerous_actions(_definition: &Value, actions: &[String]) -> Vec<String> {
    // 与 Worker 校验同一判定（wu::is_dangerous_action）：含删数据/
    // 清理/重启/本机命令脚本/SQL，须单独勾选确认。
    actions.iter().filter(|a| wu::is_dangerous_action(a)).cloned().collect()
}
fn secret_ref_count(v: &Value) -> usize {
    match v {
        Value::Object(o) => o.iter().map(|(k, x)| {
            usize::from(k.ends_with("secret_ref")) + secret_ref_count(x)
        }).sum(),
        Value::Array(a) => a.iter().map(secret_ref_count).sum(),
        _ => 0,
    }
}
/// 凭证清单语义：授权将交出什么，只列名称/范围，不含任何密钥值。
fn credential_manifest(definition: &Value, asset_ids: &[String],
    assets: &[lm_core::Asset], actions: &[String]) -> Vec<Value> {
    let mut out: Vec<Value> = asset_ids.iter().map(|id| {
        let a = assets.iter().find(|x| &x.id == id);
        json!({
            "type": "asset_credential", "asset_id": id,
            "name": a.map(|x| x.name.clone()),
            "kind": a.map(|x| serde_json::to_value(&x.kind).unwrap_or(Value::Null)),
            "host": a.and_then(|x| x.host.clone()),
            "exists": a.is_some(),
            "includes": ["连接密码", "扩展参数（extra）"],
        })
    }).collect();
    let refs = secret_ref_count(definition);
    if refs > 0 {
        out.push(json!({ "type": "task_secrets", "count": refs,
            "includes": ["任务标密变量原值"] }));
    }
    if actions.iter().any(|a| a == "notify") {
        out.push(json!({ "type": "notify_credential",
            "includes": ["通知渠道凭据（webhook/邮件，按任务配置）"] }));
    }
    out
}

// ---------- 授权包加密（core AES-256-GCM，见文件头） ----------
fn worker_key() -> Result<[u8; 32], String> {
    let path = worker_dir().join("worker.key");
    if path.exists() {
        return wu::read_key_file(&path).map_err(friendly);
    }
    let key = wu::generate_worker_key();
    wu::write_key_file(&path, &key).map_err(friendly)?;
    Ok(key)
}
fn encrypt_payload(plaintext: &str) -> Result<String, String> {
    wu::encrypt_payload(&worker_key()?, plaintext).map_err(friendly)
}

// ---------- 任务汇总（status 共用） ----------
fn grant_state(grant: Option<&Value>, current_hash: &str, revoked: &[Value],
    task_id: &str) -> &'static str {
    if revoked.iter().any(|r| r.get("task_id").and_then(|x| x.as_str()) == Some(task_id))
        && grant.is_none() {
        return "revoked";
    }
    let Some(g) = grant else { return "none" };
    if g.get("revoked").and_then(|x| x.as_bool()) == Some(true) { return "revoked"; }
    if g.get("expires_at_ms").and_then(|x| x.as_i64()).unwrap_or(0) <= now_ms() {
        return "expired";
    }
    if !current_hash.is_empty()
        && g.get("content_hash").and_then(|x| x.as_str()) != Some(current_hash) {
        return "stale";
    }
    "active"
}
fn task_summary(id: &str, name: &str, definition: Option<&Value>, source: &str,
    published: Option<&Value>, grant: Option<&Value>, revoked: &[Value],
    assets: &[lm_core::Asset]) -> Value {
    let current_hash = definition.map(wu::content_hash).unwrap_or_default();
    let eff_def = definition
        .or_else(|| published.and_then(|p| p.get("definition")));
    let (actions, asset_ids) = eff_def
        .map(collect_actions_assets).unwrap_or_default();
    let dangerous = eff_def.map(|d| dangerous_actions(d, &actions)).unwrap_or_default();
    let pub_hash = published.and_then(|p| p.get("content_hash"))
        .and_then(|x| x.as_str()).unwrap_or("");
    let manifest = eff_def.map(|d| credential_manifest(
        d, &asset_ids, assets, &actions)).unwrap_or_default();
    json!({
        "task_id": id, "name": name, "source": source,
        "current_hash": current_hash.clone(),
        "published": published.map(|p| json!({
            "version": p.get("version"), "content_hash": p.get("content_hash"),
            "published_at_ms": p.get("published_at_ms"),
            "drifted": !current_hash.is_empty() && pub_hash != current_hash,
        })),
        "grant": grant.map(|g| json!({
            "version": g.get("version"), "content_hash": g.get("content_hash"),
            "expires_at_ms": g.get("expires_at_ms"),
            "dangerous_confirmed": g.get("dangerous_confirmed"),
            "asset_ids": g.get("asset_ids"), "actions": g.get("actions"),
        })),
        "grant_state": grant_state(grant, &current_hash, revoked, id),
        "actions": actions, "asset_ids": asset_ids,
        // B 档需凭证动作：授权只保管凭证子集，Worker 暂不执行，
        // 界面必须明说，不能让用户以为授权后就会跑。
        "credential_actions": eff_def
            .map(lm_core::worker_due::credential_actions)
            .unwrap_or_default(),
        "dangerous_actions": dangerous,
        "needs_dangerous_confirm": !dangerous.is_empty(),
        "secretless": eff_def.map(wu::is_secretless_task).unwrap_or(false),
        // W02：含不支持特性发布会被拒绝，界面须明说仍由桌面执行
        "unsupported_features": eff_def
            .map(wu::unsupported_worker_features).unwrap_or_default(),
        "credential_manifest": manifest,
    })
}
fn load_schedules(state: &AppState) -> Result<Vec<lm_core::Schedule>, String> {
    with_store_state(state, |st| st.schedule_list().map_err(friendly))
}
fn find_schedule(state: &AppState, task_id: &str) -> Result<lm_core::Schedule, String> {
    load_schedules(state)?.into_iter().find(|s| s.id == task_id)
        .ok_or_else(|| "定时任务不存在（或连接库未解锁）".to_string())
}
fn ts_ms(v: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().filter_map(|k| v.get(k).and_then(|x| x.as_i64())).next()
        .map(|t| if t > 0 && t < 1_000_000_000_000 { t * 1000 } else { t })
}

// ---------- 命令 ----------
/// 状态：心跳新鲜度 + 学习状态 + 授权/发布计数 + 任务授权列表。
/// 任务来源优先现有 schedule 存储；连接库未解锁拿不到时从
/// published/grants 展示并如实标注 task_source。
#[tauri::command]
pub(crate) fn worker_status(state: State<'_, AppState>) -> Value {
    let dir = worker_dir();
    let heartbeat = read_json(&dir.join("heartbeat.json"));
    let hb_at = heartbeat.as_ref().and_then(|h| ts_ms(h, &[
        "heartbeat_at_ms", "last_heartbeat_at_ms", "heartbeat_ms",
        "updated_at_ms", "ts_ms", "last_heartbeat_at", "heartbeat_at"]));
    let hb_age = hb_at.map(|t| (now_ms() - t).max(0));
    let learn = read_json(&dir.join("learn-status.json"));
    let learn_at = learn.as_ref().and_then(|l| ts_ms(l, &[
        "learned_at_ms", "last_learn_at_ms", "updated_at_ms", "last_at_ms", "ts_ms",
        "last_learn_at", "updated_at"]));
    let published = published_map();
    let grants = grants_map();
    let revoked = revoked_list();
    let revoked_st = revoked_state();
    let (outbox, _, _) = jsonl_tail("outbox.jsonl", 200);
    let schedules = load_schedules(state.inner());
    let assets = with_store_state(state.inner(), |st| st.list(None).map_err(friendly))
        .unwrap_or_default();
    let (task_source, mut tasks) = match &schedules {
        Ok(list) => ("schedule", list.iter().map(|s| {
            let def = definition_of(s);
            task_summary(&s.id, &s.name, Some(&def), "schedule",
                published.get(&s.id), grants.get(&s.id), &revoked, &assets)
        }).collect::<Vec<_>>()),
        Err(_) => ("published_grants", Vec::new()),
    };
    // 已发布/已授权但不在任务列表里的（库未解锁或任务已删）一并展示
    let known: BTreeSet<String> = tasks.iter()
        .filter_map(|t| t.get("task_id").and_then(|x| x.as_str()).map(str::to_string))
        .collect();
    let extra_ids: BTreeSet<&String> = published.keys().chain(grants.keys())
        .filter(|id| !known.contains(*id)).collect();
    for id in extra_ids {
        let name = published.get(id)
            .and_then(|p| p.pointer("/definition/name")).and_then(|x| x.as_str())
            .unwrap_or(id.as_str()).to_string();
        tasks.push(task_summary(id, &name, None,
            if schedules.is_ok() { "published_only" } else { "published_grants" },
            published.get(id), grants.get(id), &revoked, &assets));
    }
    let active = tasks.iter()
        .filter(|t| t.get("grant_state").and_then(|x| x.as_str()) == Some("active"))
        .count();
    let outbox_recent: Vec<Value> =
        outbox.iter().rev().take(20).cloned().collect();
    json!({
        "worker_dir": dir.to_string_lossy(),
        "install": worker_install_status_value(),
        "outbox": outbox_recent,
        // W04：online 只认常驻租约，oneshot 心跳残留不算在线
        "online": standalone_worker_online(),
        "revoked_state": revoked_st.kind(),
        "restricted_reason": revoked_st.restricted_reason(),
        "heartbeat": heartbeat, "heartbeat_at_ms": hb_at, "heartbeat_age_ms": hb_age,
        "heartbeat_fresh": hb_age.map(|a| a <= HEARTBEAT_FRESH_MS).unwrap_or(false),
        "learn_status": learn, "learn_at_ms": learn_at,
        "learn_age_ms": learn_at.map(|t| (now_ms() - t).max(0)),
        "grant_count": grants.len(), "active_grant_count": active,
        "published_count": published.len(), "revoked_count": revoked.len(),
        "outbox_pending": outbox.len(),
        "task_source": task_source, "store_locked": schedules.is_err(),
        "tasks": tasks,
    })
}

/// 发布版本：算内容哈希写 published/<task_id>.json。内容未变时
/// 版本不变（幂等）；变了版本单调递增。发布不等于授权。
#[tauri::command]
pub(crate) fn worker_publish(state: State<'_, AppState>, task_id: String)
    -> Result<Value, String> {
    let schedule = find_schedule(state.inner(), &task_id)?;
    let definition = definition_of(&schedule);
    // W02 发布前拒绝 Worker 不支持特性（依赖边/并行/审批/复杂
    // 条件/回滚/重试/嵌套）：这类任务仍由桌面执行器执行，
    // 不发布给 Worker 降级顺序乱跑。
    let unsupported = wu::unsupported_worker_features(&definition);
    if !unsupported.is_empty() {
        return Err(format!(
            "任务含 Worker 不支持特性（{}），不能发布到无人值守 Worker；\
             请改任务或继续由桌面端执行", unsupported.join("、")));
    }
    let hash = wu::content_hash(&definition);
    let path = task_file(&worker_dir().join("published"), &task_id)?;
    let existing = read_json(&path);
    if let Some(old) = &existing {
        if old.get("content_hash").and_then(|x| x.as_str()) == Some(hash.as_str()) {
            return Ok(json!({ "task_id": task_id, "version": old.get("version"),
                "content_hash": hash, "published_at_ms": old.get("published_at_ms"),
                "unchanged": true }));
        }
    }
    let previous: Option<wu::PublishedVersion> = existing
        .and_then(|o| serde_json::from_value(o).ok());
    let record = wu::publish_version(&task_id, definition, previous.as_ref(), now_ms());
    let (version, published_at_ms) = (record.version, record.published_at_ms);
    write_json_atomic(&path, &serde_json::to_value(&record).map_err(friendly)?, false)?;
    Ok(json!({ "task_id": task_id, "version": version, "content_hash": hash,
        "published_at_ms": published_at_ms, "unchanged": false }))
}

/// 逐任务授权：须先发布且哈希与当前定义一致（改版须重新发布+
/// 重新授权）；危险动作须 dangerous_confirmed 单独确认；
/// 默认 90 天。凭证子集加密进 payload_encrypted_b64。
#[tauri::command]
pub(crate) fn worker_authorize(state: State<'_, AppState>, task_id: String,
    dangerous_confirmed: bool, expires_days: Option<u32>) -> Result<Value, String> {
    ensure_revoked_writable()?;
    let schedule = find_schedule(state.inner(), &task_id)?;
    let definition = definition_of(&schedule);
    let unsupported = wu::unsupported_worker_features(&definition);
    if !unsupported.is_empty() {
        return Err(format!(
            "任务含 Worker 不支持特性（{}），不能授权给无人值守 Worker；\
             请改任务或继续由桌面端执行", unsupported.join("、")));
    }
    let hash = wu::content_hash(&definition);
    let published = read_json(&task_file(&worker_dir().join("published"), &task_id)?)
        .ok_or("任务尚未发布：先发布版本再授权")?;
    if published.get("content_hash").and_then(|x| x.as_str()) != Some(hash.as_str()) {
        return Err("任务内容已变更，与已发布版本不一致：先重新发布再授权".into());
    }
    let (actions, asset_ids) = collect_actions_assets(&definition);
    let dangerous = dangerous_actions(&definition, &actions);
    if !dangerous.is_empty() && !dangerous_confirmed {
        return Err(format!("任务含危险动作（{}），须单独勾选确认后才能授权",
            dangerous.join("、")));
    }
    let (assets, resolved_payload) = with_store_state(state.inner(), |st| {
        let all = st.list(None).map_err(friendly)?;
        let picked: Vec<lm_core::Asset> = asset_ids.iter()
            .map(|id| all.iter().find(|a| &a.id == id).cloned()
                .ok_or_else(|| format!("目标连接不存在：{id}")))
            .collect::<Result<_, String>>()?;
        let resolved = st.schedule_get_resolved(&task_id).map_err(friendly)?
            .ok_or_else(|| "定时任务不存在".to_string())?;
        Ok::<_, String>((picked, resolved.payload))
    })?;
    let manifest = credential_manifest(&definition, &asset_ids, &assets, &actions);
    let payload = json!({
        "task_id": task_id.clone(), "version": published.get("version"),
        "content_hash": hash.clone(),
        "assets": serde_json::to_value(&assets).unwrap_or_else(|_| json!([])),
        "resolved_payload": resolved_payload, "manifest": manifest.clone(),
    });
    let days = expires_days.unwrap_or(DEFAULT_GRANT_DAYS).clamp(1, 365);
    let expires_at_ms = now_ms() + i64::from(days) * 86_400_000;
    let grant = json!({
        "task_id": task_id, "version": published.get("version"),
        "content_hash": hash, "asset_ids": asset_ids, "actions": actions,
        "expires_at_ms": expires_at_ms,
        "dangerous_confirmed": dangerous_confirmed && !dangerous.is_empty(),
        "dangerous_actions": dangerous, "revoked": false,
        "granted_at_ms": now_ms(), "credential_manifest": manifest,
        "payload_encrypted_b64": encrypt_payload(
            &serde_json::to_string(&payload).map_err(friendly)?)?,
    });
    write_json_atomic(&task_file(&worker_dir().join("grants"), &task_id)?, &grant, true)?;
    // 重新授权清除该任务的吊销记录
    let mut revoked = revoked_list();
    let before = revoked.len();
    revoked.retain(|r| r.get("task_id").and_then(|x| x.as_str()) != Some(task_id.as_str()));
    if revoked.len() != before {
        write_json_atomic(&worker_dir().join("revoked.json"),
            &Value::Array(revoked), false)?;
    }
    Ok(json!({ "task_id": task_id, "version": grant["version"],
        "content_hash": hash, "expires_at_ms": expires_at_ms,
        "asset_ids": grant["asset_ids"], "actions": grant["actions"],
        "dangerous_actions": grant["dangerous_actions"],
        "credential_manifest": manifest }))
}

/// 吊销：删 grant 文件 + 写 revoked.json，立即生效。
#[tauri::command]
pub(crate) fn worker_revoke(task_id: String) -> Result<Value, String> {
    ensure_revoked_writable()?;
    let path = task_file(&worker_dir().join("grants"), &task_id)?;
    let grant = read_json(&path);
    let removed = std::fs::remove_file(&path).is_ok();
    let mut revoked = revoked_list();
    revoked.retain(|r| r.get("task_id").and_then(|x| x.as_str()) != Some(task_id.as_str()));
    revoked.push(json!({ "task_id": task_id, "revoked_at_ms": now_ms(),
        "version": grant.as_ref().and_then(|g| g.get("version")).cloned().unwrap_or(Value::Null),
        "content_hash": grant.as_ref().and_then(|g| g.get("content_hash")).cloned().unwrap_or(Value::Null) }));
    write_json_atomic(&worker_dir().join("revoked.json"), &Value::Array(revoked), false)?;
    Ok(json!({ "task_id": task_id, "grant_removed": removed, "revoked": true }))
}

/// 执行结果：读 results.jsonl 最近 N 条 + recap 汇总
/// （ok/changed/failed/skipped/unknown，兼容 recap 对象与 status）。
#[tauri::command]
pub(crate) fn worker_results(limit: Option<usize>) -> Value {
    let n = limit.unwrap_or(50).clamp(1, 500);
    // W08 尾部窗口读：claim+final 配对只需最近窗口，不全量加载
    let (raw_rows, bad, windowed) = jsonl_tail("results.jsonl", n * 3 + 100);
    // claim + final 同 run_id 合并为一条；只有 claim 没有 final：
    // Worker 租约/心跳仍新鲜且认领未超租约期显示 running（长任务
    // 正常运行不误报中断），心跳已 stale 才记 unknown 待对账。
    let hb = read_json(&worker_dir().join("heartbeat.json"));
    let hb_at = hb.as_ref().and_then(|h| ts_ms(h, &[
        "heartbeat_at_ms", "last_heartbeat_at_ms", "heartbeat_ms",
        "updated_at_ms", "ts_ms", "last_heartbeat_at", "heartbeat_at"]));
    let hb_fresh = hb_at.map(|t| now_ms() - t <= HEARTBEAT_FRESH_MS)
        .unwrap_or(false);
    let finished: BTreeSet<String> = raw_rows.iter()
        .filter(|r| r.get("status").and_then(|x| x.as_str())
            != Some("claimed"))
        .filter_map(|r| r.get("run_id").and_then(|x| x.as_str())
            .map(str::to_string)).collect();
    let rows: Vec<Value> = raw_rows.into_iter().filter_map(|mut r| {
        if r.get("status").and_then(|x| x.as_str()) == Some("claimed") {
            let run_id = r.get("run_id").and_then(|x| x.as_str())
                .unwrap_or("").to_string();
            if finished.contains(&run_id) { return None; }
            let started = ts_ms(&r, &["started_at_ms"]).unwrap_or(0);
            let age = now_ms() - started;
            // 运行中：心跳新鲜，或认领刚发生（<2 分钟，final 可能
            // 正在写）；超 2 小时即使心跳新鲜也待对账（疑似卡死）
            if (hb_fresh && age < 2 * 3600 * 1000) || age < 120_000 {
                r["status"] = json!("running");
                r["reason"] = json!("Worker 正在执行，等待结果落盘");
                r["recap"] = json!({"ok": 0, "changed": 0, "failed": 0,
                    "skipped": 0, "unknown": 0, "unauthorized": 0,
                    "running": 1});
            } else {
                r["status"] = json!("unknown");
                r["reason"] = json!(
                    "执行中途中断（崩溃或被终止），结果未知，未自动重跑，请人工对账");
                r["recap"] = json!({"ok": 0, "changed": 0, "failed": 0,
                    "skipped": 0, "unknown": 1, "unauthorized": 0});
            }
            r["steps"] = json!([]);
        }
        Some(r)
    }).collect();
    let mut recap = Map::new();
    for k in ["ok", "changed", "failed", "skipped", "unknown",
        "unauthorized", "running"] {
        recap.insert(k.to_string(), json!(0));
    }
    let bump = |recap: &mut Map<String, Value>, key: &str, n: i64| {
        if let Some(v) = recap.get_mut(key) {
            *v = json!(v.as_i64().unwrap_or(0) + n);
        }
    };
    for row in &rows {
        if let Some(r) = row.get("recap").filter(|x| x.is_object()) {
            for k in ["ok", "changed", "failed", "skipped", "unknown",
                "unauthorized", "running"] {
                bump(&mut recap, k, r.get(k).and_then(|x| x.as_i64()).unwrap_or(0));
            }
            continue;
        }
        let status = row.get("status").and_then(|x| x.as_str()).unwrap_or("");
        let key = match status {
            "ok" | "success" | "completed" | "succeeded" => "ok",
            "changed" => "changed",
            "failed" | "failure" | "error" | "timeout" => "failed",
            "running" | "claimed" => "running",
            // partial 无 recap 时按 skipped 计，不掩盖跳过步
            "skipped" | "skip" | "cancelled" | "unauthorized"
                | "restricted" | "partial" => "skipped",
            _ => "unknown",
        };
        bump(&mut recap, key, 1);
    }
    let recent: Vec<Value> = rows.iter().rev().take(n).cloned().collect();
    json!({ "total": rows.len(), "windowed": windowed,
        "parse_errors": bad,
        "recap": Value::Object(recap), "results": recent })
}

/// 配置差异预览（Ansible --check/--diff 的静态段）：当前定义 vs
/// 已发布版本的字段/步骤/目标/动作 diff + 每步预演声明。
/// 零副作用：只读文件与任务存储，不探测目标现状（如实标注）。
#[tauri::command]
pub(crate) fn worker_check(state: State<'_, AppState>, task_id: String)
    -> Result<Value, String> {
    let schedule = find_schedule(state.inner(), &task_id)?;
    let definition = definition_of(&schedule);
    let hash = wu::content_hash(&definition);
    let published = read_json(&task_file(&worker_dir().join("published"), &task_id)?);
    let old_def = published.as_ref().and_then(|p| p.get("definition")).cloned();
    let summarize = |v: Option<&Value>| -> Value {
        match v {
            None => Value::Null,
            Some(x) => {
                let s = serde_json::to_string(&mask_secrets(x)).unwrap_or_default();
                json!(s.chars().take(300).collect::<String>())
            }
        }
    };
    // 字段 diff 用 core diff_json：结构化路径、密钥只显示将变更。
    // payload 与顶层 steps 重复，diff 时剔除 payload 避免双份噪声。
    let strip_payload = |d: &Value| {
        let mut d = d.clone();
        if let Some(o) = d.as_object_mut() { o.remove("payload"); }
        d
    };
    let field_diffs: Vec<Value> = wu::diff_json(
        &old_def.as_ref().map(strip_payload).unwrap_or_else(|| json!({})),
        &strip_payload(&definition))
        .into_iter().take(100).map(|e| json!({
            "path": e.path,
            "kind": serde_json::to_value(e.kind).unwrap_or(Value::Null),
            "before": e.before, "after": e.after, "secret": e.secret,
        })).collect();
    let step_key = |s: &Value, i: usize| s.get("id").and_then(|x| x.as_str())
        .filter(|x| !x.is_empty()).map(str::to_string)
        .unwrap_or_else(|| format!("#{i}"));
    let old_steps: BTreeMap<String, Value> = old_def.as_ref()
        .map(|d| steps_of(d)).unwrap_or_default().into_iter().enumerate()
        .map(|(i, s)| (step_key(&s, i), s)).collect();
    let new_steps = steps_of(&definition);
    let mut step_diffs = Vec::new();
    for (i, s) in new_steps.iter().enumerate() {
        let id = step_key(s, i);
        match old_steps.get(&id) {
            None => step_diffs.push(json!({ "step_id": id,
                "action": s.get("action"), "change": "added" })),
            Some(old) if wu::canonical_json(old) != wu::canonical_json(s) => {
                step_diffs.push(json!({ "step_id": id,
                    "action": s.get("action"), "change": "changed",
                    "before": summarize(Some(old)), "after": summarize(Some(s)) }));
            }
            _ => {}
        }
    }
    let new_ids: BTreeSet<String> = new_steps.iter().enumerate()
        .map(|(i, s)| step_key(s, i)).collect();
    for (id, s) in &old_steps {
        if !new_ids.contains(id) {
            step_diffs.push(json!({ "step_id": id,
                "action": s.get("action"), "change": "removed" }));
        }
    }
    let (actions, asset_ids) = collect_actions_assets(&definition);
    let (old_actions, old_assets) = old_def.as_ref()
        .map(collect_actions_assets).unwrap_or_default();
    let delta = |new: &[String], old: &[String]| json!({
        "added": new.iter().filter(|x| !old.contains(x)).collect::<Vec<_>>(),
        "removed": old.iter().filter(|x| !new.contains(x)).collect::<Vec<_>>(),
    });
    // 预演声明用 core action_declaration（check_support/幂等/
    // changed 判定与 Worker 同表）：full 判 ok、partial 判
    // unknown、none 与 approval 判 skipped，不默认报 changed。
    let declare = |step_id: String, action: &str| {
        let d = wu::action_declaration(action);
        let support = serde_json::to_value(d.check_support)
            .ok().and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "none".to_string());
        let predicted = if action == "approval" || support == "none" {
            "skipped"
        } else if support == "full" { "ok" } else { "unknown" };
        json!({ "step_id": step_id, "action": action,
            "check_support": support, "predicted": predicted,
            "idempotency": serde_json::to_value(d.idempotency).unwrap_or(Value::Null),
            "changed_detection": serde_json::to_value(d.changed_detection)
                .unwrap_or(Value::Null),
            "secretless": d.secretless, "dangerous": d.dangerous,
            "note": d.note })
    };
    let mut declarations: Vec<Value> = new_steps.iter().enumerate()
        .map(|(i, s)| declare(step_key(s, i),
            s.get("action").and_then(|x| x.as_str()).unwrap_or("")))
        .collect();
    if declarations.is_empty() {
        if let Some(action) = definition.get("action").and_then(|x| x.as_str()) {
            declarations.push(declare("#0".to_string(), action));
        }
    }
    let assets = with_store_state(state.inner(), |st| st.list(None).map_err(friendly))
        .unwrap_or_default();
    let mut warnings = Vec::new();
    if published.is_none() { warnings.push("尚未发布：预演按首次发布计算差异".to_string()); }
    for id in &asset_ids {
        if !assets.iter().any(|a| &a.id == id) {
            warnings.push(format!("目标连接不存在：{id}"));
        }
    }
    let dangerous = dangerous_actions(&definition, &actions);
    if !dangerous.is_empty() {
        warnings.push(format!("含危险动作（{}），授权时须单独确认", dangerous.join("、")));
    }
    Ok(json!({
        "task_id": task_id, "mode": "static_check", "side_effects": false,
        "target_probed": false,
        "current_hash": hash.clone(),
        "published_version": published.as_ref().and_then(|p| p.get("version")).cloned().unwrap_or(Value::Null),
        "published_hash": published.as_ref().and_then(|p| p.get("content_hash")).cloned().unwrap_or(Value::Null),
        "drifted": published.as_ref()
            .map(|p| p.get("content_hash").and_then(|x| x.as_str()) != Some(hash.as_str()))
            .unwrap_or(true),
        "field_diffs": field_diffs, "step_diffs": step_diffs,
        "actions_delta": delta(&actions, &old_actions),
        "assets_delta": delta(&asset_ids, &old_assets),
        "declarations": declarations, "warnings": warnings,
        "note": "预演零副作用：只做静态 diff 与声明，未探测目标现状，未执行任何动作",
    }))
}

/// 远程部署计划预览：一键生成计划（目标主机、systemd user 单元、
/// 待上传文件、与本机已发布/已授权状态的差异）。不真部署：
/// deploy_supported=false 并明确状态，真部署走现有 SSH 通道
/// 需另行确认后执行（方案第四项 P1）。
#[tauri::command]
pub(crate) fn worker_remote_plan(state: State<'_, AppState>,
    task_id: Option<String>, asset_id: Option<String>, host: Option<String>,
    port: Option<u16>, username: Option<String>, remote_dir: Option<String>)
    -> Result<Value, String> {
    let asset = match asset_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => with_store_state(state.inner(), |st| {
            st.list(None).map_err(friendly)
        })?.into_iter().find(|a| a.id == id),
        None => None,
    };
    let host = host.filter(|h| !h.trim().is_empty())
        .or_else(|| asset.as_ref().and_then(|a| a.host.clone()))
        .ok_or("请填写目标主机，或选择一个 SSH 连接作为部署目标")?;
    let port = port.or_else(|| asset.as_ref().and_then(|a| a.port)).unwrap_or(22);
    let username = username.filter(|u| !u.trim().is_empty())
        .or_else(|| asset.as_ref().and_then(|a| a.username.clone()))
        .unwrap_or_default();
    // remote_dir 为远端安装目录（数据目录），worker 文件在其
    // worker/ 子目录，与本机契约一致；core 计划要求绝对路径。
    let remote_dir = remote_dir.filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| if username.is_empty() {
            "~/.local/share/LmDesk".to_string()
        } else {
            format!("/home/{username}/.local/share/LmDesk")
        });
    let published = published_map();
    let grants = grants_map();
    let ids: Vec<String> = match task_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => vec![id.to_string()],
        None => published.keys().cloned().collect(),
    };
    if ids.is_empty() {
        return Err("没有已发布任务可部署：先发布（并授权）任务再生成计划".into());
    }
    let dir = worker_dir();
    let mut files = vec![
        json!({ "local": "lm-worker（与 GUI 同版本 Linux 二进制，待打包提供）",
            "remote": format!("{remote_dir}/lm-worker"), "mode": "0755" }),
        json!({ "local": dir.join("worker.key").to_string_lossy(),
            "remote": format!("{remote_dir}/worker/worker.key"), "mode": "0600",
            "note": "授权包解密密钥，须经加密通道传输，远端 0600 落盘" }),
    ];
    let mut task_plans = Vec::new();
    for id in &ids {
        let p = published.get(id);
        let g = grants.get(id);
        files.push(json!({
            "local": dir.join("published").join(format!("{id}.json")).to_string_lossy(),
            "remote": format!("{remote_dir}/worker/published/{id}.json"), "mode": "0644" }));
        if g.is_some() {
            files.push(json!({
                "local": dir.join("grants").join(format!("{id}.json")).to_string_lossy(),
                "remote": format!("{remote_dir}/worker/grants/{id}.json"), "mode": "0600" }));
        }
        task_plans.push(json!({
            "task_id": id,
            "published_version": p.and_then(|x| x.get("version")).cloned().unwrap_or(Value::Null),
            "content_hash": p.and_then(|x| x.get("content_hash")).cloned().unwrap_or(Value::Null),
            "authorized": g.is_some(),
            "grant_expires_at_ms": g.and_then(|x| x.get("expires_at_ms")).cloned().unwrap_or(Value::Null),
            "remote_state": "unknown_not_probed",
            "diff": if p.is_none() { "本机未发布，远端无可部署版本" }
                else if g.is_none() { "已发布未授权：部署后远端 Worker 不会执行，须先授权" }
                else { "将上传已发布版本与授权包；远端现状未探测，差异待部署前 check" },
        }));
    }
    let core_plan = wu::remote_deploy_plan(&wu::RemoteDeployInput {
        host_label: host.clone(), install_dir: remote_dir.clone(),
        worker_version: env!("CARGO_PKG_VERSION").to_string(),
        min_worker_version: env!("CARGO_PKG_VERSION").to_string(),
        remote_version: None, task_ids: ids.clone(),
    });
    Ok(json!({
        "status": "plan_only_not_deployed", "deploy_supported": false,
        "deploy_note": "本计划只预览不真部署；真部署经现有 SSH/SFTP 通道上传并安装单元，须在部署前 check 预览后另行确认执行",
        "target": { "host": host, "port": port, "username": username,
            "asset_id": asset.as_ref().map(|a| a.id.clone()),
            "asset_name": asset.as_ref().map(|a| a.name.clone()),
            "remote_dir": remote_dir },
        "unit": { "mechanism": "systemd user service（常驻 daemon，无 systemd 退 cron）",
            "service_name": core_plan.unit_name.clone(),
            "service_path": format!("~/.config/systemd/user/{}", core_plan.unit_name),
            "service_content": core_plan.systemd_service,
            "cron_line": core_plan.cron_line,
            "binary_path": core_plan.binary_path,
            "worker_dir": core_plan.worker_dir,
            "version_ok": core_plan.version_ok,
            "version_note": core_plan.version_note,
            "errors": core_plan.errors },
        "files": files, "tasks": task_plans,
        "steps": [
            "部署前 check：探测远端已装 Worker 版本、已有任务与单元状态（本计划未探测）",
            "经 SSH/SFTP 上传 lm-worker 二进制、已发布版本与授权包（0600）",
            "写入 systemd user 单元并 systemctl --user enable --now",
            "回读远端 heartbeat.json 验证 Worker 在线后才算部署完成",
            "结果回传：本机定期 SFTP 拉取 results.jsonl 增量（默认），标记来源主机",
        ],
        "warnings": [
            "部署即把任务凭证子集放到目标机器，授权过期/吊销须同步到远端；远端按有效期自行停跑",
            "远端 Worker 不接受入站控制连接，只出站拉取/推送",
        ],
    }))
}
