//! 自动化备份清单与恢复演练：manifest（文件/大小/sha256）、校验、
//! 保留策略、恢复演练计划（演练目标隔离）、加密标记与失败告警判定。
//! 核心口径：仅生成文件不算成功，校验不过 = 失败。
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// SHA-256（FIPS 180-4）纯实现，lm-core 无 sha2 依赖，避免为清单校验加依赖。
/// 增量式：大备份文件流式喂入，不整文件读进内存（R08）。
pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}
const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
impl Sha256 {
    pub fn new() -> Self {
        Self { h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
            0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19],
            buf: [0; 64], buf_len: 0, total_len: 0 }
    }
    fn compress(h: &mut [u32; 8], chunk: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i*4], chunk[i*4+1], chunk[i*4+2], chunk[i*4+3]]);
        }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch)
                .wrapping_add(SHA256_K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (hi, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *hi = hi.wrapping_add(v);
        }
    }
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.h, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            Self::compress(&mut self.h, &data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }
    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 { self.update(&[0]); }
        // 长度字段不计入 total_len 的语义已结束，直接拼块
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.h, &block);
        self.h.iter().map(|x| format!("{x:08x}")).collect()
    }
}
impl Default for Sha256 { fn default() -> Self { Self::new() } }

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
}

/// 流式读文件算 (长度, sha256)，64KiB 分块，不整文件进内存。
pub fn stream_file_digest(path: &std::path::Path) -> std::io::Result<FileDigest> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 { break; }
        size += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok(FileDigest { size, sha256: hasher.finalize_hex() })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupFileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub id: String,
    pub created_at: i64,
    /// 来源目标标识（asset id 或路径），恢复演练隔离校验用
    pub source_target: String,
    pub files: Vec<BackupFileEntry>,
    pub total_bytes: u64,
    pub encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption_algo: Option<String>,
    /// 清单自身校验是否已通过（生成时必须经 verify_manifest 确认）
    #[serde(default)]
    pub verified: bool,
}

