//! 自动化团队协作：模板版本、环境变量组与 SecretRef、连接重映射、
//! 角色权限矩阵、可审计导出包、执行结果归档。
//! 安全口径：密钥只存引用不存明文，导出必剥离，导出包带内容哈希可审计。
use crate::automation_backup::sha256_hex;
use crate::automation_registry::action_spec;
use crate::schedule_logic::strip_secrets;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

// ---------- 语义版本 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}
impl SemVer {
    pub fn parse(s: &str) -> Result<Self, String> {
        let core = s.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("");
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err(format!("语义版本须为 x.y.z：{s}"));
        }
        let mut nums = [0u32; 3];
        for (i, p) in parts.iter().enumerate() {
            nums[i] = p.parse().map_err(|_| format!("语义版本段无效：{s}"))?;
        }
        Ok(Self { major: nums[0], minor: nums[1], patch: nums[2] })
    }
    pub fn to_string(&self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.patch)
    }
    /// 主版本不同视为不兼容（破坏性变更）
    pub fn compatible_with(&self, other: &SemVer) -> bool {
        self.major == other.major
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateVersion {
    pub template_id: String,
    pub version: String,
    pub changelog: Vec<String>,
    /// 需要的最低应用版本
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_app_version: Option<String>,
    /// 模板用到的动作（兼容检查对照注册表）
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CompatReport {
    pub ok: bool,
    pub problems: Vec<String>,
}

/// 模板兼容检查：版本格式、应用版本下限、动作是否在注册表且受支持。
pub fn check_template_compat(tpl: &TemplateVersion, app_version: &str) -> CompatReport {
    let mut problems = Vec::new();
    if let Err(e) = SemVer::parse(&tpl.version) {
        problems.push(e);
    }
    if let Some(min) = &tpl.min_app_version {
        match (SemVer::parse(min), SemVer::parse(app_version)) {
            (Ok(min_v), Ok(app_v)) if app_v < min_v => problems.push(format!(
                "模板需要应用版本 >= {min}，当前 {app_version}"
            )),
            (Err(e), _) => problems.push(format!("min_app_version 无效：{e}")),
            _ => {}
        }
    }
    for action in &tpl.actions {
        match action_spec(action) {
            None => problems.push(format!("模板含未知动作：{action}")),
            Some(spec) if !spec.supported => problems.push(format!(
                "模板动作「{}」暂不支持：{}",
                spec.name_zh,
                spec.unsupported_reason.unwrap_or("执行层未实现")
            )),
            _ => {}
        }
    }
    CompatReport { ok: problems.is_empty(), problems }
}

/// 选最新兼容版本：同主版本内取最高；无兼容返回 None。
pub fn latest_compatible<'a>(
    versions: &'a [TemplateVersion],
    current: &SemVer,
) -> Option<&'a TemplateVersion> {
    versions
        .iter()
        .filter_map(|v| SemVer::parse(&v.version).ok().map(|sv| (sv, v)))
        .filter(|(sv, _)| sv.compatible_with(current) && sv >= current)
        .max_by_key(|(sv, _)| *sv)
        .map(|(_, v)| v)
}

// ---------- 环境变量组与 SecretRef ----------
/// 密钥引用：只存引用（保险库条目 id/提供方），绝不存明文。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretRef {
    pub ref_id: String,
    /// vault / keychain / env 等提供方标识
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    /// 普通变量值；secret 变量必须为 None（只留 secret_ref）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretRef>,
}

impl EnvVar {
    pub fn plain(name: &str, value: &str) -> Self {
        Self { name: name.into(), value: Some(value.into()), secret_ref: None }
    }
    pub fn secret(name: &str, ref_id: &str, provider: &str) -> Self {
        Self {
            name: name.into(),
            value: None,
            secret_ref: Some(SecretRef { ref_id: ref_id.into(), provider: provider.into() }),
        }
    }
    pub fn is_secret(&self) -> bool {
        self.secret_ref.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvGroup {
    pub name: String,
    pub vars: Vec<EnvVar>,
}

impl EnvGroup {
    /// 校验：重名、secret 带明文、空引用都报错。
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        let mut seen = HashSet::new();
        for v in &self.vars {
            if v.name.trim().is_empty() {
                errs.push("环境变量名不能为空".into());
            } else if !seen.insert(v.name.clone()) {
                errs.push(format!("环境变量重名：{}", v.name));
            }
            if let Some(sr) = &v.secret_ref {
                if v.value.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
                    errs.push(format!(
                        "密钥变量 {} 同时带明文值与引用，禁止（只存引用）",
                        v.name
                    ));
                }
                if sr.ref_id.trim().is_empty() {
                    errs.push(format!("密钥变量 {} 的引用 id 为空", v.name));
                }
            }
        }
        errs
    }

