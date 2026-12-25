//! 可版本化数据库模型：目录式模型文件读写（配合 Git 做版本管理）。
//!
//! 目录布局（`dir` 为模型根目录，通常是一个 Git 仓库）：
//! ```text
//! <dir>/
//!   model.json            清单：方言/数据库/对象索引（kind、name、相对路径）
//!   tables/<表名>.sql     表 DDL，一对象一文件，diff 友好
//!   views/<视图名>.sql
//!   routines/<例程名>.sql  存储过程/函数/触发器
//!   .lmdesk/versions/     保存的迁移版本脚本（<id>.sql + <id>.json 元数据）
//! ```
//! 对象名落盘前做文件名安全清洗（防路径穿越/非法字符），原始名保存在
//! 清单里，读取以清单为准，不靠文件名反推。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{DbError, Result};

/// 一个数据库对象的 DDL（导出入参 / diff 入参）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelObject {
    /// 对象种类：table / view / routine / procedure / function / trigger 等。
    pub kind: String,
    pub name: String,
    pub ddl: String,
}

/// 清单中的对象索引项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifestEntry {
    pub kind: String,
    pub name: String,
    /// 相对模型根目录的路径（正斜杠分隔），如 `tables/users.sql`。
    pub path: String,
}

/// `model.json` 清单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifest {
    #[serde(default = "default_format_version")]
    pub format_version: u32,
    #[serde(default)]
    pub dialect: String,
    #[serde(default)]
    pub database: String,
    /// 导出时间（UTC，ISO 8601）。
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub objects: Vec<ModelManifestEntry>,
}

fn default_format_version() -> u32 {
    1
}

impl Default for ModelManifest {
    fn default() -> Self {
        Self {
            format_version: default_format_version(),
            dialect: String::new(),
            database: String::new(),
            exported_at: String::new(),
            objects: Vec::new(),
        }
    }
}

/// 读取模型得到的对象（带来源文件相对路径）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFileObject {
    pub kind: String,
    pub name: String,
    pub ddl: String,
    pub path: String,
}

/// `read_model` 的返回：清单 + 全部对象。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSnapshot {
    pub manifest: ModelManifest,
    pub objects: Vec<ModelFileObject>,
}

/// diff 结果中的对象引用（kind + name 对齐）。
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModelObjectRef {
    pub kind: String,
    pub name: String,
}

/// 模型与现网对象的差异。
///
/// 方向约定：以已保存模型为基准看现网——`added` 是现网有、模型里没有
/// （现网新增，尚未纳入模型）；`removed` 是模型里有、现网没有（现网已删）；
/// `changed` 是两边都有但 DDL 规范化后仍不一致。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDiff {
    pub added: Vec<ModelObjectRef>,
    pub removed: Vec<ModelObjectRef>,
    pub changed: Vec<ModelObjectRef>,
}

/// 一份保存的版本脚本（`.lmdesk/versions/`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelVersion {
    /// 版本 id（时间戳生成，如 `20261225104113-123`）。
    pub id: String,
    pub note: String,
    /// 保存时间（UTC，ISO 8601）。
    pub created_at: String,
    /// 脚本相对模型根目录的路径。
    pub path: String,
    /// 脚本内容（list_versions 一并读出，前端可直接预览/执行）。
    #[serde(default)]
    pub script: String,
}

fn other(msg: impl Into<String>) -> DbError {
    DbError::Other(msg.into())
}

fn io_err(what: &str, path: &Path, e: &std::io::Error) -> DbError {
    other(format!("{what}「{}」失败：{e}", path.display()))
}

/// 种类规范化：小写、复数转单数，diff/落盘统一口径。
pub fn normalize_model_kind(kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "tables" => "table".into(),
        "views" => "view".into(),
        "routines" => "routine".into(),
        "procedures" => "procedure".into(),
        "functions" => "function".into(),
        "triggers" => "trigger".into(),
        "indexes" | "indices" => "index".into(),
        "sequences" => "sequence".into(),
        other => other.to_string(),
    }
}