/// 由 (路径, 内容) 生成 manifest。空文件集直接报错——没有文件的
/// 「备份成功」是伪成功。
pub fn build_manifest(
    id: &str,
    created_at: i64,
    source_target: &str,
    files: &[(String, Vec<u8>)],
    encrypted: bool,
    encryption_algo: Option<String>,
) -> Result<BackupManifest, String> {
    if files.is_empty() {
        return Err("备份文件集为空，不能生成成功清单".into());
    }
    if encrypted && encryption_algo.as_deref().unwrap_or("").trim().is_empty() {
        return Err("标记为加密备份必须注明加密算法".into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();
    let mut total = 0u64;
    for (path, bytes) in files {
        if path.trim().is_empty() {
            return Err("备份文件路径不能为空".into());
        }
        if !seen.insert(path.clone()) {
            return Err(format!("备份清单路径重复：{path}"));
        }
        total += bytes.len() as u64;
        entries.push(BackupFileEntry {
            path: path.clone(),
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        });
    }
    Ok(BackupManifest {
        id: id.to_string(),
        created_at,
        source_target: source_target.to_string(),
        files: entries,
        total_bytes: total,
        encrypted,
        encryption_algo,
        verified: false,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub missing: Vec<String>,
    pub size_mismatch: Vec<String>,
    pub hash_mismatch: Vec<String>,
    pub extra: Vec<String>,
}

/// 实际文件的后端证据（流式读出，不接受用户填写的长度/哈希）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileDigest {
    pub size: u64,
    pub sha256: String,
}

/// 对照实际文件摘要（路径->长度+sha256）校验 manifest。ok 仅当文件
/// 齐全且大小与 sha256 全对；多余文件记 extra 但不判失败。
/// R08：摘要必须由后端流式读真实文件生成，调用方不得把用户填写的
/// exists/size/checksum 塞进来冒充证据。
pub fn verify_manifest(manifest: &BackupManifest,
    actual: &BTreeMap<String, FileDigest>) -> VerifyReport {
    let mut r = VerifyReport::default();
    if manifest.files.is_empty() {
        return r; // 空清单永远不算校验通过
    }
    let listed: std::collections::HashSet<&str> =
        manifest.files.iter().map(|f| f.path.as_str()).collect();
    for entry in &manifest.files {
        match actual.get(&entry.path) {
            None => r.missing.push(entry.path.clone()),
            Some(digest) => {
                if digest.size != entry.size {
                    r.size_mismatch.push(entry.path.clone());
                } else if digest.sha256.to_ascii_lowercase()
                    != entry.sha256.to_ascii_lowercase() {
                    r.hash_mismatch.push(entry.path.clone());
                }
            }
        }
    }
    for path in actual.keys() {
        if !listed.contains(path.as_str()) {
            r.extra.push(path.clone());
        }
    }
    r.ok = r.missing.is_empty() && r.size_mismatch.is_empty() && r.hash_mismatch.is_empty();
    r
}

/// 内存字节版（小文件/测试）：先算摘要再走同一 verify_manifest。
pub fn verify_manifest_bytes(manifest: &BackupManifest,
    actual: &BTreeMap<String, Vec<u8>>) -> VerifyReport {
    let digests = actual.iter().map(|(path, bytes)| (path.clone(),
        FileDigest { size: bytes.len() as u64, sha256: sha256_hex(bytes) })).collect();
    verify_manifest(manifest, &digests)
}

/// 单文件校验证据：状态由后端生成，缺失/不可读为 unknown 语义
/// （status=missing/unreadable），绝不默认通过。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileVerifyEvidence {
    pub path: String,
    /// ok / missing / size_mismatch / hash_mismatch / unreadable / invalid_path
    pub status: String,
    pub expected_size: u64,
    pub actual_size: Option<u64>,
    pub expected_sha256: String,
    pub actual_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamingVerify {
    pub report: VerifyReport,
    pub evidence: Vec<FileVerifyEvidence>,
    /// verified（全对）/ failed（大小或哈希不符）/ unknown（缺失或不可读）
    pub status: String,
}

/// 按 manifest 在 base_dir 下流式验证实际文件：逐文件分块读长度与
/// sha256 后调用 verify_manifest。清单路径必须是 base_dir 内的相对
/// 路径（拒绝绝对路径与 .. 穿越，防清单指向目录外任意文件）。
pub fn verify_manifest_files(manifest: &BackupManifest,
    base_dir: &std::path::Path) -> StreamingVerify {
    let mut digests: BTreeMap<String, FileDigest> = BTreeMap::new();
    let mut evidence = Vec::new();
    for entry in &manifest.files {
        let rel = std::path::Path::new(&entry.path);
        let safe = !entry.path.trim().is_empty() && !rel.is_absolute()
            && rel.components().all(|c| matches!(c,
                std::path::Component::Normal(_) | std::path::Component::CurDir));
        if !safe {
            evidence.push(FileVerifyEvidence { path: entry.path.clone(),
                status: "invalid_path".into(), expected_size: entry.size,
                actual_size: None, expected_sha256: entry.sha256.clone(),
                actual_sha256: None, error: "清单路径不是备份目录内的相对路径".into() });
            continue;
        }
        match stream_file_digest(&base_dir.join(rel)) {
            Ok(digest) => {
                let status = if digest.size != entry.size { "size_mismatch" }
                    else if digest.sha256.to_ascii_lowercase()
                        != entry.sha256.to_ascii_lowercase() { "hash_mismatch" }
                    else { "ok" };
                evidence.push(FileVerifyEvidence { path: entry.path.clone(),
                    status: status.into(), expected_size: entry.size,
                    actual_size: Some(digest.size),
                    expected_sha256: entry.sha256.clone(),
                    actual_sha256: Some(digest.sha256.clone()), error: String::new() });
                digests.insert(entry.path.clone(), digest);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                evidence.push(FileVerifyEvidence { path: entry.path.clone(),
                    status: "missing".into(), expected_size: entry.size,
                    actual_size: None, expected_sha256: entry.sha256.clone(),
                    actual_sha256: None, error: "备份文件不存在".into() });
            }
            Err(e) => {
                evidence.push(FileVerifyEvidence { path: entry.path.clone(),
                    status: "unreadable".into(), expected_size: entry.size,
                    actual_size: None, expected_sha256: entry.sha256.clone(),
                    actual_sha256: None, error: format!("读取备份文件失败：{e}") });
            }
        }
    }
    let report = verify_manifest(manifest, &digests);
    let status = if report.ok && evidence.iter().all(|e| e.status == "ok")
        && !evidence.is_empty() {
        "verified"
    } else if evidence.iter().any(|e| matches!(e.status.as_str(),
        "size_mismatch" | "hash_mismatch" | "invalid_path")) {
        "failed"
    } else {
        "unknown"
    }.to_string();
    StreamingVerify { report, evidence, status }
}

/// 备份是否可判成功：清单非空且校验通过。仅生成文件不算。
pub fn backup_succeeded(manifest: &BackupManifest, report: &VerifyReport) -> bool {
    !manifest.files.is_empty() && report.ok
}

// ---------- 保留策略 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetentionPolicy {
    /// 最多保留份数（0=不限）
    pub keep_count: usize,
    /// 最多保留天数（0=不限）
    pub keep_days: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupRecord {
    pub id: String,
    pub created_at: i64,
    pub verified: bool,
}

/// 选出应淘汰的备份 id。规则：按时间倒序，超出份数或超龄的淘汰；
/// 但最新一份已校验通过的备份永不淘汰（哪怕超龄），避免把最后
/// 一份可用备份删掉。未校验的备份不占「可用」名额优先淘汰。
pub fn retention_evict(
    records: &[BackupRecord],
    policy: &RetentionPolicy,
    now: i64,
) -> Vec<String> {
    let mut sorted: Vec<&BackupRecord> = records.iter().collect();
    sorted.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let newest_verified = sorted.iter().find(|r| r.verified).map(|r| r.id.clone());
    let mut evict = Vec::new();
    for (i, rec) in sorted.iter().enumerate() {
        if Some(&rec.id) == newest_verified.as_ref() {
            continue;
        }
        let over_count = policy.keep_count > 0 && i >= policy.keep_count;
        let over_age =
            policy.keep_days > 0 && now - rec.created_at > policy.keep_days * 86400;
        if over_count || over_age {
            evict.push(rec.id.clone());
        }
    }
    evict
}

// ---------- 恢复演练 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreDrillPlan {
    pub manifest_id: String,
    pub drill_target: String,
    pub steps: Vec<String>,
    pub warnings: Vec<String>,
}

fn normalize_target(t: &str) -> String {
    t.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// 恢复演练计划。硬校验：
/// - 演练目标不得等于生产目标（来源目标），防演练覆盖生产；
/// - manifest 必须已校验通过，未校验的备份不许拿来演练充数；
/// - 加密备份演练须提示密钥准备（不存密钥本身）。
pub fn restore_drill_plan(
    manifest: &BackupManifest,
    production_target: &str,
    drill_target: &str,
) -> Result<RestoreDrillPlan, String> {
    if drill_target.trim().is_empty() {
        return Err("演练目标不能为空".into());
    }
    let drill = normalize_target(drill_target);
    if drill == normalize_target(production_target)
        || drill == normalize_target(&manifest.source_target)
    {
        return Err(format!(
            "演练目标「{drill_target}」与生产目标相同，拒绝演练（防覆盖生产数据）"
        ));
    }
    if !manifest.verified {
        return Err("该备份清单尚未校验通过，不能作为恢复演练依据".into());
    }
    if manifest.files.is_empty() {
        return Err("备份清单为空，无可恢复内容".into());
    }
    let mut warnings = Vec::new();
    if !manifest.encrypted {
        warnings.push("该备份未加密，演练后请清理演练目标上的明文副本".into());
    }
    let mut steps = vec![
        format!("校验清单 {} 的 {} 个文件 sha256", manifest.id, manifest.files.len()),
        format!("将备份恢复到隔离演练目标「{drill_target}」"),
    ];
    if manifest.encrypted {
        steps.push(format!(
            "使用备份密钥解密（算法 {}，密钥不随清单存放）",
            manifest.encryption_algo.as_deref().unwrap_or("未注明")
        ));
    }
    steps.push("在演练目标上做完整性检查（表数/行数/抽样查询）".into());
    steps.push("记录演练耗时与结果，清理演练目标".into());
    Ok(RestoreDrillPlan {
        manifest_id: manifest.id.clone(),
        drill_target: drill_target.to_string(),
        steps,
        warnings,
    })
}

// ---------- 失败告警判定 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupHealth {
    pub consecutive_failures: usize,
    /// 距上次成功备份秒数（None=从未成功）
    pub secs_since_success: Option<i64>,
    pub alert: bool,
    pub reason: String,
}

/// runs 为 (时刻, 是否成功) 列表（任意顺序）。
/// 连续失败 >= threshold 或距上次成功超 max_age_secs 即告警；
/// 从未成功且已有失败记录同样告警。
pub fn backup_health(
    runs: &[(i64, bool)],
    now: i64,
    failure_threshold: usize,
    max_age_secs: i64,
) -> BackupHealth {
    let mut sorted: Vec<(i64, bool)> = runs.to_vec();
    sorted.sort_by(|a, b| b.0.cmp(&a.0));
    let consecutive_failures = sorted.iter().take_while(|(_, ok)| !ok).count();
    let secs_since_success = sorted
        .iter()
        .find(|(_, ok)| *ok)
        .map(|(t, _)| (now - t).max(0));
    let (alert, reason) = if consecutive_failures >= failure_threshold.max(1) {
        (
            true,
            format!("备份连续失败 {consecutive_failures} 次（阈值 {failure_threshold}）"),
        )
    } else if let Some(age) = secs_since_success {
        if max_age_secs > 0 && age > max_age_secs {
            (true, format!("距上次成功备份已 {age} 秒，超过上限 {max_age_secs} 秒"))
        } else {
            (false, "备份健康".into())
        }
    } else if sorted.is_empty() {
        (false, "尚无备份记录".into())
    } else {
        (true, "从未有过成功备份".into())
    };
    BackupHealth { consecutive_failures, secs_since_success, alert, reason }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn manifest_verify_gate() {
        assert!(build_manifest("m", 0, "db1", &[], false, None).is_err());
        assert!(build_manifest("m", 0, "db1",
            &[("a.sql".into(), b"x".to_vec())], true, None).is_err());
        let manifest = build_manifest("m1", 100, "db1",
            &[("a.sql".into(), b"hello".to_vec()), ("b.sql".into(), b"world".to_vec())],
            true, Some("aes-256-gcm".into())).unwrap();
        assert_eq!(manifest.total_bytes, 10);
        let mut actual = BTreeMap::new();
        actual.insert("a.sql".to_string(), b"hello".to_vec());
        actual.insert("b.sql".to_string(), b"worle".to_vec()); // 同大小改内容
        let report = verify_manifest_bytes(&manifest, &actual);
        assert!(!report.ok);
        assert_eq!(report.hash_mismatch, vec!["b.sql"]);
        assert!(!backup_succeeded(&manifest, &report), "校验不过不能判成功");
        actual.insert("b.sql".to_string(), b"world".to_vec());
        let report = verify_manifest_bytes(&manifest, &actual);
        assert!(report.ok && backup_succeeded(&manifest, &report));
        actual.remove("a.sql");
        assert_eq!(verify_manifest_bytes(&manifest, &actual).missing, vec!["a.sql"]);
    }

    #[test]
    fn retention_and_drill() {
        let now = 100 * 86400;
        let records = vec![
            BackupRecord { id: "new".into(), created_at: now - 40 * 86400, verified: true },
            BackupRecord { id: "mid".into(), created_at: now - 50 * 86400, verified: true },
            BackupRecord { id: "old".into(), created_at: now - 60 * 86400, verified: false },
        ];
        // 超龄 30 天：最新已校验的 new 保留，其余淘汰
        let evict = retention_evict(&records,
            &RetentionPolicy { keep_count: 0, keep_days: 30 }, now);
        assert_eq!(evict, vec!["mid", "old"]);
        let evict = retention_evict(&records,
            &RetentionPolicy { keep_count: 2, keep_days: 0 }, now);
        assert_eq!(evict, vec!["old"]);

        let mut manifest = build_manifest("m1", 0, "prod-db",
            &[("a.sql".into(), b"x".to_vec())], false, None).unwrap();
        assert!(restore_drill_plan(&manifest, "prod-db", "drill-db").is_err(),
            "未校验不许演练");
        manifest.verified = true;
        assert!(restore_drill_plan(&manifest, "prod-db", "prod-db").is_err(),
            "演练目标等于生产必须拒绝");
        assert!(restore_drill_plan(&manifest, "other", "PROD-DB").is_err(),
            "等于来源目标也拒绝（大小写不敏感）");
        let plan = restore_drill_plan(&manifest, "prod-db", "drill-db").unwrap();
        assert!(!plan.steps.is_empty());
        assert!(!plan.warnings.is_empty(), "未加密应警告");
    }

    #[test]
    fn streaming_verify_real_files_r08() {
        // 增量哈希与一次性一致（跨 64 字节块边界分片喂入）
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut h = Sha256::new();
        for chunk in data.chunks(63) { h.update(chunk); }
        assert_eq!(h.finalize_hex(), sha256_hex(&data));
        for len in [55usize, 56, 57, 63, 64, 65, 119, 120, 128] {
            let d = vec![b'x'; len];
            let mut h = Sha256::new();
            h.update(&d[..len / 2]); h.update(&d[len / 2..]);
            assert_eq!(h.finalize_hex(), sha256_hex(&d), "len={len}");
        }
        let dir = std::env::temp_dir().join(format!("lm-r08-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.sql"), &data).unwrap();
        let manifest = build_manifest("b1", 0, "prod",
            &[("a.sql".into(), data.clone())], false, None).unwrap();
        let v = verify_manifest_files(&manifest, &dir);
        assert_eq!(v.status, "verified");
        assert!(v.report.ok);
        assert_eq!(v.evidence[0].actual_size, Some(data.len() as u64));
        assert_eq!(v.evidence[0].actual_sha256.as_deref(),
            Some(manifest.files[0].sha256.as_str()));
        // 同大小篡改 -> hash_mismatch / failed，用户填什么都不算
        let mut bad = data.clone(); bad[10] ^= 1;
        std::fs::write(dir.join("a.sql"), &bad).unwrap();
        let v = verify_manifest_files(&manifest, &dir);
        assert_eq!(v.status, "failed");
        assert_eq!(v.report.hash_mismatch, vec!["a.sql"]);
        // 截断 -> size_mismatch
        std::fs::write(dir.join("a.sql"), &data[..100]).unwrap();
        assert_eq!(verify_manifest_files(&manifest, &dir).status, "failed");
        // 缺失 -> unknown，不是成功
        std::fs::remove_file(dir.join("a.sql")).unwrap();
        let v = verify_manifest_files(&manifest, &dir);
        assert_eq!(v.status, "unknown");
        assert_eq!(v.evidence[0].status, "missing");
        assert!(!v.report.ok);
        // 路径穿越拒绝
        let evil = build_manifest("b2", 0, "prod",
            &[("../outside.sql".into(), b"x".to_vec())], false, None).unwrap();
        let v = verify_manifest_files(&evil, &dir);
        assert_eq!(v.evidence[0].status, "invalid_path");
        assert_eq!(v.status, "failed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn health_alerts() {
        let runs = vec![(100, true), (200, false), (300, false), (400, false)];
        let h = backup_health(&runs, 500, 3, 0);
        assert!(h.alert && h.consecutive_failures == 3);
        let h = backup_health(&[(100, true)], 100 + 90000, 3, 86400);
        assert!(h.alert, "超龄告警");
        assert!(!backup_health(&[(100, true)], 200, 3, 86400).alert);
        assert!(backup_health(&[(100, false)], 200, 5, 0).alert, "从未成功");
        assert!(!backup_health(&[], 200, 3, 0).alert);
    }
}
