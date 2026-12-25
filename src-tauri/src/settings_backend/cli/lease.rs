//! CLI claim lease 注册表（审计 C04）。
//!
//! 旧实现只记 holder_pid，CLI 单次进程退出后认领永不释放。改为 lease 制：
//! 每条认领含随机 lease_id 与 expires_at（默认 30 分钟），任何访问先回收
//! 过期条目。注册表层不看 claim 功能开关——关闭认领功能后 release 仍可
//! 执行（开关拦截在 system.rs 请求层，且不应拦 release）。

use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;

/// lease 默认有效期（秒）。
pub const CLAIM_LEASE_TTL_SECS: i64 = 30 * 60;

/// 一条认领租约。holder_pid 仅作展示/旧接口兼容，不再是所有权依据。
#[derive(Clone, Serialize)]
pub struct ClaimLease {
    pub asset_id: String,
    pub lease_id: String,
    pub holder_label: String,
    pub holder_pid: u64,
    pub since: i64,
    pub expires_at: i64,
}

/// 旧接口的认领信息（claim_acquire / claim_holder 返回），字段只增不减。
#[derive(Clone, Serialize)]
pub struct ClaimInfo {
    pub asset_id: String,
    pub holder_pid: u64,
    pub since: i64,
    pub lease_id: String,
    pub holder_label: String,
    pub expires_at: i64,
}

impl From<&ClaimLease> for ClaimInfo {
    fn from(l: &ClaimLease) -> Self {
        Self {
            asset_id: l.asset_id.clone(),
            holder_pid: l.holder_pid,
            since: l.since,
            lease_id: l.lease_id.clone(),
            holder_label: l.holder_label.clone(),
            expires_at: l.expires_at,
        }
    }
}

static LEASES: Mutex<Option<HashMap<String, ClaimLease>>> = Mutex::new(None);

fn now_secs() -> i64 {
    chrono::Local::now().timestamp()
}

fn random_lease_id() -> String {
    use rand::RngCore;
    let mut buf = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// 在锁内执行 f；执行前先回收过期条目（任何访问都触发回收）。
fn with_leases_at<T>(now: i64, f: impl FnOnce(&mut HashMap<String, ClaimLease>) -> T) -> T {
    let mut guard = LEASES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    map.retain(|_, l| l.expires_at > now);
    f(map)
}

fn occupied_error(l: &ClaimLease) -> String {
    let until = chrono::DateTime::from_timestamp(l.expires_at, 0)
        .map(|t| t.format("%H:%M:%S").to_string())
        .unwrap_or_default();
    format!(
        "该连接已被 {} 认领（租约至 {}），请先 release 或等租约过期",
        if l.holder_label.is_empty() {
            "其他 CLI 会话".to_string()
        } else {
            l.holder_label.clone()
        },
        until
    )
}

pub(crate) fn claim_lease_at(
    asset_id: &str,
    holder_label: &str,
    holder_pid: u64,
    ttl_secs: i64,
    now: i64,
) -> Result<ClaimLease, String> {
    with_leases_at(now, |map| {
        if let Some(existing) = map.get(asset_id) {
            // 同一持有者（pid 相同且非 0）重复认领：续租并返回原租约，幂等。
            if holder_pid != 0 && existing.holder_pid == holder_pid {
                let mut renewed = existing.clone();
                renewed.expires_at = now + ttl_secs.max(1);
                map.insert(asset_id.to_string(), renewed.clone());
                return Ok(renewed);
            }
            return Err(occupied_error(existing));
        }
        let lease = ClaimLease {
            asset_id: asset_id.to_string(),
            lease_id: random_lease_id(),
            holder_label: holder_label.to_string(),
            holder_pid,
            since: now,
            expires_at: now + ttl_secs.max(1),
        };
        map.insert(asset_id.to_string(), lease.clone());
        Ok(lease)
    })
}

/// 认领连接，成功返回 lease_id（随机 32 hex）；已被占用返回占用错误。
/// label 为持有者展示名（如 "cli pid=1234"），不参与所有权校验。
pub fn claim_lease(asset_id: &str, holder_label: &str) -> Result<String, String> {
    claim_lease_with_ttl(asset_id, holder_label, CLAIM_LEASE_TTL_SECS)
}

/// 同 claim_lease，可指定租期（秒，至少 1）。
pub fn claim_lease_with_ttl(
    asset_id: &str,
    holder_label: &str,
    ttl_secs: i64,
) -> Result<String, String> {
    claim_lease_at(asset_id, holder_label, 0, ttl_secs, now_secs()).map(|l| l.lease_id)
}

/// 校验 lease_id 是否为该连接当前有效租约（过期条目先回收再判）。
pub fn validate_lease(asset_id: &str, lease_id: &str) -> bool {
    if lease_id.is_empty() {
        return false;
    }
    with_leases_at(now_secs(), |map| {
        map.get(asset_id).map(|l| l.lease_id == lease_id).unwrap_or(false)
    })
}

/// 释放认领：force=true 无条件释放（GUI 强制回收）；否则必须 lease_id
/// 与当前租约一致。返回是否真的释放了一条。claim 功能关闭时也可调用。
pub fn release_lease(asset_id: &str, lease_id: Option<&str>, force: bool) -> bool {
    with_leases_at(now_secs(), |map| {
        let ok = match map.get(asset_id) {
            Some(l) => force || lease_id.map(|id| id == l.lease_id).unwrap_or(false),
            None => false,
        };
        if ok {
            map.remove(asset_id);
        }
        ok
    })
}

/// 回收全部过期租约，返回回收条数。
pub fn reap_expired() -> usize {
    let now = now_secs();
    let mut guard = LEASES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    let before = map.len();
    map.retain(|_, l| l.expires_at > now);
    before - map.len()
}

/// 当前全部有效租约（过期先回收），按 asset_id 排序。
pub fn list_claims() -> Vec<ClaimLease> {
    with_leases_at(now_secs(), |map| {
        let mut v: Vec<ClaimLease> = map.values().cloned().collect();
        v.sort_by(|a, b| a.asset_id.cmp(&b.asset_id));
        v
    })
}

/* ---------- 旧接口兼容（system.rs 现行调用，签名不变） ---------- */

/// 认领会话：已被他人认领返回冲突错误。内部走 lease（默认 30 分钟），
/// 同 pid 重复认领续租。返回的 ClaimInfo 带 lease_id，调用方可据此
/// validate_lease / release_lease 精确校验所有权。
pub fn claim_acquire(asset_id: &str, holder_pid: u64) -> Result<ClaimInfo, String> {
    let label = if holder_pid == 0 {
        "cli".to_string()
    } else {
        format!("cli pid={holder_pid}")
    };
    claim_lease_at(asset_id, &label, holder_pid, CLAIM_LEASE_TTL_SECS, now_secs())
        .map(|l| ClaimInfo::from(&l))
}

/// holder_pid=0 为强制释放（GUI 横幅/旧 release 路径）；非 0 须 pid 一致。
/// 新代码优先用 release_lease 按 lease_id 精确释放。
pub fn claim_release(asset_id: &str, holder_pid: u64) -> bool {
    with_leases_at(now_secs(), |map| {
        let ok = match map.get(asset_id) {
            Some(l) => holder_pid == 0 || l.holder_pid == holder_pid,
            None => false,
        };
        if ok {
            map.remove(asset_id);
        }
        ok
    })
}

/// 当前认领者（过期自动回收后为 None）。
pub fn claim_holder(asset_id: &str) -> Option<ClaimInfo> {
    with_leases_at(now_secs(), |map| map.get(asset_id).map(ClaimInfo::from))
}