/// 种类 -> 子目录名。未知种类落到清洗后的 `<kind>s` 目录，清单仍可读回。
fn kind_dir(kind: &str) -> String {
    match kind {
        "table" => "tables".into(),
        "view" => "views".into(),
        "routine" | "procedure" | "function" | "trigger" => "routines".into(),
        other => {
            let base = sanitize_file_stem(other);
            if base.ends_with('s') {
                base
            } else {
                format!("{base}s")
            }
        }
    }
}

/// 文件名清洗：只留字母数字（含中文）与 `-_.`，其余换 `_`；
/// 去掉首尾的点/空格，防 `..` 穿越与 Windows 保留名。清洗后为空返回空串。
pub fn sanitize_file_stem(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while out.starts_with(['.', ' ']) {
        out.remove(0);
    }
    while out.ends_with(['.', ' ']) {
        out.pop();
    }
    // 连续点（如清洗后残留的 `..` 片段）压成单点，彻底断掉穿越形态
    while out.contains("..") {
        out = out.replace("..", ".");
    }
    if out.chars().count() > 100 {
        out = out.chars().take(100).collect();
        while out.ends_with(['.', ' ']) {
            out.pop();
        }
    }
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&out.to_ascii_uppercase().as_str()) {
        out.push('_');
    }
    out
}

fn fnv1a_hex(data: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", hash as u32)
}

/// UTC 时间格式化（不引 chrono）：返回 (ISO 8601, 紧凑时间戳, 毫秒)。
fn now_utc() -> (String, String, u32) {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let (hh, mm, ss) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    (
        format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z"),
        format!("{year:04}{m:02}{d:02}{hh:02}{mm:02}{ss:02}"),
        millis,
    )
}

/// 校验清单里的相对路径安全（无绝对路径、无 `..`），返回拼接后的完整路径。
fn safe_join(dir: &Path, rel: &str) -> Result<PathBuf> {
    let rel_path = Path::new(rel);
    if rel.trim().is_empty()
        || rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(other(format!("模型清单中的路径不安全：{rel}")));
    }
    Ok(dir.join(rel_path))
}

/// 导出模型到目录：写 `tables/`、`views/`、`routines/`（及其它种类目录）
/// 下的一对象一文件 + `model.json` 清单，返回写入的相对文件清单
/// （含 `model.json`，已排序）。
///
/// 再次导出到同一目录时，旧清单里有、新对象里没有的文件会被删除
/// （只删旧清单登记过的文件，不动目录里其它文件）。
pub fn export_model(
    dir: &Path,
    dialect: &str,
    database: &str,
    objects: &[ModelObject],
) -> Result<Vec<String>> {
    if dir.as_os_str().is_empty() {
        return Err(other("模型目录不能为空"));
    }
    // 先全量校验再落盘，避免写一半才发现入参有问题
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut prepared: Vec<(String, String, String)> = Vec::new(); // (kind, name, ddl)
    for obj in objects {
        let kind = normalize_model_kind(&obj.kind);
        let name = obj.name.trim().to_string();
        if kind.is_empty() || name.is_empty() {
            return Err(other("模型对象缺少 kind 或 name"));
        }
        if obj.ddl.trim().is_empty() {
            return Err(other(format!("对象「{kind} {name}」的 DDL 为空")));
        }
        if !seen.insert((kind.clone(), name.clone())) {
            return Err(other(format!("模型对象重复：{kind} {name}")));
        }
        prepared.push((kind, name, obj.ddl.clone()));
    }
    prepared.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    // 分配文件名：清洗后撞名（如 `a/b` 与 `a:b`）时给后者加哈希后缀
    let mut used: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut entries: Vec<ModelManifestEntry> = Vec::new();
    for (kind, name, _) in &prepared {
        let stem = sanitize_file_stem(name);
        if stem.is_empty() {
            return Err(other(format!("对象名「{name}」无法生成安全文件名")));
        }
        let sub = kind_dir(kind);
        let mut rel = format!("{sub}/{stem}.sql");
        if let Some(prev) = used.get(&rel) {
            if prev != &(kind.clone(), name.clone()) {
                rel = format!("{sub}/{stem}-{}.sql", fnv1a_hex(&format!("{kind}\0{name}")));
            }
        }
        if used.contains_key(&rel) {
            return Err(other(format!("对象「{kind} {name}」的文件名冲突：{rel}")));
        }
        used.insert(rel.clone(), (kind.clone(), name.clone()));
        entries.push(ModelManifestEntry {
            kind: kind.clone(),
            name: name.clone(),
            path: rel,
        });
    }

    std::fs::create_dir_all(dir).map_err(|e| io_err("创建模型目录", dir, &e))?;
    for sub in ["tables", "views", "routines"] {
        let p = dir.join(sub);
        std::fs::create_dir_all(&p).map_err(|e| io_err("创建模型子目录", &p, &e))?;
    }
    // 旧清单登记过、新导出没有的文件删除（对象已被删/改名）
    let new_paths: BTreeSet<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    if let Ok(old) = read_manifest(dir) {
        for entry in &old.objects {
            if !new_paths.contains(entry.path.as_str()) {
                if let Ok(p) = safe_join(dir, &entry.path) {
                    match std::fs::remove_file(&p) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(io_err("删除旧模型文件", &p, &e)),
                    }
                }
            }
        }
    }
    for (entry, (_, _, ddl)) in entries.iter().zip(prepared.iter()) {
        let p = safe_join(dir, &entry.path)?;
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("创建模型子目录", parent, &e))?;
        }
        let mut body = ddl.trim_end().to_string();
        body.push('\n');
        std::fs::write(&p, body).map_err(|e| io_err("写入模型文件", &p, &e))?;
    }
    let (exported_at, _, _) = now_utc();
    let manifest = ModelManifest {
        format_version: default_format_version(),
        dialect: dialect.trim().to_string(),
        database: database.trim().to_string(),
        exported_at,
        objects: entries,
    };
    let manifest_path = dir.join("model.json");
    let text = serde_json::to_string_pretty(&manifest)
        .map_err(|e| other(format!("序列化模型清单失败：{e}")))?;
    std::fs::write(&manifest_path, format!("{text}\n"))
        .map_err(|e| io_err("写入模型清单", &manifest_path, &e))?;

    let mut files: Vec<String> = manifest.objects.iter().map(|e| e.path.clone()).collect();
    files.push("model.json".to_string());
    files.sort();
    Ok(files)
}

