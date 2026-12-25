//! 本机采集器（sysinfo）：CPU 每核/内存/磁盘/网络/进程/温度。
//! 持有 sysinfo 状态做差分（CPU%、磁盘/网络速率、进程磁盘速率），
//! 调用方按间隔反复 sample；首次构造时先刷新一次打底。

use std::collections::HashMap;
use std::time::Instant;

use sysinfo::{
    Components, CpuRefreshKind, Disks, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind,
    ProcessesToUpdate, RefreshKind, Signal, System, UpdateKind, Users,
};

use crate::model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleOptions {
    pub include_processes: bool,
    /// 进程条数上限，0 = 全部
    pub process_limit: usize,
    pub sort: ProcessSort,
}

impl Default for SampleOptions {
    fn default() -> Self {
        Self { include_processes: true, process_limit: 0, sort: ProcessSort::Cpu }
    }
}

pub struct LocalCollector {
    sys: System,
    disks: Disks,
    networks: Networks,
    components: Components,
    users: Users,
    last_sample_at: Instant,
    /// pid -> (累计读, 累计写)，算进程磁盘速率
    prev_proc_io: HashMap<u32, (u64, u64)>,
    /// P13 短 TTL 采样缓存：(采样时刻, 选项, 结果)。sampler 推送、
    /// 详情轮询、告警常驻、进程页会在同一瞬间多次 sample()，
    /// 原先每次都排队等 collector 锁 + 补睡到 200ms + 全量
    /// refresh。TTL 内同选项（或进程超集）直接复用克隆。
    cache: Option<(Instant, SampleOptions, LocalSample)>,
}

/// 采样缓存 TTL：与 sysinfo CPU 最小刷新间隔同量级，复用帧的
/// 差分口径不变（last_sample_at 不被缓存命中推进）。
const SAMPLE_CACHE_TTL: std::time::Duration = std::time::Duration::from_millis(200);

