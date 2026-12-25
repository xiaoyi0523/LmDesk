//! R03 任务密钥分离存储。
//!
//! 旧实现把 `variables.fixture={value,secret:true}` 原样写进
//! `schedules.payload`，审批暂停的 `run_detail.resume.vars`（平铺
//! 变量，普通名也可能源自标密变量）原样写进 `task_records.payload`，
//! 都是明文落库。现在落库前统一抽取：
//! - 标密变量（`{value,secret:true}` 包装 / `{key,value,secret:true}`
//!   条目）、敏感键名（password/token/…）的值、resume.vars 全部值
//!   抽到 `task_secrets` 表 AES-256-GCM 加密存，payload 只留
//!   SecretRef（`secret_ref` / `<字段>_secret_ref`）与空值；
//! - ref 由 (owner_kind, owner_id, field_path) 确定性派生：同一
//!   字段重复保存/前端丢弃 ref 后空值回存都能找回原记录，轮换
//!   新值更新同一 ref 并 version+1，旧版本快照引用不失效；
//! - 执行/审批恢复经 `resolve_secret_refs` 显式取回，列表/历史/
//!   导出/AI 上下文只见引用形态；引用指向的记录被删时明确报错，
//!   绝不拿空值假装运行。
use super::*;
use crate::schedule_logic::is_secret_key;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

fn nonempty(x: &Value) -> bool {
    !x.is_null() && x.as_str().map(|s| !s.is_empty()).unwrap_or(true)
}

/// 确定性 SecretRef：同 owner 同字段恒定，轮换只涨 version。
pub fn secret_ref_for(owner_kind: &str, owner_id: &str, field_path: &str) -> String {
    let digest = crate::automation_backup::sha256_hex(
        format!("{owner_kind}\0{owner_id}\0{field_path}").as_bytes());
    format!("sref:v1:{}", &digest[..32])
}

struct ExtractCtx<'a> {
    owner_kind: &'a str,
    owner_id: &'a str,
    /// 本 owner 已有 ref（空值回存时重新挂回，不丢密钥）。
    existing_refs: HashSet<String>,
    /// (ref_id, field_path, 原值)
    writes: Vec<(String, String, Value)>,
    referenced: HashSet<String>,
    resume_keys: HashSet<String>,
    /// 预览模式（版本/回收站快照）：只算引用形态，不写库。
    preview: bool,
}

fn collect_resume_keys(v: &Value, out: &mut HashSet<String>) {
    match v {
        Value::Object(o) => {
            if let Some(vars) = o.get("resume")
                .and_then(|r| r.get("vars")).and_then(|x| x.as_object()) {
                for k in vars.keys() {
                    if !k.ends_with("_secret_ref") { out.insert(k.clone()); } }
            }
            if let Some(keys) = o.get("resume")
                .and_then(|r| r.get("secret_keys")).and_then(|x| x.as_array()) {
                for k in keys.iter().filter_map(|x| x.as_str()) {
                    out.insert(k.to_string()); } }
            for x in o.values() { collect_resume_keys(x, out); } }
        Value::Array(a) => for x in a { collect_resume_keys(x, out); },
        _ => {} }
}