fn read_manifest(dir: &Path) -> Result<ModelManifest> {
    let path = dir.join("model.json");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            other(format!(
                "目录「{}」里没有 model.json，不是已导出的模型目录",
                dir.display()
            ))
        } else {
            io_err("读取模型清单", &path, &e)
        }
    })?;
    serde_json::from_str(&text).map_err(|e| other(format!("解析 model.json 失败：{e}")))
}

/// 读取目录式模型：清单 + 各对象 DDL（按清单顺序）。
pub fn read_model(dir: &Path) -> Result<ModelSnapshot> {
    if dir.as_os_str().is_empty() {
        return Err(other("模型目录不能为空"));
    }
    let manifest = read_manifest(dir)?;
    let mut objects = Vec::with_capacity(manifest.objects.len());
    for entry in &manifest.objects {
        let p = safe_join(dir, &entry.path)?;
        let ddl = std::fs::read_to_string(&p).map_err(|e| io_err("读取模型文件", &p, &e))?;
        objects.push(ModelFileObject {
            kind: entry.kind.clone(),
            name: entry.name.clone(),
            ddl: ddl.trim_end_matches(['\r', '\n']).to_string(),
            path: entry.path.clone(),
        });
    }
    Ok(ModelSnapshot { manifest, objects })
}

/// DDL 规范化（diff 比较用）：空白折叠、去尾部分号。
/// 不做大小写折叠，避免掩盖字符串字面量/标识符的真实变化。
pub fn normalize_ddl(ddl: &str) -> String {
    let collapsed = ddl.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.trim_end_matches([';', ' ']).to_string()
}