impl Default for LocalCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalCollector {
    pub fn new() -> Self {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything())
                .with_processes(ProcessRefreshKind::everything()),
        );
        sys.refresh_cpu_all();
        sys.refresh_memory();
        Self {
            sys,
            disks: Disks::new_with_refreshed_list(),
            networks: Networks::new_with_refreshed_list(),
            components: Components::new_with_refreshed_list(),
            users: Users::new_with_refreshed_list(),
            last_sample_at: Instant::now(),
            prev_proc_io: HashMap::new(),
            cache: None,
        }
    }

    pub fn sample(&mut self, opts: SampleOptions) -> LocalSample {
        if let Some((at, cached_opts, cached)) = &self.cache {
            if at.elapsed() < SAMPLE_CACHE_TTL {
                // 同选项直接复用；缓存带进程而请求不带、或缓存进程
                // 条数覆盖请求上限且排序一致时，截断克隆复用。
                let superset = cached_opts.sort == opts.sort
                    && (!opts.include_processes
                        || (cached_opts.include_processes
                            && (cached_opts.process_limit == 0
                                || (opts.process_limit > 0
                                    && cached_opts.process_limit >= opts.process_limit))));
                if *cached_opts == opts || superset {
                    let mut hit = cached.clone();
                    if !opts.include_processes {
                        hit.processes.clear();
                    } else if opts.process_limit > 0 {
                        hit.processes.truncate(opts.process_limit);
                    }
                    return hit;
                }
            }
        }
        // CPU% 需要两次刷新间隔 >= MINIMUM_CPU_UPDATE_INTERVAL（200ms）；
        // 调用间隔更短时补睡，避免读到 0% 假数据。
        let since = self.last_sample_at.elapsed();
        let min = sysinfo::MINIMUM_CPU_UPDATE_INTERVAL;
        if since < min {
            std::thread::sleep(min - since);
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_sample_at).as_secs_f64().max(0.001);
        self.last_sample_at = now;

        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        self.disks.refresh(true);
        self.networks.refresh(true);
        self.components.refresh(true);

        let cpu_cores: Vec<CpuCore> = self
            .sys
            .cpus()
            .iter()
            .map(|c| CpuCore {
                name: c.name().to_string(),
                usage_percent: c.cpu_usage() as f64,
                frequency_mhz: c.frequency(),
                brand: c.brand().to_string(),
            })
            .collect();

        let total_mem = self.sys.total_memory();
        let used_mem = self.sys.used_memory();
        let total_swap = self.sys.total_swap();
        let used_swap = self.sys.used_swap();
        let memory = MemoryInfo {
            total_bytes: total_mem,
            used_bytes: used_mem,
            available_bytes: self.sys.available_memory(),
            free_bytes: self.sys.free_memory(),
            used_percent: percent(used_mem, total_mem),
            swap_total_bytes: total_swap,
            swap_used_bytes: used_swap,
            swap_used_percent: percent(used_swap, total_swap),
        };

        let mut disk_read_rate = 0.0;
        let mut disk_write_rate = 0.0;
        // 磁盘去重（20）：同设备多挂载/APFS 同容器多卷只计一次总量，
        // 速率按设备名去重避免重复计
        let mut seen_disk: std::collections::HashSet<String> = std::collections::HashSet::new();
        let disks: Vec<DiskInfo> = self
            .disks
            .list()
            .iter()
            .filter(|d| {
                let key = format!("{}|{}|{}", d.name().to_string_lossy(),
                    d.total_space(), d.file_system().to_string_lossy());
                // APFS 多卷 total 相同且设备名前缀相同视为同容器
                seen_disk.insert(key)
            })
            .map(|d| {
                let usage = d.usage();
                // usage().read_bytes 是自上次 refresh 的增量
                let read_rate = usage.read_bytes as f64 / elapsed;
                let write_rate = usage.written_bytes as f64 / elapsed;
                disk_read_rate += read_rate;
                disk_write_rate += write_rate;
                let total = d.total_space();
                let available = d.available_space();
                DiskInfo {
                    name: d.name().to_string_lossy().into_owned(),
                    mount_point: d.mount_point().to_string_lossy().into_owned(),
                    file_system: d.file_system().to_string_lossy().into_owned(),
                    kind: format!("{:?}", d.kind()),
                    total_bytes: total,
                    available_bytes: available,
                    used_bytes: total.saturating_sub(available),
                    used_percent: percent(total.saturating_sub(available), total),
                    is_removable: d.is_removable(),
                    is_read_only: d.is_read_only(),
                    read_bytes_per_sec: read_rate,
                    write_bytes_per_sec: write_rate,
                    total_read_bytes: usage.total_read_bytes,
                    total_written_bytes: usage.total_written_bytes,
                }
            })
            .collect();

        let mut net_rx_rate = 0.0;
        let mut net_tx_rate = 0.0;
        let mut networks: Vec<NetInfo> = self
            .networks
            .list()
            .iter()
            .map(|(name, data)| {
                // received()/transmitted() 是自上次 refresh 的增量
                let rx = data.received() as f64 / elapsed;
                let tx = data.transmitted() as f64 / elapsed;
                if !is_loopback(name) {
                    net_rx_rate += rx;
                    net_tx_rate += tx;
                }
                NetInfo {
                    name: name.clone(),
                    mac_address: data.mac_address().to_string(),
                    mtu: data.mtu(),
                    ip_addresses: data
                        .ip_networks()
                        .iter()
                        .map(|n| n.addr.to_string())
                        .collect(),
                    rx_bytes_per_sec: rx,
                    tx_bytes_per_sec: tx,
                    total_rx_bytes: data.total_received(),
                    total_tx_bytes: data.total_transmitted(),
                    total_rx_packets: data.total_packets_received(),
                    total_tx_packets: data.total_packets_transmitted(),
                    total_rx_errors: data.total_errors_on_received(),
                    total_tx_errors: data.total_errors_on_transmitted(),
                }
            })
            .collect();
        networks.sort_by(|a, b| a.name.cmp(&b.name));

        let temperatures: Vec<TemperatureInfo> = self
            .components
            .list()
            .iter()
            .map(|c| TemperatureInfo {
                label: c.label().to_string(),
                celsius: c.temperature().map(|t| t as f64),
                max_celsius: c.max().map(|t| t as f64),
                critical_celsius: c.critical().map(|t| t as f64),
            })
            .collect();
        let temperature_support = if temperatures.iter().any(|t| t.celsius.is_some()) {
            Support::yes()
        } else if cfg!(target_os = "macos") {
            Support::no("macOS 温度需 SMC 私有接口，本机传感器不可读")
        } else if cfg!(target_os = "windows") {
            Support::no("Windows 温度需驱动/WMI 厂商接口，本机传感器不可读")
        } else {
            Support::no("本机无可读温度传感器（容器/虚拟机常见）")
        };

        let (process_count, processes) = if opts.include_processes {
            let list = self.collect_processes(elapsed, total_mem, opts);
            (list.0, list.1)
        } else {
            (self.sys.processes().len(), Vec::new())
        };

        let load = System::load_average();
        let sample = LocalSample {
            sampled_at_ms: now_ms(),
            host_name: System::host_name(),
            os_name: System::name(),
            os_version: System::os_version(),
            kernel_version: System::kernel_version(),
            cpu_arch: System::cpu_arch(),
            uptime_secs: System::uptime(),
            boot_time_secs: System::boot_time(),
            cpu_usage_percent: self.sys.global_cpu_usage() as f64,
            cpu_cores,
            physical_core_count: System::physical_core_count(),
            load_average: [load.one, load.five, load.fifteen],
            memory,
            disks,
            networks,
            disk_read_bytes_per_sec: disk_read_rate,
            disk_write_bytes_per_sec: disk_write_rate,
            net_rx_bytes_per_sec: net_rx_rate,
            net_tx_bytes_per_sec: net_tx_rate,
            temperatures,
            temperature_support,
            process_count,
            processes,
            gpu_percent: crate::platform::collect_gpu().gpus.first()
                .and_then(|g| g.usage_percent),
            gpu_sampled_at_ms: now_ms(),
        };
        self.cache = Some((Instant::now(), opts, sample.clone()));
        sample
    }

    fn collect_processes(
        &mut self,
        elapsed: f64,
        total_mem: u64,
        opts: SampleOptions,
    ) -> (usize, Vec<ProcessInfo>) {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_disk_usage()
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_user(UpdateKind::OnlyIfNotSet),
        );
        let count = self.sys.processes().len();
        let mut next_io: HashMap<u32, (u64, u64)> = HashMap::with_capacity(count);
        let mut list: Vec<ProcessInfo> = self
            .sys
            .processes()
            .values()
            .map(|p| {
                let pid = p.pid().as_u32();
                let io = p.disk_usage();
                next_io.insert(pid, (io.total_read_bytes, io.total_written_bytes));
                let (read_rate, write_rate) = match self.prev_proc_io.get(&pid) {
                    Some(&(pr, pw)) => (
                        io.total_read_bytes.saturating_sub(pr) as f64 / elapsed,
                        io.total_written_bytes.saturating_sub(pw) as f64 / elapsed,
                    ),
                    None => (0.0, 0.0),
                };
                ProcessInfo {
                    pid,
                    parent_pid: p.parent().map(|x| x.as_u32()),
                    name: p.name().to_string_lossy().into_owned(),
                    exe: p.exe().map(|x| x.to_string_lossy().into_owned()),
                    cmd: p.cmd().iter().map(|c| c.to_string_lossy().into_owned()).collect(),
                    user: p
                        .user_id()
                        .and_then(|uid| self.users.get_user_by_id(uid))
                        .map(|u| u.name().to_string()),
                    cpu_percent: p.cpu_usage() as f64,
                    memory_bytes: p.memory(),
                    virtual_memory_bytes: p.virtual_memory(),
                    memory_percent: percent(p.memory(), total_mem),
                    disk_read_bytes_per_sec: read_rate,
                    disk_write_bytes_per_sec: write_rate,
                    total_disk_read_bytes: io.total_read_bytes,
                    total_disk_written_bytes: io.total_written_bytes,
                    status: format!("{:?}", p.status()),
                    start_time_secs: p.start_time(),
                    run_time_secs: p.run_time(),
                }
            })
            .collect();
        self.prev_proc_io = next_io;
        sort_processes(&mut list, opts.sort);
        if opts.process_limit > 0 {
            list.truncate(opts.process_limit);
        }
        (count, list)
    }

    /// 结束进程：force=false 先 SIGTERM（平台支持时），true 直接 kill。
    /// 拦截 pid 0/1（Windows 另拦 4=System）与自身进程，防误杀。
    pub fn kill_process_verified(&mut self, pid: u32, force: bool,
        expected_start_secs: Option<u64>) -> Result<(), String> {
        self.cache = None;
        if let Some(expected) = expected_start_secs {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true,
                ProcessRefreshKind::nothing());
            match self.sys.process(Pid::from_u32(pid)) {
                Some(p) if p.start_time() != expected => {
                    return Err(format!("进程 {pid} 启动时间已变化（PID 可能被复用），拒绝结束"));
                }
                None => return Err(format!("进程 {pid} 不存在")),
                _ => {}
            }
        }
        self.kill_process(pid, force)
    }
    pub fn kill_process(&mut self, pid: u32, force: bool) -> Result<(), String> {
        if pid == 0 || pid == 1 || (cfg!(windows) && pid == 4) {
            return Err(format!("拒绝结束系统关键进程（pid={pid}）"));
        }
        if pid == std::process::id() {
            return Err("拒绝结束 LmDesk 自身进程".into());
        }
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
            true,
            ProcessRefreshKind::nothing(),
        );
        let Some(process) = self.sys.process(Pid::from_u32(pid)) else {
            return Err(format!("进程不存在或已退出（pid={pid}）"));
        };
        let ok = if force {
            process.kill()
        } else {
            match process.kill_with(Signal::Term) {
                Some(sent) => sent,
                // 平台不支持 SIGTERM（如 Windows）退回 kill
                None => process.kill(),
            }
        };
        if ok {
            Ok(())
        } else {
            Err(format!("结束进程失败（pid={pid}，可能权限不足）"))
        }
    }
}

