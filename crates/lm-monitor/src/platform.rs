//! 平台分支采集：连接列表、GPU、SMART、文件占用、能力矩阵。
//! 能做的做（外部命令/ sysfs），做不到返回明确不支持标注，绝不假装。

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::model::*;
use crate::parse::*;

/// 带超时跑外部命令：并发排空 stdout/stderr 防管道死锁（17），
/// stderr 纳入错误，输出上限 4MB。返回 (stdout, exit_code)。
pub fn run_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(String, Option<i32>), String> {
    use std::io::Read as _;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program} 无法执行：{e}"))?;
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let mut chunk = [0u8; 8192];
                loop {
                    match p.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if buf.len() < 4 * 1024 * 1024 {
                                buf.extend_from_slice(&chunk[..n.min(4 * 1024 * 1024 - buf.len())]);
                            }
                        }
                    }
                }
            }
            buf
        })
    };
    let out_thread = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let err_thread = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_thread.join(); let _ = err_thread.join();
                    return Err(format!("{program} 执行超时（{} 秒）", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("{program} 等待失败：{e}")),
        }
    };
    let stdout = String::from_utf8_lossy(&out_thread.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err_thread.join().unwrap_or_default()).into_owned();
    if !status.success() && stdout.trim().is_empty() && !stderr.trim().is_empty() {
        // 失败且只有 stderr：把摘要带回（调用方仍可按 Err 处理）
        return Err(format!("{program} 失败（退出码 {:?}）：{}",
            status.code(), stderr.trim().chars().take(300).collect::<String>()));
    }
    Ok((stdout, status.code()))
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

fn tool_exists(name: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| {
        dir.join(name).exists() || dir.join(format!("{name}.exe")).exists()
    })
}
/// 动态能力矩阵（18）：探测 smartctl/nvidia-smi 存在性，未装如实报不支持+指引。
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
                Support::yes(),
                Support::yes(),
                Support::yes(),
                Support::yes(),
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
    let smart = if tool_exists("smartctl") { smart } else {
        Support::no("未安装 smartctl（smartmontools），安装后刷新能力矩阵即可读 SMART")
    };
    let gpu = if gpu.supported || tool_exists("nvidia-smi") { gpu } else { gpu };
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
                return GpuReport { sampled_at_ms: now_ms(), support: Support::yes(), gpus };
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let gpus = collect_amdgpu_sysfs();
        if !gpus.is_empty() {
            return GpuReport { sampled_at_ms: now_ms(), support: Support::yes(), gpus };
        }
    }
    #[cfg(target_os = "windows")]
    {
        let gpus = collect_gpu_windows_pdh();
        if !gpus.is_empty() {
            return GpuReport { sampled_at_ms: now_ms(), support: Support::yes(), gpus };
        }
    }
    let reason = if cfg!(target_os = "macos") {
        "未检测到 NVIDIA GPU；macOS 无公开 GPU 占用接口（IOReport 私有），Apple Silicon/AMD 集成显卡占用不可读"
    } else if cfg!(target_os = "windows") {
        "未检测到 GPU 性能计数器（PDH GPU Engine 无实例，驱动可能未暴露）"
    } else {
        "未检测到 NVIDIA/AMD GPU，或驱动未暴露指标（nvidia-smi 不可用、amdgpu sysfs 无 gpu_busy_percent）"
    };
    GpuReport { sampled_at_ms: now_ms(), support: Support::no(reason), gpus: Vec::new() }
}

