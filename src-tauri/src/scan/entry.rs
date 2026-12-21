use super::*;

// ---------------------------------------------------------------------------
// 合并与主入口
// ---------------------------------------------------------------------------

pub(crate) fn merge_into(map: &mut HashMap<String, LocalService>, order: &mut Vec<String>, svc: LocalService) {
    // Docker socket 与 Docker TCP 是同一服务的不同入口：已有 socket 时 TCP 结果并入备注
    let key = svc.merge_key();
    if let Some(existing) = map.get_mut(&key) {
        for s in &svc.sources {
            existing.add_source(s);
        }
        if existing.version.is_none() {
            existing.version = svc.version.clone();
        }
        if svc.status == "running" {
            existing.status = "running".into();
        }
        // 置信度取高：confirmed > probable > installed
        let rank = |c: &str| match c {
            "confirmed" => 2,
            "probable" => 1,
            _ => 0,
        };
        if rank(&svc.confidence) > rank(&existing.confidence) {
            existing.confidence = svc.confidence.clone();
            if svc.detail.is_some() {
                existing.detail = svc.detail.clone();
            }
            existing.display_name = svc.display_name.clone();
        }
        return;
    }
    order.push(key.clone());
    map.insert(key, svc);
}

/// 扫描进度回调：(阶段文案, 百分比 0-100)。
pub type ProgressFn = Box<dyn Fn(&str, u8) + Send + Sync>;

/// 执行全量本机扫描。只连 127.0.0.1，结果不外发。
pub async fn scan_local_services(progress: Option<&ProgressFn>) -> Vec<LocalService> {
    let report = |stage: &str, pct: u8| {
        if let Some(f) = progress {
            f(stage, pct);
        }
    };
    let mut map: HashMap<String, LocalService> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    // ③ 配置文件先行：拿到非默认端口追加进探测表
    report("读取配置文件", 5);
    let configs = scan_configs();
    let mut targets = probe_targets();
    for hit in &configs {
        if let Some(port) = hit.port {
            if !targets.iter().any(|(k, _, p)| *k == hit.kind && *p == port) {
                targets.push((hit.kind, hit.display, port));
            }
        }
    }

    // ① 端口探测（并发）
    report("探测本机端口", 15);
    let mut handles = Vec::new();
    for (kind, display, port) in targets {
        handles.push(tokio::spawn(probe_port(kind, display, port)));
    }
    for h in handles {
        if let Ok(Some(svc)) = h.await {
            merge_into(&mut map, &mut order, svc);
        }
    }

    // Docker socket
    report("检查 Docker 本地 socket", 55);
    for svc in probe_docker_sockets().await {
        merge_into(&mut map, &mut order, svc);
    }

    // ② 系统服务
    report("读取系统服务列表", 70);
    for (name, running) in system_services().await {
        if let Some((kind, display, port)) = match_service_keyword(&name) {
            // Docker 服务单元与 socket 结果合并（无端口键）
            let mut svc = LocalService::new(kind, display);
            svc.port = port;
            if kind == "docker" {
                svc.host = "/var/run/docker.sock".into();
                svc.port = None;
            }
            svc.status = if running { "running" } else { "installed" }.into();
            svc.confidence = if running { "probable" } else { "installed" }.into();
            svc.add_source("系统服务");
            svc.detail = Some(format!("系统服务 {name}{}", if running { "（运行中）" } else { "（未启动）" }));
            merge_into(&mut map, &mut order, svc);
        }
    }

    // ③ 进程
    report("匹配运行进程", 85);
    for name in process_names().await {
        if let Some((kind, display, port)) = match_service_keyword(&name) {
            // 进程名太泛的（ftp 子串）只在精确进程名时采信，避免误报
            let lower = name.to_ascii_lowercase();
            if kind == "ftp" && !["vsftpd", "proftpd", "pure-ftpd"].contains(&lower.as_str()) {
                continue;
            }
            if kind == "ssh" && lower != "sshd" {
                continue;
            }
            let mut svc = LocalService::new(kind, display);
            svc.port = port;
            if kind == "docker" {
                svc.host = "/var/run/docker.sock".into();
                svc.port = None;
            }
            svc.status = "running".into();
            svc.confidence = "probable".into();
            svc.add_source("进程");
            svc.detail = Some(format!("进程 {name} 正在运行"));
            merge_into(&mut map, &mut order, svc);
        }
    }

    // ③ 配置文件结果并入（装了未启动也列出）
    for hit in configs {
        let mut svc = LocalService::new(hit.kind, hit.display);
        svc.port = hit.port.or_else(|| {
            probe_targets()
                .iter()
                .find(|(k, _, _)| *k == hit.kind)
                .map(|(_, _, p)| *p)
        });
        svc.add_source("配置文件");
        svc.detail = Some(format!(
            "配置文件 {}{}",
            hit.path.display(),
            hit.port.map(|p| format!("，端口 {p}")).unwrap_or_default()
        ));
        merge_into(&mut map, &mut order, svc);
    }

    report("扫描完成", 100);
    let mut results: Vec<LocalService> = order.iter().filter_map(|k| map.remove(k)).collect();
    // 运行中在前、已确认在前，其余按名称
    results.sort_by(|a, b| {
        let rank = |s: &LocalService| {
            (
                if s.status == "running" { 0 } else { 1 },
                match s.confidence.as_str() {
                    "confirmed" => 0,
                    "probable" => 1,
                    _ => 2,
                },
            )
        };
        rank(a).cmp(&rank(b)).then(a.display_name.cmp(&b.display_name))
    });
    results
}