fn is_loopback(name: &str) -> bool {
    name == "lo" || name.to_ascii_lowercase().contains("loopback")
}

pub fn sort_processes(list: &mut [ProcessInfo], sort: ProcessSort) {
    match sort {
        ProcessSort::Cpu => list.sort_by(|a, b| {
            b.cpu_percent.partial_cmp(&a.cpu_percent).unwrap_or(std::cmp::Ordering::Equal)
        }),
        ProcessSort::Memory => list.sort_by_key(|p| std::cmp::Reverse(p.memory_bytes)),
        ProcessSort::DiskRead => list.sort_by(|a, b| {
            b.disk_read_bytes_per_sec
                .partial_cmp(&a.disk_read_bytes_per_sec)
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        ProcessSort::DiskWrite => list.sort_by(|a, b| {
            b.disk_write_bytes_per_sec
                .partial_cmp(&a.disk_write_bytes_per_sec)
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        ProcessSort::Name => list.sort_by(|a, b| a.name.cmp(&b.name)),
        ProcessSort::Pid => list.sort_by_key(|p| p.pid),
    }
}

/// 扁平进程列表组装成树；父进程不在列表内（或自引用/成环）的作根。
pub fn build_process_tree(processes: &[ProcessInfo]) -> Vec<ProcessNode> {
    let ids: std::collections::HashSet<u32> = processes.iter().map(|p| p.pid).collect();
    let mut children: HashMap<u32, Vec<ProcessInfo>> = HashMap::new();
    let mut roots: Vec<ProcessInfo> = Vec::new();
    for p in processes {
        match p.parent_pid {
            Some(parent) if parent != p.pid && ids.contains(&parent) => {
                children.entry(parent).or_default().push(p.clone());
            }
            _ => roots.push(p.clone()),
        }
    }
    fn node(
        process: ProcessInfo,
        children: &mut HashMap<u32, Vec<ProcessInfo>>,
        depth: usize,
    ) -> ProcessNode {
        // 深度上限防异常成环导致栈溢出
        let kids = if depth >= 64 {
            Vec::new()
        } else {
            children
                .remove(&process.pid)
                .unwrap_or_default()
                .into_iter()
                .map(|c| node(c, children, depth + 1))
                .collect()
        };
        ProcessNode { process, children: kids }
    }
    roots.into_iter().map(|r| node(r, &mut children, 0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent: Option<u32>, cpu: f64) -> ProcessInfo {
        ProcessInfo { pid, parent_pid: parent, cpu_percent: cpu, ..Default::default() }
    }

    #[test]
    fn tree_roots_and_children() {
        let list = vec![
            proc(1, None, 0.0),
            proc(2, Some(1), 5.0),
            proc(3, Some(2), 9.0),
            proc(4, Some(999), 1.0), // 父不在列表 -> 根
            proc(5, Some(5), 1.0),   // 自引用 -> 根
        ];
        let tree = build_process_tree(&list);
        assert_eq!(tree.len(), 3);
        let root1 = tree.iter().find(|n| n.process.pid == 1).unwrap();
        assert_eq!(root1.children[0].process.pid, 2);
        assert_eq!(root1.children[0].children[0].process.pid, 3);
    }

    #[test]
    fn sort_by_cpu_and_memory() {
        let mut list = vec![
            ProcessInfo { pid: 1, cpu_percent: 1.0, memory_bytes: 300, ..Default::default() },
            ProcessInfo { pid: 2, cpu_percent: 9.0, memory_bytes: 100, ..Default::default() },
        ];
        sort_processes(&mut list, ProcessSort::Cpu);
        assert_eq!(list[0].pid, 2);
        sort_processes(&mut list, ProcessSort::Memory);
        assert_eq!(list[0].pid, 1);
    }

    #[test]
    fn live_sample_has_cores_memory_and_self_process() {
        let mut collector = LocalCollector::new();
        std::thread::sleep(std::time::Duration::from_millis(250));
        let sample = collector.sample(SampleOptions::default());
        assert!(!sample.cpu_cores.is_empty(), "应有每核数据");
        assert!(sample.memory.total_bytes > 0);
        assert!(sample.process_count > 0);
        assert!(
            sample.processes.iter().any(|p| p.pid == std::process::id()),
            "进程列表应包含测试进程自身"
        );
        // 轻采样不带进程列表
        let light = collector.sample(SampleOptions {
            include_processes: false,
            ..Default::default()
        });
        assert!(light.processes.is_empty());
        // 限条数
        let limited = collector.sample(SampleOptions {
            process_limit: 3,
            ..Default::default()
        });
        assert!(limited.processes.len() <= 3);
    }

    #[test]
    fn sample_cache_ttl_reuse_and_superset() {
        let mut collector = LocalCollector::new();
        let first = collector.sample(SampleOptions::default());
        // TTL 内同选项：同一帧（sampled_at 不变），不重复 refresh
        let again = collector.sample(SampleOptions::default());
        assert_eq!(again.sampled_at_ms, first.sampled_at_ms);
        assert_eq!(again.processes.len(), first.processes.len());
        // 超集复用：不带进程 / 限条数都从缓存帧派生
        let light = collector.sample(SampleOptions {
            include_processes: false, ..Default::default() });
        assert!(light.processes.is_empty());
        assert_eq!(light.sampled_at_ms, first.sampled_at_ms);
        let limited = collector.sample(SampleOptions {
            process_limit: 2, ..Default::default() });
        assert!(limited.processes.len() <= 2);
        assert_eq!(limited.sampled_at_ms, first.sampled_at_ms);
    }

    #[test]
    fn kill_guards() {
        let mut collector = LocalCollector::new();
        assert!(collector.kill_process(0, true).is_err());
        assert!(collector.kill_process(1, true).is_err());
        assert!(collector.kill_process(std::process::id(), true).is_err());
        assert!(collector.kill_process(4_000_000_000, true).is_err());
    }
}