/// Windows GPU（21）：PDH GPU Engine 计数器（AMD/Intel/NVIDIA 通用）。
#[cfg(target_os = "windows")]
fn collect_gpu_windows_pdh() -> Vec<GpuInfo> {
    let script = "(Get-Counter '\\GPU Engine(*)\\Utilization Percentage' -ErrorAction SilentlyContinue).CounterSamples | Measure-Object CookedValue -Sum | Select-Object -ExpandProperty Sum";
    match run_timeout("powershell", &["-NoProfile", "-Command", script], Duration::from_secs(10)) {
        Ok((out, _)) => {
            let v: f64 = out.trim().parse().unwrap_or(-1.0);
            if v >= 0.0 {
                vec![GpuInfo { name: "GPU (PDH)".into(), vendor: "Windows".into(),
                    usage_percent: Some(v.min(100.0)), memory_used_bytes: None,
                    memory_total_bytes: None, temperature_celsius: None,
                    power_watts: None, source: "pdh-gpu-engine".into() }]
            } else { Vec::new() }
        }
        Err(_) => Vec::new(),
    }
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
pub fn collect_smart() -> SmartReport { collect_smart_inner(false) }
pub fn collect_smart_refresh() -> SmartReport { collect_smart_inner(true) }
fn collect_smart_inner(force: bool) -> SmartReport {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(Instant, SmartReport)>> = Mutex::new(None);
    static FAILURES: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
    if !force {
        if let Ok(cache) = CACHE.lock() {
            if let Some((at, report)) = &*cache {
                if at.elapsed() < Duration::from_secs(60) { return report.clone(); }
            }
        }
        // 失败退避（18）：连续失败指数退避，上限 10 分钟，手动刷新可绕过
        if let Ok(guard) = FAILURES.lock() {
            if let Some((fails, last)) = *guard {
            if fails > 0 {
                let backoff = Duration::from_secs((30u64 << fails.min(5)).min(600));
                if last.elapsed() < backoff {
                    if let Ok(cache) = CACHE.lock() {
                        if let Some((_, report)) = &*cache { return report.clone(); }
                    }
                    return SmartReport { sampled_at_ms: now_ms(),
                        support: Support::no(format!(
                            "SMART 采集连续失败 {fails} 次，退避中（{} 秒后重试或手动刷新）",
                            backoff.as_secs())),
                        devices: Vec::new() };
                }
            }
            }
        }
    }
    let report = collect_smart_uncached();
    if report.support.supported {
        if let Ok(mut f) = FAILURES.lock() { *f = None; }
    } else if let Ok(mut f) = FAILURES.lock() {
        *f = Some((f.map(|(n, _)| n + 1).unwrap_or(1), Instant::now()));
    }
    if let Ok(mut cache) = CACHE.lock() { *cache = Some((Instant::now(), report.clone())); }
    report
}
fn collect_smart_uncached() -> SmartReport {
    let scan = match run_timeout("smartctl", &["--scan", "-j"], Duration::from_secs(10)) {
        Ok((out, _)) => out,
        Err(_) => return SmartReport { sampled_at_ms: now_ms(),
            support: Support::no("未找到 smartctl（请安装 smartmontools）；SMART 健康不可读"),
            devices: Vec::new() },
    };
    let devices = parse_smartctl_scan(&scan);
    if devices.is_empty() {
        return SmartReport { sampled_at_ms: now_ms(),
            support: Support::no("smartctl 未扫到磁盘（虚拟机/容器/权限不足时常见；Linux 多需 root 或 CAP_SYS_RAWIO）"),
            devices: Vec::new() };
    }
    // 并行采集限并发 4（18），单盘超时 8 秒不拖垮整轮
    let devices: Vec<_> = devices.into_iter().take(16).collect();
    let mut infos = Vec::new();
    for chunk in devices.chunks(4) {
        let handles: Vec<_> = chunk.iter().map(|(device, ty)| {
            let device = device.clone(); let ty = ty.clone();
            std::thread::spawn(move || {
                let mut args: Vec<String> = vec!["-H".into(), "-A".into(), "-i".into(), "-j".into()];
                if let Some(t) = &ty { args.push("-d".into()); args.push(t.clone()); }
                args.push(device.clone());
                let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                run_timeout("smartctl", &refs, Duration::from_secs(8)).ok()
                    .and_then(|(out, _)| parse_smartctl_json(&device, &out))
            })
        }).collect();
        for h in handles { if let Ok(Some(info)) = h.join() { infos.push(info); } }
    }
    if infos.is_empty() {
        return SmartReport { sampled_at_ms: now_ms(),
            support: Support::no("smartctl 扫到磁盘但读取失败（多为权限不足，Linux 需 root）"),
            devices: Vec::new() };
    }
    SmartReport { sampled_at_ms: now_ms(), support: Support::yes(), devices: infos }
}

/// 文件占用：Unix lsof -F；Windows Restart Manager。
pub fn collect_file_holders(path: &str) -> FileHolderReport {
    if !std::path::Path::new(path).exists() {
        return FileHolderReport {
            support: Support::no(format!("路径不存在：{path}")),
            path: path.to_string(), holders: Vec::new(),
        };
    }
    #[cfg(windows)]
    {
        let escaped = path.replace('\'', "''");
        let script = format!(r#"
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class Rm {{
 [DllImport("rstrtmgr.dll", CharSet=CharSet.Unicode)] public static extern int RmStartSession(out uint h, int f, string k);
 [DllImport("rstrtmgr.dll", CharSet=CharSet.Unicode)] public static extern int RmRegisterResources(uint h, uint n, string[] f, uint a, IntPtr apps, uint s, string[] svcs);
 [DllImport("rstrtmgr.dll")] public static extern int RmGetList(uint h, out uint needed, ref uint count, IntPtr info, ref uint reason);
 [DllImport("rstrtmgr.dll")] public static extern int RmEndSession(uint h);
 [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct Info {{
   public int pid; public System.Runtime.InteropServices.ComTypes.FILETIME start;
   [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string app;
   [MarshalAs(UnmanagedType.ByValTStr, SizeConst=64)] public string svc;
   public int type; public uint status; public uint session;
   [MarshalAs(UnmanagedType.Bool)] public bool restartable; }}
}}
"@
$h=0; [Rm]::RmStartSession([ref]$h,0,[Guid]::NewGuid().ToString())|Out-Null
[Rm]::RmRegisterResources($h,1,@('{escaped}'),0,[IntPtr]::Zero,0,$null)|Out-Null
$needed=0; $count=0; $reason=0
[Rm]::RmGetList($h,[ref]$needed,[ref]$count,[IntPtr]::Zero,[ref]$reason)|Out-Null
if($count -gt 0){{ $size=[Runtime.InteropServices.Marshal]::SizeOf([type][Rm+Info])
 $buf=[Runtime.InteropServices.Marshal]::AllocHGlobal($size*$count)
 [Rm]::RmGetList($h,[ref]$needed,[ref]$count,$buf,[ref]$reason)|Out-Null
 for($i=0;$i -lt $count;$i++){{ $info=[Runtime.InteropServices.Marshal]::PtrToStructure([IntPtr]($buf.ToInt64()+$size*$i),[type][Rm+Info])
  Write-Output "$($info.pid)`t$($info.app)" }}
 [Runtime.InteropServices.Marshal]::FreeHGlobal($buf) }}
[Rm]::RmEndSession($h)|Out-Null"#);
        match run_timeout("powershell", &["-NoProfile", "-Command", &script], Duration::from_secs(15)) {
            Ok((out, _)) => {
                let holders = out.lines().filter_map(|line| {
                    let (pid, name) = line.split_once('\t')?;
                    Some(FileHolder { pid: pid.trim().parse().ok()?,
                        process_name: name.trim().to_string(), user: None,
                        fd: None, access: None })
                }).collect();
                FileHolderReport { support: Support::yes(), path: path.to_string(), holders }
            }
            Err(e) => FileHolderReport {
                support: Support::no(format!("Restart Manager 查询失败：{e}")),
                path: path.to_string(), holders: Vec::new() },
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
/// Windows SetPriorityClass（经 PowerShell PriorityClass）。
pub fn set_process_priority(pid: u32, nice: i32) -> Result<(), String> {
    if !(-20..=19).contains(&nice) {
        return Err(format!("nice 值须在 -20..19 之间，收到 {nice}"));
    }
    #[cfg(windows)]
    {
        // nice -> PriorityClass 映射（21）
        let class = match nice {
            -20..=-15 => "RealTime", -14..=-10 => "High", -9..=-5 => "AboveNormal",
            -4..=4 => "Normal", 5..=14 => "BelowNormal", _ => "Idle",
        };
        let script = format!("(Get-Process -Id {pid} -ErrorAction Stop).PriorityClass='{class}'");
        let (_, code) = run_timeout("powershell",
            &["-NoProfile", "-Command", &script], Duration::from_secs(10))?;
        if code == Some(0) { Ok(()) } else { Err("设置进程优先级失败（可能需管理员权限）".into()) }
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
        assert!(!holders.support.supported, "不存在路径应明确报错（18）");
        assert!(holders.support.reason.unwrap().contains("不存在"));
    }
}