impl ExtractCtx<'_> {
    fn put(&mut self, path: &str, value: &Value, existing_ref: Option<&str>) -> String {
        let ref_id = existing_ref.map(str::to_string).unwrap_or_else(||
            secret_ref_for(self.owner_kind, self.owner_id, path));
        self.referenced.insert(ref_id.clone());
        if !self.preview {
            self.writes.push((ref_id.clone(), path.to_string(), value.clone()));
        }
        ref_id
    }
    fn walk(&mut self, v: &Value, path: &str, in_resume_vars: bool,
        in_display_vars: bool) -> Value {
        match v {
            Value::Object(o) => {
                let var_key = o.get("key").and_then(|x| x.as_str()).unwrap_or("");
                let is_secret_var = o.contains_key("value") && !var_key.is_empty()
                    && (o.get("secret").and_then(|x| x.as_bool()) == Some(true)
                        || is_secret_key(var_key));
                let is_secret_wrap = o.contains_key("value")
                    && o.get("secret").and_then(|x| x.as_bool()) == Some(true);
                let own_ref = o.get("secret_ref")
                    .and_then(|x| x.as_str()).map(str::to_string);
                let mut out = Map::new();
                let mut pending_ref: Option<String> = None;
                for (k, x) in o {
                    let p = if path.is_empty() { k.clone() }
                        else { format!("{path}.{k}") };
                    if k == "secret_ref" || k.ends_with("_secret_ref") {
                        if let Some(r) = x.as_str() {
                            self.referenced.insert(r.to_string()); }
                        out.insert(k.clone(), x.clone());
                        continue;
                    }
                    let sibling_ref = o.get(&format!("{k}_secret_ref"))
                        .and_then(|r| r.as_str()).map(str::to_string);
                    if k == "value" && (is_secret_var || is_secret_wrap) {
                        if nonempty(x) {
                            // 新值（含轮换）：写同一 ref，payload 只留空值+引用
                            let field = if is_secret_var {
                                format!("{path}.value({var_key})")
                            } else { p.clone() };
                            pending_ref = Some(self.put(
                                &field, x, own_ref.as_deref()));
                            out.insert(k.clone(), json!(""));
                        } else if own_ref.is_some() {
                            out.insert(k.clone(), x.clone());
                        } else {
                            // 前端丢弃 ref 后空值回存：按确定性 ref 找回
                            let field = if is_secret_var {
                                format!("{path}.value({var_key})")
                            } else { p.clone() };
                            let candidate = secret_ref_for(
                                self.owner_kind, self.owner_id, &field);
                            if self.existing_refs.contains(&candidate) {
                                self.referenced.insert(candidate.clone());
                                pending_ref = Some(candidate);
                            }
                            out.insert(k.clone(), x.clone());
                        }
                        continue;
                    }
                    if in_display_vars
                        && (self.resume_keys.contains(k) || is_secret_key(k)) {
                        // 运行详情展示变量：来源标密的一律掩码，不抽取
                        out.insert(k.clone(),
                            if nonempty(x) { json!("***") } else { x.clone() });
                        continue;
                    }
                    let extract = in_resume_vars
                        || sibling_ref.is_some()
                        || (is_secret_key(k) && k != "secret_keys"
                            && !(k == "secret" && x.is_boolean()));
                    if extract && nonempty(x) {
                        let ref_id = self.put(&p, x, sibling_ref.as_deref());
                        out.insert(k.clone(), json!(""));
                        out.insert(format!("{k}_secret_ref"), json!(ref_id));
                        continue;
                    }
                    if extract && sibling_ref.is_none() && in_resume_vars {
                        out.insert(k.clone(), x.clone());
                        continue;
                    }
                    let child_resume = k == "vars" && path.ends_with("resume");
                    let child_display = k == "variables"
                        && path.ends_with("run_detail");
                    out.insert(k.clone(),
                        self.walk(x, &p, child_resume, child_display));
                }
                if let Some(r) = pending_ref {
                    out.insert("secret_ref".into(), json!(r));
                }
                // resume 对象补 secret_keys 来源清单（展示脱敏/审计用）
                if path.ends_with("resume") {
                    if let Some(vars) = o.get("vars").and_then(|x| x.as_object()) {
                        let mut keys: Vec<String> = vars.keys()
                            .filter(|k| !k.ends_with("_secret_ref"))
                            .cloned().collect();
                        keys.sort();
                        out.insert("secret_keys".into(), json!(keys));
                    }
                }
                Value::Object(out)
            }
            Value::Array(a) => Value::Array(a.iter().enumerate().map(|(i, x)| {
                // 变量条目用变量名做路径段，数组重排不串密钥
                let seg = x.get("key").and_then(|k| k.as_str())
                    .filter(|k| !k.trim().is_empty() && x.get("value").is_some())
                    .map(|k| format!("[{k}]"))
                    .unwrap_or_else(|| format!("[{i}]"));
                self.walk(x, &format!("{path}{seg}"), false, false)
            }).collect()),
            other => other.clone(),
        }
    }
}