    /// 导出形态：剥离一切明文密钥值，只留 SecretRef。
    /// 即使内存里误带了明文，导出也强制清空。
    pub fn export(&self) -> EnvGroup {
        EnvGroup {
            name: self.name.clone(),
            vars: self
                .vars
                .iter()
                .map(|v| {
                    if v.is_secret() {
                        EnvVar { name: v.name.clone(), value: None, secret_ref: v.secret_ref.clone() }
                    } else {
                        v.clone()
                    }
                })
                .collect(),
        }
    }
}

// ---------- 连接重映射 ----------
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RemapReport {
    pub ok: bool,
    /// 模板引用但映射表没给的 asset id
    pub unmapped: Vec<String>,
    /// 映射目标不在本机连接集合里的
    pub unknown_targets: Vec<String>,
    /// 多个来源映射到同一目标（警告，不阻断）
    pub collisions: Vec<String>,
}

/// 导入时 asset id 映射校验：引用全覆盖、目标真实存在。
pub fn validate_remap(
    referenced_asset_ids: &[String],
    mapping: &BTreeMap<String, String>,
    available_asset_ids: &HashSet<String>,
) -> RemapReport {
    let mut report = RemapReport::default();
    for id in referenced_asset_ids {
        match mapping.get(id) {
            None => report.unmapped.push(id.clone()),
            Some(target) if !available_asset_ids.contains(target) => {
                report.unknown_targets.push(format!("{id} -> {target}"));
            }
            _ => {}
        }
    }
    let mut by_target: BTreeMap<&str, usize> = BTreeMap::new();
    for target in mapping.values() {
        *by_target.entry(target.as_str()).or_default() += 1;
    }
    for (target, count) in by_target {
        if count > 1 {
            report.collisions.push(format!("{count} 个来源映射到同一连接 {target}"));
        }
    }
    report.ok = report.unmapped.is_empty() && report.unknown_targets.is_empty();
    report
}

/// 把 spec JSON 里的 asset_id 按映射表替换（递归），返回替换次数。
/// 未映射的保持原样（由 validate_remap 先行拦截）。
pub fn apply_remap(spec: &Value, mapping: &BTreeMap<String, String>) -> (Value, usize) {
    fn walk(v: &Value, mapping: &BTreeMap<String, String>, count: &mut usize) -> Value {
        match v {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, x)| {
                        if k == "asset_id" {
                            if let Some(id) = x.as_str() {
                                if let Some(target) = mapping.get(id) {
                                    *count += 1;
                                    return (k.clone(), Value::String(target.clone()));
                                }
                            }
                        }
                        (k.clone(), walk(x, mapping, count))
                    })
                    .collect(),
            ),
            Value::Array(a) => {
                Value::Array(a.iter().map(|x| walk(x, mapping, count)).collect())
            }
            other => other.clone(),
        }
    }
    let mut count = 0;
    let out = walk(spec, mapping, &mut count);
    (out, count)
}

// ---------- 角色权限 ----------
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRole {
    Viewer,
    Operator,
    Admin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    View,
    Run,
    Edit,
    Approve,
    Delete,
    Export,
    ManageSecrets,
    ManageMembers,
}

/// 权限矩阵：viewer 只读；operator 可运行/编辑/审批/导出；
/// admin 全有。删除、密钥、成员管理仅 admin。
pub fn can(role: TeamRole, perm: Permission) -> bool {
    use Permission::*;
    use TeamRole::*;
    match role {
        Viewer => perm == View,
        Operator => matches!(perm, View | Run | Edit | Approve | Export),
        Admin => true,
    }
}

