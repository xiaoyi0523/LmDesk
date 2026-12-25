//! Worker 到期判定纯逻辑：按已发布定义的 schedule 语义算最近一次
//! 应执行的 occurrence slot（毫秒），与 GUI 调度器共用
//! [`crate::Schedule::next_run`] 口径（daily/weekly 按 hour/minute
//! 墙钟对齐、once 只认 run_at、cron 按表达式、interval 按锚点网格）。
//!
//! 旧实现只看 interval_secs 做 epoch 对齐，daily 任务会在发布时刻
//! 的时分天天跑、once 任务会天天重跑；本模块是修复后的唯一口径。
use serde_json::Value;

use crate::worker_unattended::{definition_actions, definition_interval_secs,
    is_secretless_action, slot_start_ms};

/// 定义是否启用。GUI 发布时写入顶层 `enabled`；旧发布文件缺失
/// 按启用处理（与发布当时口径一致），显式 false 才停跑。
pub fn definition_enabled(definition: &Value) -> bool {
    definition.get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

/// 定义里 Worker 暂不能执行的需凭证动作（非 C 档无密钥子集）。
/// B 档授权只把凭证子集加密保管，执行引擎未接入前这些动作
/// 一律 skipped 并明说，不假装执行。
pub fn credential_actions(definition: &Value) -> Vec<String> {
    definition_actions(definition).into_iter()
        .filter(|a| !is_secretless_action(a)).collect()
}

fn sched_of<'a>(definition: &'a Value) -> Option<&'a Value> {
    definition.get("schedule").filter(|s| s.is_object())
}
fn kind_of(definition: &Value) -> String {
    definition.get("kind").and_then(Value::as_str)
        .or_else(|| sched_of(definition)
            .and_then(|s| s.get("kind")).and_then(Value::as_str))
        .unwrap_or("interval").to_string()
}
fn sched_i64(definition: &Value, key: &str) -> i64 {
    sched_of(definition).and_then(|s| s.get(key))
        .and_then(Value::as_i64).unwrap_or(0)
}

/// 用定义重建 Schedule（只填 next_run 需要的字段），复用 GUI
/// 调度器的墙钟/时区/DST 口径，不在 Worker 里另写一套日历。
fn schedule_from_definition(definition: &Value) -> Option<crate::Schedule> {
    let sched = sched_of(definition);
    let get = |k: &str| sched.and_then(|s| s.get(k)).cloned()
        .unwrap_or(Value::Null);
    // 缺失/类型不对的字段给类型正确的默认值，null 会让
    // Schedule 反序列化整单失败、到期判定静默失效。
    let get_num = |k: &str| get(k).as_i64()
        .map(|v| serde_json::json!(v)).unwrap_or_else(|| serde_json::json!(0));
    let get_str = |k: &str| get(k).as_str()
        .map(|v| serde_json::json!(v)).unwrap_or_else(|| serde_json::json!(""));
    let interval_secs = definition_interval_secs(definition).unwrap_or(300);
    let interval_minutes = get("interval_minutes").as_u64()
        .filter(|&m| m > 0)
        .unwrap_or_else(|| (interval_secs.div_ceil(60)).max(1));
    let tz_offset = get("tz_offset_minutes").as_i64()
        .map(|v| v as i32)
        .unwrap_or_else(crate::task_center::system_tz_offset_minutes);
    serde_json::from_value(serde_json::json!({
        "id": definition.get("task_id").cloned()
            .unwrap_or_else(|| serde_json::json!("")),
        "kind": kind_of(definition),
        "interval_minutes": interval_minutes,
        "hour": get_num("hour"), "minute": get_num("minute"),
        "weekday": get_num("weekday"),
        "tz_offset_minutes": tz_offset,
        "tz_name": get_str("tz_name"),
        "enabled": true,
        "anchor_at": get_num("anchor_at"),
        "cron_expr": get_str("cron_expr"),
        "run_at": get_num("run_at"),
        "payload": { "action": "remind" },
    })).ok()
}

