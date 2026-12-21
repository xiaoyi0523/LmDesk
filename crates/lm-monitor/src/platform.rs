//! 平台分支采集：连接列表、GPU、SMART、文件占用、能力矩阵。
//! 能做的做（外部命令/ sysfs），做不到返回明确不支持标注，绝不假装。

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::model::*;
use crate::parse::*;

/// 带超时跑外部命令，返回 (stdout, exit_code)。命令不存在返回 Err。
pub fn run_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(String, Option<i32>), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program} 无法执行：{e}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{program} 执行超时（{} 秒）", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("{program} 等待失败：{e}")),
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("{program} 读取输出失败：{e}"))?;
    Ok((
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.code(),
    ))
}

pub fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// 静态能力矩阵（不实际探测硬件；GPU/SMART 的运行时可用性以
/// collect_gpu/collect_smart 的 support 为准）。
pub fn capabilities() -> MonitorCapabilities {
    let (temperature, gpu, smart, file_holders, priority, tray_title, tray_tooltip) =
        if cfg!(target_os = "macos") {
            (
                Support::no("macOS 温度需 SMC 私有接口，sysinfo 只能拿到部分传感器；拿不到时温度卡显示「—」"),
                Support::no("macOS 无公开 GPU 占用接口（IOReport 私有），仅 NVIDIA 外接卡经 nvidia-smi 可读"),
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::yes(),
            )
        } else if cfg!(target_os = "windows") {
            (
                Support::no("Windows 温度需驱动/WMI 厂商接口，sysinfo 只能拿到部分传感器；拿不到时温度卡显示「—」"),
                Support::no("Windows 仅 NVIDIA 卡经 nvidia-smi 可读；AMD/Intel 需 PDH/D3DKMT，未实现"),
                Support::yes(),
                Support::no("Windows 文件占用需 Restart Manager API，未实现"),
                Support::no("Windows 进程优先级需 SetPriorityClass，未实现"),
                Support::no("Windows 托盘不支持标题文字，读数只进悬停提示"),
                Support::yes(),
            )
        } else if cfg!(target_os = "linux") {
            (
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::no("Linux 托盘悬停提示依赖宿主（ksni），可能不显示；读数同时进标题"),
            )
        } else {
            let no = || Support::no("当前平台未适配");
            (no(), no(), no(), no(), no(), no(), no())
        };
    MonitorCapabilities {
        platform: platform_name().into(),
        cpu_per_core: Support::yes(),
        temperature,
        gpu,
        smart,
        connections: Support::yes(),
        file_holders,
        process_kill: Support::yes(),
        process_priority: priority,
        tray_title,
        tray_tooltip,
    }
}