pub fn permission_matrix() -> BTreeMap<String, BTreeMap<String, bool>> {
    let roles = [("viewer", TeamRole::Viewer), ("operator", TeamRole::Operator), ("admin", TeamRole::Admin)];
    let perms = [
        ("view", Permission::View), ("run", Permission::Run), ("edit", Permission::Edit),
        ("approve", Permission::Approve), ("delete", Permission::Delete),
        ("export", Permission::Export), ("manage_secrets", Permission::ManageSecrets),
        ("manage_members", Permission::ManageMembers),
    ];
    roles
        .iter()
        .map(|(rn, role)| {
            (
                rn.to_string(),
                perms.iter().map(|(pn, p)| (pn.to_string(), can(*role, *p))).collect(),
            )
        })
        .collect()
}

// ---------- 可审计导出包 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportPackage {
    pub exported_by: String,
    pub exported_at: i64,
    /// 剥离密钥后的内容
    pub content: Value,
    /// content 规范 JSON 的 sha256（审计核对防篡改）
    pub content_sha256: String,
    /// 被剥离的密钥路径清单
    pub stripped_secrets: Vec<String>,
    pub env_groups: Vec<EnvGroup>,
}

/// 生成导出包：内容过 strip_secrets、环境组只留引用、附哈希与导出人。
pub fn build_export(
    exported_by: &str,
    exported_at: i64,
    content: &Value,
    env_groups: &[EnvGroup],
) -> ExportPackage {
    let (clean, stripped) = strip_secrets(content);
    let canonical = clean.to_string();
    ExportPackage {
        exported_by: exported_by.to_string(),
        exported_at,
        content_sha256: sha256_hex(canonical.as_bytes()),
        content: clean,
        stripped_secrets: stripped,
        env_groups: env_groups.iter().map(|g| g.export()).collect(),
    }
}

/// 校验导出包哈希未被篡改。
pub fn verify_export(pkg: &ExportPackage) -> bool {
    sha256_hex(pkg.content.to_string().as_bytes()) == pkg.content_sha256
}

// ---------- 执行结果归档 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunArchive {
    pub run_id: String,
    pub schedule_id: String,
    pub schedule_name: String,
    /// completed/partial/failed/cancelled/unknown
    pub status: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub triggered_by: String,
    /// 每目标结果摘要 (target, status)
    pub target_results: Vec<(String, String)>,
    /// 证据引用（日志/报告/告警证据 id）
    pub evidence_refs: Vec<String>,
    pub archived_at: i64,
}