/// 最近一次应执行的 occurrence slot（毫秒）；未到点返回 None。
/// 调用方再与已记录的最大 slot 比较：slot 更新才到期，同一 slot
/// 已 claim/已记录绝不重跑（崩溃后也不重跑）。
///
/// W03：daily/weekly/cron/锚点 interval 全部反向/算术求最近时隙，
/// 不再从回望窗口起点正向枚举（10 秒 cron 旧实现截断在约 25 天
/// 前、每分钟任务每轮约 4.6 万次 next_run）。正常时隙误差为 0。
pub fn occurrence_slot_ms(definition: &Value, now_ms: i64) -> Option<i64> {
    let kind = kind_of(definition);
    let now = now_ms.div_euclid(1000);
    match kind.as_str() {
        "once" => {
            let run_at = sched_i64(definition, "run_at");
            if run_at > 0 && now >= run_at { Some(run_at * 1000) } else { None }
        }
        "cron" => cron_prev_slot(definition, now).map(|t| t * 1000),
        "daily" | "weekly" => {
            daily_weekly_prev_slot(definition, &kind, now).map(|t| t * 1000)
        }
        _ => {
            // interval（及未知 kind 的兜底）
            let interval = definition_interval_secs(definition).unwrap_or(300);
            let anchor = sched_i64(definition, "anchor_at");
            if anchor > 0 {
                let step = interval_step_secs(definition, interval);
                if now < anchor {
                    return None;
                }
                let k = (now - anchor) / step;
                return Some((anchor + k * step) * 1000);
            }
            Some(slot_start_ms(now_ms, interval))
        }
    }
}

fn interval_step_secs(definition: &Value, fallback_secs: u64) -> i64 {
    let minutes = sched_of(definition)
        .and_then(|s| s.get("interval_minutes")).and_then(Value::as_u64)
        .filter(|&m| m > 0);
    match minutes {
        Some(m) => (m as i64).saturating_mul(60).max(1),
        None => (fallback_secs as i64).max(1),
    }
}

fn tz_offset_secs(definition: &Value) -> i64 {
    sched_of(definition).and_then(|s| s.get("tz_offset_minutes"))
        .and_then(Value::as_i64)
        .unwrap_or_else(|| i64::from(
            crate::task_center::system_tz_offset_minutes())) * 60
}
fn tz_name_of(definition: &Value) -> String {
    sched_of(definition).and_then(|s| s.get("tz_name"))
        .and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// cron 最近时隙（Unix 秒，<= now）。
fn cron_prev_slot(definition: &Value, now: i64) -> Option<i64> {
    let expr = sched_of(definition)
        .and_then(|s| s.get("cron_expr")).and_then(Value::as_str)?;
    let cron = crate::schedule_logic::parse_cron(expr).ok()?;
    if let Ok(tz) = tz_name_of(definition).parse::<chrono_tz::Tz>() {
        use chrono::{LocalResult, TimeZone};
        let mut cursor = now;
        for _ in 0..8 {
            let local = tz.timestamp_opt(cursor, 0).single()?;
            let naive_at = local.naive_local().and_utc().timestamp();
            let naive_prev = crate::schedule_logic::cron_prev_naive(
                &cron, naive_at)?;
            let naive = chrono::NaiveDateTime::from_timestamp_opt(
                naive_prev, 0)?;
            let cand = match tz.from_local_datetime(&naive) {
                LocalResult::Single(dt) => Some(dt.timestamp()),
                // DST 回拨重复墙钟：取不晚于 now 的较晚一次
                LocalResult::Ambiguous(first, second) => {
                    if second.timestamp() <= now {
                        Some(second.timestamp())
                    } else if first.timestamp() <= now {
                        Some(first.timestamp())
                    } else {
                        None
                    }
                }
                // DST 春跳不存在的墙钟：该时隙不发生，继续往前找
                LocalResult::None => None,
            };
            match cand {
                Some(t) if t <= now => return Some(t),
                _ => {
                    // 退到该墙钟之前再找（naive_prev 对应 UTC 近似）
                    cursor = naive_prev - 1;
                }
            }
        }
        return None;
    }
    let off = tz_offset_secs(definition);
    let naive_prev = crate::schedule_logic::cron_prev_naive(&cron, now + off)?;
    Some(naive_prev - off)
}

/// daily/weekly 最近时隙（Unix 秒，<= now），墙钟对齐含 DST。
fn daily_weekly_prev_slot(definition: &Value, kind: &str, now: i64)
    -> Option<i64>
{
    let hour = sched_i64(definition, "hour");
    let minute = sched_i64(definition, "minute");
    let weekday = sched_i64(definition, "weekday");
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute)
        || !(0..=6).contains(&weekday)
    {
        return None;
    }
    if let Ok(tz) = tz_name_of(definition).parse::<chrono_tz::Tz>() {
        use chrono::{Datelike, LocalResult, TimeZone};
        let start = tz.timestamp_opt(now, 0).single()?;
        for sub in 0..9i64 {
            let date = start.date_naive() - chrono::Duration::days(sub);
            if kind == "weekly"
                && i64::from(date.weekday().num_days_from_sunday()) != weekday
            {
                continue;
            }
            let naive = date.and_hms_opt(hour as u32, minute as u32, 0)?;
            let cand = match tz.from_local_datetime(&naive) {
                LocalResult::Single(dt) => Some(dt.timestamp()),
                LocalResult::Ambiguous(first, second) => {
                    if second.timestamp() <= now {
                        Some(second.timestamp())
                    } else {
                        Some(first.timestamp())
                    }
                }
                LocalResult::None => {
                    // DST 春跳：顺延到跳变后首个有效时刻（同 next_run）
                    let mut found = None;
                    for m in 1..=180 {
                        let n2 = naive + chrono::Duration::minutes(m);
                        if let LocalResult::Single(dt) =
                            tz.from_local_datetime(&n2)
                        {
                            found = Some(dt.timestamp());
                            break;
                        }
                    }
                    found
                }
            };
            if let Some(t) = cand {
                if t <= now {
                    return Some(t);
                }
            }
        }
        return None;
    }
    let off = tz_offset_secs(definition);
    let local = now + off;
    let day_start = local.div_euclid(86_400) * 86_400;
    let tod = hour * 3600 + minute * 60;
    for sub in 0..8i64 {
        let cand = day_start - sub * 86_400 + tod;
        if cand > local {
            continue;
        }
        if kind == "weekly" {
            let days = cand.div_euclid(86_400);
            if (days + 4).rem_euclid(7) != weekday {
                continue;
            }
        }
        return Some(cand - off);
    }
    None
}