impl AssetStore {
    fn owner_ref_ids(&self, owner_kind: &str, owner_id: &str)
        -> Result<HashSet<String>> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT ref_id FROM task_secrets \
             WHERE owner_kind=?1 AND owner_id=?2")?;
        let rows = stmt.query_map(params![owner_kind, owner_id],
            |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().collect())
    }
    fn write_secret_row(&self, owner_kind: &str, owner_id: &str,
        ref_id: &str, field_path: &str, value: &Value) -> Result<()> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        let plain = serde_json::to_string(value)?;
        // 同值重复保存不涨 version（persist_run 高频落库）
        let existing: Option<String> = self.conn.query_row(
            "SELECT value_enc FROM task_secrets WHERE ref_id=?1",
            params![ref_id], |r| r.get(0)).optional()?;
        if let Some(enc) = &existing {
            if decrypt_with(&self.cipher, enc).ok().as_deref()
                == Some(&plain) {
                return Ok(());
            }
        }
        let enc = encrypt_with(&self.cipher, &plain)?;
        let now = now_secs();
        self.conn.execute(
            "INSERT INTO task_secrets(ref_id,owner_kind,owner_id,field_path,\
             version,value_enc,created_at,updated_at) VALUES(?1,?2,?3,?4,1,?5,?6,?6) \
             ON CONFLICT(ref_id) DO UPDATE SET owner_kind=excluded.owner_kind,\
             owner_id=excluded.owner_id, field_path=excluded.field_path,\
             version=task_secrets.version+1, value_enc=excluded.value_enc,\
             updated_at=excluded.updated_at",
            params![ref_id, owner_kind, owner_id, field_path, enc, now])?;
        Ok(())
    }
    /// 落库前抽取密钥：原值加密进 task_secrets，返回引用形态。
    /// 与调用方的 payload 写入应在同一事务（本方法自带
    /// BEGIN IMMEDIATE 或加入外层事务），抽取与落库原子。
    pub fn extract_secrets(&self, owner_kind: &str, owner_id: &str,
        value: &Value) -> Result<Value> {
        self.immediate_tx(|_| {
            let existing_refs = self.owner_ref_ids(owner_kind, owner_id)?;
            let mut resume_keys = HashSet::new();
            collect_resume_keys(value, &mut resume_keys);
            let mut ctx = ExtractCtx { owner_kind, owner_id, existing_refs,
                writes: Vec::new(), referenced: HashSet::new(),
                resume_keys, preview: false };
            let out = ctx.walk(value, "", false, false);
            for (ref_id, field_path, plain) in &ctx.writes {
                self.write_secret_row(owner_kind, owner_id, ref_id,
                    field_path, plain)?;
            }
            // 本 owner 不再被引用的旧密钥删除（变量被移除即真删除）；
            // 引用他 owner 的 ref（重试克隆等）不在清理范围。
            let stale: Vec<String> = ctx.existing_refs.iter()
                .filter(|r| !ctx.referenced.contains(*r)).cloned().collect();
            for ref_id in stale {
                self.conn.execute(
                    "DELETE FROM task_secrets WHERE ref_id=?1 \
                     AND owner_kind=?2 AND owner_id=?3",
                    params![ref_id, owner_kind, owner_id])?;
            }
            Ok(out)
        })
    }
    /// 只算引用形态不写库（版本/回收站快照已解析 schedule 时，
    /// 确定性 ref 与库中记录一致，恢复后仍能取回）。
    pub fn mask_secrets_preview(&self, owner_kind: &str, owner_id: &str,
        value: &Value) -> Value {
        let mut resume_keys = HashSet::new();
        collect_resume_keys(value, &mut resume_keys);
        let mut ctx = ExtractCtx { owner_kind, owner_id,
            existing_refs: HashSet::new(), writes: Vec::new(),
            referenced: HashSet::new(), resume_keys, preview: true };
        ctx.walk(value, "", false, false)
    }
    /// 单个密钥写入（全局变量等），返回 SecretRef。
    pub fn secret_put(&self, owner_kind: &str, owner_id: &str,
        field_path: &str, value: &Value) -> Result<String> {
        let ref_id = secret_ref_for(owner_kind, owner_id, field_path);
        self.immediate_tx(|_| {
            self.write_secret_row(owner_kind, owner_id, &ref_id,
                field_path, value)?;
            Ok(ref_id.clone())
        })
    }
    pub fn secret_get_by_ref(&self, ref_id: &str) -> Result<Option<Value>> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        let enc: Option<String> = self.conn.query_row(
            "SELECT value_enc FROM task_secrets WHERE ref_id=?1",
            params![ref_id], |r| r.get(0)).optional()?;
        match enc {
            None => Ok(None),
            Some(enc) => {
                let plain = decrypt_with(&self.cipher, &enc).map_err(|_| {
                    CoreError::Invalid(
                        "密钥记录解密失败（密文被篡改或主密码不符）".into()) })?;
                Ok(Some(serde_json::from_str(&plain)?))
            }
        }
    }
    /// 删除某 owner 不在 keep 集合内的密钥（全局变量保存后清理）。
    pub fn secret_prune_owner(&self, owner_kind: &str, owner_id: &str,
        keep: &HashSet<String>) -> Result<usize> {
        self.immediate_tx(|_| {
            let mut n = 0;
            for ref_id in self.owner_ref_ids(owner_kind, owner_id)? {
                if !keep.contains(&ref_id) {
                    n += self.conn.execute(
                        "DELETE FROM task_secrets WHERE ref_id=?1",
                        params![ref_id])?;
                }
            }
            Ok(n)
        })
    }
    pub fn secret_delete_owner(&self, owner_kind: &str, owner_id: &str)
        -> Result<usize> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        Ok(self.conn.execute(
            "DELETE FROM task_secrets WHERE owner_kind=?1 AND owner_id=?2",
            params![owner_kind, owner_id])?)
    }
    /// 执行/审批恢复时显式取回：引用形态还原为原值形状。
    /// 引用记录缺失明确报错，绝不以空值继续运行。
    pub fn resolve_secret_refs(&self, value: &Value) -> Result<Value> {
        match value {
            Value::Object(o) => {
                let mut out = Map::new();
                for (k, x) in o {
                    if k == "secret_ref" || k.ends_with("_secret_ref") {
                        continue;
                    }
                    let sibling = o.get(&format!("{k}_secret_ref"))
                        .and_then(|r| r.as_str());
                    if let Some(ref_id) = sibling {
                        if nonempty(x) {
                            out.insert(k.clone(), x.clone());
                        } else {
                            out.insert(k.clone(),
                                self.secret_get_by_ref(ref_id)?.ok_or_else(||
                                    CoreError::Invalid(format!(
                                        "密钥引用 {ref_id} 不存在或已被删除，\
                                         请重新填写该密钥后再运行")))?);
                        }
                        continue;
                    }
                    if k == "value" {
                        if let Some(ref_id) = o.get("secret_ref")
                            .and_then(|r| r.as_str()) {
                            if nonempty(x) {
                                out.insert(k.clone(), x.clone());
                            } else {
                                out.insert(k.clone(),
                                    self.secret_get_by_ref(ref_id)?
                                        .ok_or_else(|| CoreError::Invalid(
                                            format!("密钥引用 {ref_id} 不存在\
                                                     或已被删除，请重新填写\
                                                     该密钥后再运行")))?);
                            }
                            continue;
                        }
                    }
                    out.insert(k.clone(), self.resolve_secret_refs(x)?);
                }
                Ok(Value::Object(out))
            }
            Value::Array(a) => Ok(Value::Array(a.iter()
                .map(|x| self.resolve_secret_refs(x))
                .collect::<Result<Vec<_>>>()?)),
            other => Ok(other.clone()),
        }
    }
    /// 一次性迁移旧库明文：schedules/task_records payload 里的
    /// 标密变量与 resume.vars 抽到 task_secrets 后回写引用形态。
    /// meta 标记防重复扫描；新写入一律走 extract_secrets。
    pub(crate) fn migrate_legacy_secrets(&self) -> Result<()> {
        // P12 热路径短路：本实例已检查/迁移过直接返回，不再每次
        // task_get/task_list 都跑 DDL 检查 + meta 查询。失败不置位，
        // 下次调用重试（与旧行为一致）。
        if self
            .secrets_migration_done
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Ok(());
        }
        let result = self.migrate_legacy_secrets_inner();
        if result.is_ok() {
            self.secrets_migration_done
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        result
    }

    fn migrate_legacy_secrets_inner(&self) -> Result<()> {
        crate::audit::ensure_safety_tables(&self.conn)?;
        let done: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM meta WHERE key='secret_ref_migration_v1'",
            [], |r| r.get(0)).unwrap_or(0);
        if done > 0 { return Ok(()); }
        self.immediate_tx(|_| {
            // 事务内复查标记（两进程同时首开只迁一次）
            let done: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM meta \
                 WHERE key='secret_ref_migration_v1'",
                [], |r| r.get(0)).unwrap_or(0);
            if done > 0 { return Ok(()); }
            for (table, owner_kind) in
                [("schedules", "schedule"), ("task_records", "task")] {
                let rows: Vec<(String, String)> = {
                    let mut stmt = self.conn.prepare(&format!(
                        "SELECT id,payload FROM {table}"))?;
                    let rows = stmt.query_map([], |r| Ok((
                        r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    rows
                };
                for (id, payload) in rows {
                    let Ok(parsed) = serde_json::from_str::<Value>(&payload)
                    else { continue };
                    // schedule payload 是整个 Schedule 序列化，
                    // 密钥在 .payload 内；task payload 即本体。
                    let extracted = if owner_kind == "schedule" {
                        let mut whole = parsed.clone();
                        if let Some(inner) = whole.get("payload").cloned() {
                            let masked = self.extract_secrets(
                                owner_kind, &id, &inner)?;
                            whole["payload"] = masked;
                        }
                        whole
                    } else {
                        self.extract_secrets(owner_kind, &id, &parsed)?
                    };
                    let text = serde_json::to_string(&extracted)?;
                    if text != payload {
                        self.conn.execute(&format!(
                            "UPDATE {table} SET payload=?2 WHERE id=?1"),
                            params![id, text])?;
                    }
                }
            }
            self.conn.execute(
                "INSERT OR REPLACE INTO meta(key,value) \
                 VALUES('secret_ref_migration_v1',?1)",
                params![now_secs().to_string()])?;
            Ok(())
        })
    }
}