/// 模型对象 vs 现网对象 diff（kind+name 对齐，方向见 [`ModelDiff`]）。
pub fn diff_model(model_objects: &[ModelObject], live_objects: &[ModelObject]) -> ModelDiff {
    fn index(objects: &[ModelObject]) -> BTreeMap<(String, String), String> {
        objects
            .iter()
            .map(|o| {
                (
                    (normalize_model_kind(&o.kind), o.name.trim().to_string()),
                    normalize_ddl(&o.ddl),
                )
            })
            .collect()
    }
    let model = index(model_objects);
    let live = index(live_objects);
    let mut diff = ModelDiff::default();
    for (key, ddl) in &live {
        match model.get(key) {
            None => diff.added.push(ModelObjectRef {
                kind: key.0.clone(),
                name: key.1.clone(),
            }),
            Some(old) if old != ddl => diff.changed.push(ModelObjectRef {
                kind: key.0.clone(),
                name: key.1.clone(),
            }),
            _ => {}
        }
    }
    for key in model.keys() {
        if !live.contains_key(key) {
            diff.removed.push(ModelObjectRef {
                kind: key.0.clone(),
                name: key.1.clone(),
            });
        }
    }
    diff
}

/// 保存一份版本脚本到 `<dir>/.lmdesk/versions/`（`.sql` + `.json` 元数据）。
pub fn save_version(dir: &Path, note: &str, script: &str) -> Result<ModelVersion> {
    if dir.as_os_str().is_empty() {
        return Err(other("模型目录不能为空"));
    }
    if script.trim().is_empty() {
        return Err(other("版本脚本为空，未保存"));
    }
    let versions_dir = dir.join(".lmdesk").join("versions");
    std::fs::create_dir_all(&versions_dir).map_err(|e| io_err("创建版本目录", &versions_dir, &e))?;
    let (created_at, compact, millis) = now_utc();
    let base = format!("{compact}-{millis:03}");
    let mut id = base.clone();
    let mut seq = 2;
    while versions_dir.join(format!("{id}.json")).exists() {
        id = format!("{base}-{seq}");
        seq += 1;
    }
    let rel = format!(".lmdesk/versions/{id}.sql");
    let script_path = versions_dir.join(format!("{id}.sql"));
    let mut body = script.trim_end().to_string();
    body.push('\n');
    std::fs::write(&script_path, &body).map_err(|e| io_err("写入版本脚本", &script_path, &e))?;
    let version = ModelVersion {
        id: id.clone(),
        note: note.trim().to_string(),
        created_at,
        path: rel,
        script: body.trim_end_matches('\n').to_string(),
    };
    let meta_path = versions_dir.join(format!("{id}.json"));
    let meta = serde_json::to_string_pretty(&version)
        .map_err(|e| other(format!("序列化版本元数据失败：{e}")))?;
    std::fs::write(&meta_path, format!("{meta}\n"))
        .map_err(|e| io_err("写入版本元数据", &meta_path, &e))?;
    Ok(version)
}