/// 严格晚于 after_ms 的下一次 occurrence（毫秒），供持久化
/// next_due（W03）：正常 tick 只看 next_due，不重算历史。
pub fn next_occurrence_ms(definition: &Value, after_ms: i64)
    -> Option<i64>
{
    let kind = kind_of(definition);
    let after = after_ms.div_euclid(1000);
    match kind.as_str() {
        "once" => {
            let run_at = sched_i64(definition, "run_at");
            if run_at > after { Some(run_at * 1000) } else { None }
        }
        _ => {
            let schedule = schedule_from_definition(definition)?;
            schedule.next_run(after).map(|t| t * 1000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ts(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
        // UTC 时间戳（Howard Hinnant days-from-civil）
        let y_adj = if mo <= 2 { y - 1 } else { y };
        let era = y_adj.div_euclid(400);
        let yoe = y_adj - era * 400;
        let mp = (mo + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        (era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + mi * 60
    }
    fn daily_def(hour: u32, minute: u32) -> Value {
        json!({"kind": "daily", "enabled": true, "interval_secs": 86400,
            "schedule": {"kind": "daily", "hour": hour, "minute": minute,
                "weekday": 0, "tz_offset_minutes": 480, "tz_name": ""},
            "steps": [{"action": "url", "config": {}}]})
    }

    #[test]
    fn daily_aligns_to_wall_clock() {
        // 东八区 2026-12-25 15:00（UTC 07:00），daily 09:30
        let now_ms = ts(2026, 12, 25, 7, 0) * 1000;
        let slot = occurrence_slot_ms(&daily_def(9, 30), now_ms).unwrap();
        // slot 应为当天东八区 09:30 = UTC 01:30，不是发布时刻对齐
        assert_eq!(slot, ts(2026, 12, 25, 1, 30) * 1000);
        // 当天 09:00 东八区（UTC 01:00）还没到 09:30，slot 是昨天 09:30
        let early = ts(2026, 12, 25, 1, 0) * 1000;
        assert_eq!(occurrence_slot_ms(&daily_def(9, 30), early),
            Some(ts(2026, 12, 24, 1, 30) * 1000));
    }

    #[test]
    fn weekly_aligns_weekday_and_time() {
        // 2026-12-25 是周五；weekly 周五(5) 09:30 东八区
        let mut def = daily_def(9, 30);
        def["kind"] = json!("weekly");
        def["schedule"]["kind"] = json!("weekly");
        def["schedule"]["weekday"] = json!(5);
        let now_ms = ts(2026, 12, 25, 7, 0) * 1000;
        assert_eq!(occurrence_slot_ms(&def, now_ms),
            Some(ts(2026, 12, 25, 1, 30) * 1000));
        // 周四同一时刻看，slot 是上周五
        let thu = ts(2026, 12, 24, 7, 0) * 1000;
        assert_eq!(occurrence_slot_ms(&def, thu),
            Some(ts(2026, 12, 18, 1, 30) * 1000));
    }

    #[test]
    fn once_only_at_run_at() {
        let run_at = ts(2026, 12, 25, 7, 0);
        let def = json!({"kind": "once", "enabled": true,
            "schedule": {"kind": "once", "run_at": run_at,
                "tz_offset_minutes": 480},
            "steps": [{"action": "notify", "config": {}}]});
        assert_eq!(occurrence_slot_ms(&def, (run_at - 60) * 1000), None);
        assert_eq!(occurrence_slot_ms(&def, run_at * 1000),
            Some(run_at * 1000));
        // 一周后 slot 仍是同一个 run_at，已记录后不再到期
        assert_eq!(occurrence_slot_ms(&def, (run_at + 7 * 86_400) * 1000),
            Some(run_at * 1000));
        let no_run_at = json!({"kind": "once",
            "schedule": {"kind": "once", "run_at": 0}});
        assert_eq!(occurrence_slot_ms(&no_run_at, run_at * 1000), None);
    }

    #[test]
    fn interval_anchor_grid_and_epoch_fallback() {
        let anchor = ts(2026, 12, 25, 0, 7);
        let def = json!({"kind": "interval", "interval_secs": 3600,
            "schedule": {"kind": "interval", "interval_minutes": 60,
                "anchor_at": anchor, "tz_offset_minutes": 480}});
        let now_ms = ts(2026, 12, 25, 5, 30) * 1000;
        assert_eq!(occurrence_slot_ms(&def, now_ms),
            Some(ts(2026, 12, 25, 5, 7) * 1000));
        let plain = json!({"kind": "interval", "interval_secs": 300});
        assert_eq!(occurrence_slot_ms(&plain, 305_000), Some(300_000));
    }

    #[test]
    fn enabled_and_credential_actions() {
        assert!(definition_enabled(&json!({})));
        assert!(definition_enabled(&json!({"enabled": true})));
        assert!(!definition_enabled(&json!({"enabled": false})));
        let mixed = json!({"steps": [
            {"action": "url", "config": {}},
            {"action": "sql", "config": {}},
            {"action": "ssh_command", "config": {}}]});
        assert_eq!(credential_actions(&mixed),
            vec!["sql".to_string(), "ssh_command".to_string()]);
    }

    #[test]
    fn cron_high_frequency_slot_is_current() {
        // W03 复现：10 秒 cron 首次运行 slot 不再偏移约 25 天
        let def = json!({"kind": "cron", "enabled": true,
            "schedule": {"kind": "cron", "cron_expr": "*/10 * * * * *",
                "tz_offset_minutes": 480, "tz_name": ""},
            "steps": [{"action": "notify", "config": {}}]});
        // 东八区 2026-12-25 15:00:37 = UTC 07:00:37
        let now_ms = (ts(2026, 12, 25, 7, 0) + 37) * 1000;
        assert_eq!(occurrence_slot_ms(&def, now_ms),
            Some((ts(2026, 12, 25, 7, 0) + 30) * 1000));
        assert_eq!(next_occurrence_ms(&def, now_ms),
            Some((ts(2026, 12, 25, 7, 0) + 40) * 1000));
        // 每分钟 cron
        let def = json!({"kind": "cron", "enabled": true,
            "schedule": {"kind": "cron", "cron_expr": "* * * * *",
                "tz_offset_minutes": 480, "tz_name": ""}});
        assert_eq!(occurrence_slot_ms(&def, now_ms),
            Some(ts(2026, 12, 25, 7, 0) * 1000));
        // 稀疏月度 cron：每月 1 日 03:00 东八区
        let def = json!({"kind": "cron", "enabled": true,
            "schedule": {"kind": "cron", "cron_expr": "0 3 1 * *",
                "tz_offset_minutes": 480, "tz_name": ""}});
        assert_eq!(occurrence_slot_ms(&def, now_ms),
            Some(ts(2026, 11, 30, 19, 0) * 1000));
    }

    #[test]
    fn daily_dst_fallback_prev() {
        // America/New_York 2026-11-01 DST 回拨，01:30 出现两次；
        // 第二次 01:30 EST = UTC 06:30，之后看 slot 应为第二次
        let def = json!({"kind": "daily", "enabled": true,
            "schedule": {"kind": "daily", "hour": 1, "minute": 30,
                "weekday": 0, "tz_offset_minutes": -240,
                "tz_name": "America/New_York"}});
        let after_second = ts(2026, 11, 1, 7, 0) * 1000;
        assert_eq!(occurrence_slot_ms(&def, after_second),
            Some(ts(2026, 11, 1, 6, 30) * 1000));
        // 两次之间（UTC 06:00，第二次还没到）slot 为第一次 05:30 UTC
        let between = ts(2026, 11, 1, 6, 0) * 1000;
        assert_eq!(occurrence_slot_ms(&def, between),
            Some(ts(2026, 11, 1, 5, 30) * 1000));
    }
}