impl RunArchive {
    /// 归档完整性：终态、时间序、目标结果齐全才算可归档。
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        if !matches!(
            self.status.as_str(),
            "completed" | "partial" | "failed" | "cancelled" | "unknown"
        ) {
            errs.push(format!("运行 {} 未到终态（{}），不能归档", self.run_id, self.status));
        }
        if self.finished_at < self.started_at {
            errs.push("归档时间序错误：finished_at 早于 started_at".into());
        }
        if self.target_results.is_empty() {
            errs.push("归档缺少每目标结果".into());
        }
        if self.triggered_by.trim().is_empty() {
            errs.push("归档缺少触发者（审计需要）".into());
        }
        errs
    }

    pub fn success_rate(&self) -> Option<f64> {
        if self.target_results.is_empty() {
            return None;
        }
        let ok = self.target_results.iter().filter(|(_, s)| s == "ok").count();
        Some((ok as f64 * 1000.0 / self.target_results.len() as f64).round() / 10.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn semver_and_template_compat() {
        assert!(SemVer::parse("v1.2.3").unwrap() < SemVer::parse("1.10.0").unwrap());
        assert!(SemVer::parse("1.2").is_err());
        let tpl = TemplateVersion {
            template_id: "t1".into(),
            version: "1.2.0".into(),
            changelog: vec!["新增磁盘清理".into()],
            min_app_version: Some("0.2.0".into()),
            actions: vec!["backup_db".into(), "nope".into()],
        };
        let report = check_template_compat(&tpl, "0.1.0");
        assert!(!report.ok);
        assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
        let versions = vec![
            TemplateVersion { version: "1.3.0".into(), ..tpl.clone() },
            TemplateVersion { version: "2.0.0".into(), ..tpl.clone() },
            TemplateVersion { version: "1.2.5".into(), ..tpl.clone() },
        ];
        let latest = latest_compatible(&versions, &SemVer::parse("1.2.0").unwrap()).unwrap();
        assert_eq!(latest.version, "1.3.0", "主版本不同不算兼容升级");
    }

    #[test]
    fn secret_ref_export_strips_plaintext() {
        let mut group = EnvGroup {
            name: "生产".into(),
            vars: vec![
                EnvVar::plain("REGION", "cn"),
                EnvVar::secret("DB_PASSWORD", "vault-item-1", "vault"),
            ],
        };
        assert!(group.validate().is_empty());
        // 误带明文：校验报错，导出强制剥离
        group.vars[1].value = Some("plain-secret".into());
        assert!(!group.validate().is_empty());
        let exported = group.export();
        assert_eq!(exported.vars[1].value, None);
        assert_eq!(exported.vars[1].secret_ref.as_ref().unwrap().ref_id, "vault-item-1");
        let text = serde_json::to_string(&exported).unwrap();
        assert!(!text.contains("plain-secret"));
    }

    #[test]
    fn remap_validation_and_apply() {
        let referenced = vec!["old-db".to_string(), "old-ssh".to_string()];
        let mut mapping = BTreeMap::new();
        mapping.insert("old-db".to_string(), "new-db".to_string());
        let available: HashSet<String> = ["new-db".to_string()].into_iter().collect();
        let report = validate_remap(&referenced, &mapping, &available);
        assert!(!report.ok);
        assert_eq!(report.unmapped, vec!["old-ssh"]);
        mapping.insert("old-ssh".to_string(), "ghost".to_string());
        let report = validate_remap(&referenced, &mapping, &available);
        assert_eq!(report.unknown_targets.len(), 1);
        mapping.insert("old-ssh".to_string(), "new-db".to_string());
        let report = validate_remap(&referenced, &mapping, &available);
        assert!(report.ok);
        assert_eq!(report.collisions.len(), 1);

        let spec = json!({"targets":[{"type":"db","asset_id":"old-db"}],
            "steps":[{"action":"sql","config":{"asset_id":"old-ssh"}}]});
        let (out, count) = apply_remap(&spec, &mapping);
        assert_eq!(count, 2);
        assert_eq!(out["targets"][0]["asset_id"], "new-db");
    }

    #[test]
    fn roles_export_archive() {
        assert!(can(TeamRole::Viewer, Permission::View));
        assert!(!can(TeamRole::Viewer, Permission::Run));
        assert!(can(TeamRole::Operator, Permission::Approve));
        assert!(!can(TeamRole::Operator, Permission::ManageSecrets));
        assert!(can(TeamRole::Admin, Permission::Delete));
        assert_eq!(permission_matrix().len(), 3);

        let content = json!({"name":"备份","config":{"password":"hunter2","dir":"/tmp"}});
        let pkg = build_export("alice", 1000, &content, &[]);
        assert!(!pkg.content.to_string().contains("hunter2"));
        assert_eq!(pkg.stripped_secrets.len(), 1);
        assert!(verify_export(&pkg));
        let mut tampered = pkg.clone();
        tampered.content["name"] = json!("被改过");
        assert!(!verify_export(&tampered));

        let archive = RunArchive {
            run_id: "r1".into(), schedule_id: "s1".into(), schedule_name: "备份".into(),
            status: "partial".into(), started_at: 100, finished_at: 200,
            triggered_by: "cron".into(),
            target_results: vec![("a".into(), "ok".into()), ("b".into(), "failed".into())],
            evidence_refs: vec!["log-1".into()], archived_at: 300,
        };
        assert!(archive.validate().is_empty());
        assert_eq!(archive.success_rate(), Some(50.0));
        let mut running = archive.clone();
        running.status = "running".into();
        assert!(!running.validate().is_empty());
    }
}