/// 列出已保存版本（新到旧）。目录/版本目录不存在时返回空列表。
pub fn list_versions(dir: &Path) -> Result<Vec<ModelVersion>> {
    if dir.as_os_str().is_empty() {
        return Err(other("模型目录不能为空"));
    }
    let versions_dir = dir.join(".lmdesk").join("versions");
    let read = match std::fs::read_dir(&versions_dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err("读取版本目录", &versions_dir, &e)),
    };
    let mut versions = Vec::new();
    for item in read {
        let item = item.map_err(|e| io_err("读取版本目录", &versions_dir, &e))?;
        let path = item.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|e| io_err("读取版本元数据", &path, &e))?;
        let mut version: ModelVersion = serde_json::from_str(&text)
            .map_err(|e| other(format!("解析版本元数据「{}」失败：{e}", path.display())))?;
        // 脚本以 .sql 文件为准（用户可能在 Git 里手改过），读不到保留元数据里的
        if let Ok(script_path) = safe_join(dir, &version.path) {
            if let Ok(script) = std::fs::read_to_string(&script_path) {
                version.script = script.trim_end_matches(['\r', '\n']).to_string();
            }
        }
        versions.push(version);
    }
    versions.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(versions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lmdb-model-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn obj(kind: &str, name: &str, ddl: &str) -> ModelObject {
        ModelObject {
            kind: kind.into(),
            name: name.into(),
            ddl: ddl.into(),
        }
    }

    #[test]
    fn export_and_read_round_trip() {
        let dir = temp_dir("roundtrip");
        let files = export_model(
            &dir,
            "mysql",
            "appdb",
            &[
                obj("table", "users", "CREATE TABLE users (id INT);"),
                obj("view", "v_users", "CREATE VIEW v_users AS SELECT id FROM users;"),
                obj("procedure", "p_clean", "CREATE PROCEDURE p_clean() BEGIN END;"),
                obj("function", "f_add", "CREATE FUNCTION f_add(a INT) RETURNS INT RETURN a;"),
            ],
        )
        .unwrap();
        assert_eq!(
            files,
            vec![
                "model.json",
                "routines/f_add.sql",
                "routines/p_clean.sql",
                "tables/users.sql",
                "views/v_users.sql",
            ]
        );
        let snap = read_model(&dir).unwrap();
        assert_eq!(snap.manifest.dialect, "mysql");
        assert_eq!(snap.manifest.database, "appdb");
        assert_eq!(snap.objects.len(), 4);
        let users = snap.objects.iter().find(|o| o.name == "users").unwrap();
        assert_eq!(users.kind, "table");
        assert_eq!(users.path, "tables/users.sql");
        assert_eq!(users.ddl, "CREATE TABLE users (id INT);");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_sanitizes_names_and_removes_stale() {
        let dir = temp_dir("sanitize");
        let files = export_model(
            &dir,
            "postgres",
            "db",
            &[
                obj("table", "../../evil", "CREATE TABLE evil (id INT);"),
                obj("table", "a/b:c", "CREATE TABLE x (id INT);"),
                obj("table", "用户 表", "CREATE TABLE u (id INT);"),
            ],
        )
        .unwrap();
        for f in &files {
            assert!(!f.contains(".."), "路径穿越未清洗：{f}");
            assert!(dir.join(f).exists(), "文件应落在模型目录内：{f}");
        }
        let snap = read_model(&dir).unwrap();
        assert!(snap.objects.iter().any(|o| o.name == "../../evil"));
        // 再次导出少一个对象，旧文件应被清掉
        export_model(
            &dir,
            "postgres",
            "db",
            &[obj("table", "a/b:c", "CREATE TABLE x (id INT);")],
        )
        .unwrap();
        let snap = read_model(&dir).unwrap();
        assert_eq!(snap.objects.len(), 1);
        let remaining: Vec<_> = std::fs::read_dir(dir.join("tables"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(remaining.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_rejects_duplicates_and_empty_ddl() {
        let dir = temp_dir("reject");
        assert!(export_model(
            &dir,
            "mysql",
            "db",
            &[
                obj("table", "t", "CREATE TABLE t (id INT);"),
                obj("tables", "t", "CREATE TABLE t (id INT);"),
            ],
        )
        .is_err());
        assert!(export_model(&dir, "mysql", "db", &[obj("table", "t", "  ")]).is_err());
        assert!(read_model(&dir).is_err(), "无 model.json 应报错");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diff_added_removed_changed() {
        let model = vec![
            obj("table", "users", "CREATE TABLE users (id INT);"),
            obj("table", "gone", "CREATE TABLE gone (id INT);"),
            obj("view", "v1", "CREATE VIEW v1 AS SELECT 1;"),
        ];
        let live = vec![
            // 仅空白/分号差异，不算 changed
            obj("table", "users", "CREATE  TABLE\nusers (id INT)"),
            obj("view", "v1", "CREATE VIEW v1 AS SELECT 2;"),
            obj("table", "fresh", "CREATE TABLE fresh (id INT);"),
        ];
        let diff = diff_model(&model, &live);
        assert_eq!(
            diff.added,
            vec![ModelObjectRef { kind: "table".into(), name: "fresh".into() }]
        );
        assert_eq!(
            diff.removed,
            vec![ModelObjectRef { kind: "table".into(), name: "gone".into() }]
        );
        assert_eq!(
            diff.changed,
            vec![ModelObjectRef { kind: "view".into(), name: "v1".into() }]
        );
    }

    #[test]
    fn save_and_list_versions() {
        let dir = temp_dir("versions");
        assert!(list_versions(&dir).unwrap().is_empty());
        let v1 = save_version(&dir, "加 users 表", "CREATE TABLE users (id INT);").unwrap();
        assert!(dir.join(&v1.path).exists());
        assert!(v1.path.starts_with(".lmdesk/versions/"));
        assert!(save_version(&dir, "空脚本", "  ").is_err());
        let list = list_versions(&dir).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].note, "加 users 表");
        assert_eq!(list[0].script, "CREATE TABLE users (id INT);");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