/// 本机连接列表：Linux ss（回退 netstat）、macOS lsof、Windows netstat。
/// 无权限时连接本身可列、所属进程可能缺失（pid 为 None），不报错。
pub fn collect_connections() -> ConnectionReport {
    let timeout = Duration::from_secs(10);
    #[cfg(target_os = "linux")]
    {
        if let Ok((out, _)) = run_timeout("ss", &["-tunap"], timeout) {
            let conns = parse_ss(&out);
            if !conns.is_empty() {
                return ConnectionReport {
                    support: Support::yes(),
                    connections: conns,
                    source_command: "ss -tunap".into(),
                };
            }
        }
        if let Ok((out, _)) = run_timeout("netstat", &["-tunap"], timeout) {
            return ConnectionReport {
                support: Support::yes(),
                connections: parse_netstat(&out),
                source_command: "netstat -tunap".into(),
            };
        }
        ConnectionReport {
            support: Support::no("ss 与 netstat 均不可用（请安装 iproute2 或 net-tools）"),
            connections: Vec::new(),
            source_command: String::new(),
        }
    }
    #[cfg(target_os = "macos")]
    {
        match run_timeout("lsof", &["-nP", "-iTCP", "-iUDP"], timeout) {
            Ok((out, _)) => ConnectionReport {
                support: Support::yes(),
                connections: parse_lsof_connections(&out),
                source_command: "lsof -nP -iTCP -iUDP".into(),
            },
            Err(e) => ConnectionReport {
                support: Support::no(format!("lsof 不可用：{e}")),
                connections: Vec::new(),
                source_command: String::new(),
            },
        }
    }
    #[cfg(target_os = "windows")]
    {
        match run_timeout("netstat", &["-ano"], timeout) {
            Ok((out, _)) => ConnectionReport {
                support: Support::yes(),
                connections: parse_netstat(&out),
                source_command: "netstat -ano".into(),
            },
            Err(e) => ConnectionReport {
                support: Support::no(format!("netstat 不可用：{e}")),
                connections: Vec::new(),
                source_command: String::new(),
            },
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = timeout;
        ConnectionReport {
            support: Support::no("当前平台未适配连接列表"),
            connections: Vec::new(),
            source_command: String::new(),
        }
    }
}

pub const NVIDIA_SMI_ARGS: [&str; 3] = [
    "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw",
    "--format=csv,noheader,nounits",
    "--id=0,1,2,3",
];

/// GPU：优先 nvidia-smi（全平台，NVIDIA 卡）；Linux 再扫 amdgpu sysfs；
/// 其余明确标注不支持原因。
pub fn collect_gpu() -> GpuReport {
    // --id 限定会让无卡时报错；先不限定查全部
    if let Ok((out, code)) = run_timeout(
        "nvidia-smi",
        &NVIDIA_SMI_ARGS[..2],
        Duration::from_secs(8),
    ) {
        if code == Some(0) {
            let gpus = parse_nvidia_smi(&out);
            if !gpus.is_empty() {
                return GpuReport { support: Support::yes(), gpus };
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let gpus = collect_amdgpu_sysfs();
        if !gpus.is_empty() {
            return GpuReport { support: Support::yes(), gpus };
        }
    }
    let reason = if cfg!(target_os = "macos") {
        "未检测到 NVIDIA GPU；macOS 无公开 GPU 占用接口（IOReport 私有），Apple Silicon/AMD 集成显卡占用不可读"
    } else if cfg!(target_os = "windows") {
        "未检测到 NVIDIA GPU（或驱动未装 nvidia-smi）；AMD/Intel 需 PDH/D3DKMT，未实现"
    } else {
        "未检测到 NVIDIA/AMD GPU，或驱动未暴露指标（nvidia-smi 不可用、amdgpu sysfs 无 gpu_busy_percent）"
    };
    GpuReport { support: Support::no(reason), gpus: Vec::new() }
}

/// Linux amdgpu sysfs：/sys/class/drm/card*/device/{gpu_busy_percent,
/// mem_info_vram_used,mem_info_vram_total}，温度走 hwmon temp1_input。
#[cfg(target_os = "linux")]
fn collect_amdgpu_sysfs() -> Vec<GpuInfo> {
    let mut gpus = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return gpus;
    };
    let read_u64 = |p: &std::path::Path| -> Option<u64> {
        std::fs::read_to_string(p).ok()?.trim().parse().ok()
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let dev = entry.path().join("device");
        let Some(busy) = read_u64(&dev.join("gpu_busy_percent")) else {
            continue;
        };
        let mut temp = None;
        if let Ok(hwmons) = std::fs::read_dir(dev.join("hwmon")) {
            for hw in hwmons.flatten() {
                if let Some(milli) = read_u64(&hw.path().join("temp1_input")) {
                    temp = Some(milli as f64 / 1000.0);
                    break;
                }
            }
        }
        gpus.push(GpuInfo {
            name: format!("AMD GPU ({name})"),
            vendor: "AMD".into(),
            usage_percent: Some(busy as f64),
            memory_used_bytes: read_u64(&dev.join("mem_info_vram_used")),
            memory_total_bytes: read_u64(&dev.join("mem_info_vram_total")),
            temperature_celsius: temp,
            power_watts: None,
            source: "amdgpu-sysfs".into(),
        });
    }
    gpus
}

/// SMART：smartctl --scan 枚举 + 逐盘 -H -A -i -j。smartctl 缺失或
/// 扫不到盘（权限/虚拟磁盘）时明确标注。逐盘上限 16 块防拖慢。
pub fn collect_smart() -> SmartReport {
    let scan = match run_timeout("smartctl", &["--scan", "-j"], Duration::from_secs(10)) {
        Ok((out, _)) => out,
        Err(_) => {
            return SmartReport {
                support: Support::no(
                    "未找到 smartctl（请安装 smartmontools）；SMART 健康不可读",
                ),
                devices: Vec::new(),
            };
        }
    };
    let devices = parse_smartctl_scan(&scan);
    if devices.is_empty() {
        return SmartReport {
            support: Support::no(
                "smartctl 未扫到磁盘（虚拟机/容器/权限不足时常见；Linux 多需 root 或 CAP_SYS_RAWIO）",
            ),
            devices: Vec::new(),
        };
    }
    let mut infos = Vec::new();
    for (device, ty) in devices.into_iter().take(16) {
        let mut args: Vec<&str> = vec!["-H", "-A", "-i", "-j"];
        if let Some(t) = ty.as_deref() {
            args.push("-d");
            args.push(t);
        }
        args.push(&device);
        // smartctl 退出码是位掩码（有警告也非 0），只要 JSON 能解析就用
        if let Ok((out, _)) = run_timeout("smartctl", &args, Duration::from_secs(15)) {
            if let Some(info) = parse_smartctl_json(&device, &out) {
                infos.push(info);
            }
        }
    }
    if infos.is_empty() {
        return SmartReport {
            support: Support::no("smartctl 扫到磁盘但读取失败（多为权限不足，Linux 需 root）"),
            devices: Vec::new(),
        };
    }
    SmartReport { support: Support::yes(), devices: infos }
}

/// 文件占用：Unix lsof -F；Windows 明确不支持（Restart Manager 未实现）。
pub fn collect_file_holders(path: &str) -> FileHolderReport {
    #[cfg(windows)]
    {
        FileHolderReport {
            support: Support::no("Windows 文件占用需 Restart Manager API，未实现"),
            path: path.to_string(),
            holders: Vec::new(),
        }
    }
    #[cfg(not(windows))]
    {
        match run_timeout(
            "lsof",
            &["-F", "pcnafu", "--", path],
            Duration::from_secs(10),
        ) {
            // lsof 无占用时退出码 1 且无输出，属正常空结果
            Ok((out, _)) => FileHolderReport {
                support: Support::yes(),
                path: path.to_string(),
                holders: parse_lsof_holders(&out),
            },
            Err(e) => FileHolderReport {
                support: Support::no(format!("lsof 不可用：{e}")),
                path: path.to_string(),
                holders: Vec::new(),
            },
        }
    }
}

/// 进程优先级：Unix renice（nice -20..19，越小越高；提权需 root），
/// Windows 明确不支持。
pub fn set_process_priority(pid: u32, nice: i32) -> Result<(), String> {
    if !(-20..=19).contains(&nice) {
        return Err(format!("nice 值须在 -20..19 之间，收到 {nice}"));
    }
    #[cfg(windows)]
    {
        let _ = pid;
        Err("Windows 进程优先级需 SetPriorityClass，未实现".into())
    }
    #[cfg(not(windows))]
    {
        let (out, code) = run_timeout(
            "renice",
            &["-n", &nice.to_string(), "-p", &pid.to_string()],
            Duration::from_secs(5),
        )?;
        if code == Some(0) {
            Ok(())
        } else {
            Err(format!("renice 失败（提权需 root）：{}", out.trim()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_matrix_is_explicit() {
        let caps = capabilities();
        assert_eq!(caps.platform, platform_name());
        assert!(caps.cpu_per_core.supported);
        // 不支持项必须带原因
        for s in [
            &caps.temperature,
            &caps.gpu,
            &caps.file_holders,
            &caps.process_priority,
            &caps.tray_title,
        ] {
            if !s.supported {
                assert!(s.reason.as_deref().is_some_and(|r| !r.is_empty()));
            }
        }
    }

    #[test]
    fn run_timeout_missing_program_and_priority_range() {
        assert!(run_timeout("lmdesk-no-such-program-xyz", &[], Duration::from_secs(1)).is_err());
        let (out, code) = run_timeout("echo", &["hi"], Duration::from_secs(5)).unwrap();
        assert_eq!(out.trim(), "hi");
        assert_eq!(code, Some(0));
        assert!(set_process_priority(1, 99).is_err());
    }

    #[test]
    fn gpu_and_smart_and_holders_never_panic() {
        // 无 GPU/smartctl 的 CI 环境应返回明确不支持，而不是空数据装支持
        let gpu = collect_gpu();
        assert!(gpu.support.supported == !gpu.gpus.is_empty() || !gpu.support.supported);
        if !gpu.support.supported {
            assert!(gpu.support.reason.is_some());
        }
        let smart = collect_smart();
        if !smart.support.supported {
            assert!(smart.support.reason.is_some());
            assert!(smart.devices.is_empty());
        }
        let holders = collect_file_holders("/nonexistent/lmdesk-monitor-test");
        #[cfg(not(windows))]
        assert!(holders.support.supported);
        #[cfg(windows)]
        assert!(!holders.support.supported);
    }
}
