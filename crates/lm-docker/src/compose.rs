use super::*;

// ---------- Compose（docker compose CLI 子进程） ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComposeAction {
    Up,
    Down,
    Ps,
    Logs,
    Restart,
    Stop,
    Pull,
    Build,
    Start,
    /// 配置校验（docker compose config -q + 服务清单）。
    Config,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeParams {
    /// compose 文件路径（docker-compose.yml 等）；目录则自动找其中的 compose 文件。
    pub compose_file: String,
    #[serde(default)]
    pub project_name: Option<String>,
    /// up 时是否 -d（默认 true）。
    #[serde(default = "default_true")]
    pub detach: bool,
    /// down 时是否 -v 删卷（默认 false）。
    #[serde(default)]
    pub remove_volumes: bool,
    #[serde(default)]
    pub services: Vec<String>,
    /// 额外 compose 文件（多文件合并，顺序在主文件之后）。
    #[serde(default)]
    pub extra_files: Vec<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub env_file: Option<String>,
    /// 项目目录（--project-directory）。
    #[serde(default)]
    pub project_directory: Option<String>,
    /// up 构建策略：auto（默认）/always(--build)/never(--no-build)。
    #[serde(default)]
    pub build_policy: String,
    /// 拉取策略：auto/always(--pull always)/missing/never（up/pull 生效）。
    #[serde(default)]
    pub pull_policy: String,
    /// up 时移除孤儿容器 --remove-orphans。
    #[serde(default)]
    pub remove_orphans: bool,
    /// down 删镜像："" / local / all（--rmi）。
    #[serde(default)]
    pub remove_images: String,
    /// down 同时删匿名卷之外的命名卷已由 remove_volumes 控制；此处删网络默认行为不变。
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// logs 行数（默认 200，0=全部）。
    #[serde(default)]
    pub log_tail: Option<u32>,
    #[serde(default)]
    pub log_follow: bool,
    #[serde(default)]
    pub log_since: String,
    /// 目标 Docker 上下文名（docker --context）或主机（-H，如 ssh://user@host、tcp://...）。
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub docker_host: Option<String>,
    /// 额外环境变量（传给 compose 子进程，如 COMPOSE_* / 代理）。
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    /// 取消 up 时回滚本次新建资源（默认 true）。
    #[serde(default = "default_true")]
    pub rollback_on_cancel: bool,
}

impl Default for ComposeParams {
    fn default() -> Self {
        Self {
            compose_file: String::new(), project_name: None, detach: true,
            remove_volumes: false, services: Vec::new(), extra_files: Vec::new(),
            profiles: Vec::new(), env_file: None, project_directory: None,
            build_policy: String::new(), pull_policy: String::new(),
            remove_orphans: false, remove_images: String::new(), timeout_secs: None,
            log_tail: None, log_follow: false, log_since: String::new(),
            context: None, docker_host: None, env: Default::default(),
            rollback_on_cancel: true,
        }
    }
}

pub(crate) fn default_true() -> bool {
    true
}

/// 解析 compose 文件路径：文件直接用；目录依次找 docker-compose.yml/yaml、compose.yml/yaml。
pub fn resolve_compose_file(path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if p.is_file() {
        return Ok(p.to_path_buf());
    }
    if p.is_dir() {
        for name in ["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"] {
            let candidate = p.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        return Err(DockerError::InvalidParams(format!(
            "目录 {path} 下没有 compose 文件"
        )));
    }
    Err(DockerError::InvalidParams(format!(
        "compose 路径不存在: {path}"
    )))
}

/// 读取 Compose 文件内容。`path` 为目录时先按 [`resolve_compose_file`] 定位其中文件；
/// 为文件时直接读；不存在/不可读真实 Err。
pub fn read_compose_file(path: &str) -> Result<String> {
    if path.trim().is_empty() {
        return Err(DockerError::InvalidParams("compose 路径不能为空".into()));
    }
    let file = if Path::new(path).is_dir() {
        resolve_compose_file(path)?
    } else {
        PathBuf::from(path)
    };
    Ok(std::fs::read_to_string(&file)?)
}

/// 写入 Compose 文件（覆盖已有内容）。校验：路径不能为空、不能是目录、
/// 父目录必须已存在（不自动建目录，避免拼错路径时悄悄落到别处）。
pub fn write_compose_file(path: &str, content: &str) -> Result<()> {
    if path.trim().is_empty() {
        return Err(DockerError::InvalidParams("compose 路径不能为空".into()));
    }
    let file = Path::new(path);
    if file.is_dir() {
        return Err(DockerError::InvalidParams(format!(
            "compose 路径是目录，不能直接写入: {path}"
        )));
    }
    if let Some(parent) = file.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(DockerError::InvalidParams(format!(
                "compose 父目录不存在: {}",
                parent.display()
            )));
        }
    }
    std::fs::write(file, content)?;
    Ok(())
}

fn check_token(value: &str, what: &str) -> Result<()> {
    if value.trim().is_empty() || value.starts_with('-') || value.contains(char::is_whitespace) {
        return Err(DockerError::InvalidParams(format!("{what} 无效: {value}")));
    }
    Ok(())
}

/// 构建 docker compose 命令参数（不含程序名 "docker"）。纯函数，便于单测。
pub fn compose_args(params: &ComposeParams, action: ComposeAction) -> Result<Vec<String>> {
    let file = resolve_compose_file(&params.compose_file)?;
    let mut args: Vec<String> = Vec::new();
    if let Some(ctx) = &params.context {
        check_token(ctx, "context")?;
        args.push("--context".into());
        args.push(ctx.clone());
    }
    if let Some(host) = &params.docker_host {
        check_token(host, "docker_host")?;
        args.push("-H".into());
        args.push(host.clone());
    }
    args.push("compose".into());
    args.push("-f".into());
    args.push(file.to_string_lossy().into_owned());
    for extra in &params.extra_files {
        let extra_file = resolve_compose_file(extra)?;
        args.push("-f".into());
        args.push(extra_file.to_string_lossy().into_owned());
    }
    if let Some(name) = &params.project_name {
        check_token(name, "project_name")?;
        args.push("-p".into());
        args.push(name.clone());
    }
    if let Some(dir) = &params.project_directory {
        if dir.trim().is_empty() {
            return Err(DockerError::InvalidParams("project_directory 不能为空".into()));
        }
        args.push("--project-directory".into());
        args.push(dir.clone());
    }
    if let Some(env_file) = &params.env_file {
        if !Path::new(env_file).is_file() {
            return Err(DockerError::InvalidParams(format!("env 文件不存在: {env_file}")));
        }
        args.push("--env-file".into());
        args.push(env_file.clone());
    }
    for profile in &params.profiles {
        check_token(profile, "profile")?;
        args.push("--profile".into());
        args.push(profile.clone());
    }
    match action {
        ComposeAction::Up => {
            args.push("up".into());
            if params.detach {
                args.push("-d".into());
            }
            match params.build_policy.as_str() {
                "" | "auto" => {}
                "always" => args.push("--build".into()),
                "never" => args.push("--no-build".into()),
                other => return Err(DockerError::InvalidParams(format!("未知 build_policy: {other}"))),
            }
            match params.pull_policy.as_str() {
                "" | "auto" => {}
                "always" | "missing" | "never" => {
                    args.push("--pull".into());
                    args.push(params.pull_policy.clone());
                }
                other => return Err(DockerError::InvalidParams(format!("未知 pull_policy: {other}"))),
            }
            if params.remove_orphans {
                args.push("--remove-orphans".into());
            }
            if let Some(t) = params.timeout_secs {
                args.push("--timeout".into());
                args.push(t.to_string());
            }
        }
        ComposeAction::Down => {
            args.push("down".into());
            if params.remove_volumes {
                args.push("-v".into());
            }
            match params.remove_images.as_str() {
                "" => {}
                "local" | "all" => {
                    args.push("--rmi".into());
                    args.push(params.remove_images.clone());
                }
                other => return Err(DockerError::InvalidParams(format!("未知 remove_images: {other}"))),
            }
            if params.remove_orphans {
                args.push("--remove-orphans".into());
            }
            if let Some(t) = params.timeout_secs {
                args.push("--timeout".into());
                args.push(t.to_string());
            }
        }
        ComposeAction::Ps => {
            args.push("ps".into());
            args.push("-a".into());
        }
        ComposeAction::Logs => {
            args.push("logs".into());
            args.push("--no-color".into());
            if params.log_follow {
                args.push("-f".into());
            }
            args.push("--tail".into());
            args.push(match params.log_tail {
                Some(0) => "all".into(),
                Some(n) => n.to_string(),
                None => "200".into(),
            });
            if !params.log_since.trim().is_empty() {
                args.push("--since".into());
                args.push(params.log_since.clone());
            }
            args.push("--timestamps".into());
        }
        ComposeAction::Restart => {
            args.push("restart".into());
            if let Some(t) = params.timeout_secs {
                args.push("--timeout".into());
                args.push(t.to_string());
            }
        }
        ComposeAction::Stop => {
            args.push("stop".into());
            if let Some(t) = params.timeout_secs {
                args.push("--timeout".into());
                args.push(t.to_string());
            }
        }
        ComposeAction::Start => args.push("start".into()),
        ComposeAction::Pull => {
            args.push("pull".into());
            match params.pull_policy.as_str() {
                "" | "auto" | "always" => {}
                "missing" | "never" => {
                    args.push("--policy".into());
                    args.push(params.pull_policy.clone());
                }
                other => return Err(DockerError::InvalidParams(format!("未知 pull_policy: {other}"))),
            }
        }
        ComposeAction::Build => {
            args.push("build".into());
            match params.pull_policy.as_str() {
                "" | "auto" | "never" => {}
                "always" | "missing" => args.push("--pull".into()),
                other => return Err(DockerError::InvalidParams(format!("未知 pull_policy: {other}"))),
            }
        }
        ComposeAction::Config => {
            args.push("config".into());
            args.push("--services".into());
        }
    }
    if action != ComposeAction::Config {
        for s in &params.services {
            check_token(s, "service")?;
            args.push(s.clone());
        }
    }
    Ok(args)
}

/// 项目名推导：显式 project_name 优先，否则 compose 文件所在目录名规范化。
pub fn compose_project_name(params: &ComposeParams) -> String {
    if let Some(name) = &params.project_name {
        if !name.trim().is_empty() {
            return name.trim().to_string();
        }
    }
    let file = resolve_compose_file(&params.compose_file)
        .unwrap_or_else(|_| PathBuf::from(&params.compose_file));
    let dir = file.parent().and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "compose".into());
    dir.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

/// 真实执行 `docker compose ...` 子进程。docker 不存在/非零退出都真实 Err。
pub async fn run_compose(params: &ComposeParams, action: ComposeAction) -> Result<ComposeOutput> {
    run_compose_cancellable(params, action, None).await
}

pub type ComposeLineCallback = std::sync::Arc<dyn Fn(String, String) + Send + Sync>;

/// 项目现有资源快照（取消回滚只删本次新建的）。
#[derive(Default)]
struct ProjectSnapshot {
    containers: std::collections::HashSet<String>,
    networks: std::collections::HashSet<String>,
    volumes: std::collections::HashSet<String>,
}

fn docker_global_args(params: &ComposeParams) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(ctx) = &params.context {
        args.push("--context".into());
        args.push(ctx.clone());
    }
    if let Some(host) = &params.docker_host {
        args.push("-H".into());
        args.push(host.clone());
    }
    args
}

async fn docker_cli(params: &ComposeParams, args: &[&str]) -> Option<String> {
    let mut cmd = tokio::process::Command::new("docker");
    cmd.args(docker_global_args(params)).args(args)
        .envs(params.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    match tokio::time::timeout(std::time::Duration::from_secs(30), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        _ => None,
    }
}

async fn project_snapshot(params: &ComposeParams) -> ProjectSnapshot {
    let project = compose_project_name(params);
    let label = format!("label=com.docker.compose.project={project}");
    let list = |kind: &'static str| {
        let label = label.clone();
        async move {
            docker_cli(params, &[kind, "ls", "-q", "--filter", &label]).await
                .map(|out| out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
                .unwrap_or_default()
        }
    };
    // 容器含已停止：ps -aq
    let containers = docker_cli(params, &["ps", "-aq", "--filter", &label]).await
        .map(|out| out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default();
    ProjectSnapshot {
        containers,
        networks: list("network").await,
        volumes: list("volume").await,
    }
}

/// 回滚：删除快照后新建的容器/网络/卷，返回说明（失败如实列出）。
async fn rollback_new_resources(params: &ComposeParams, before: &ProjectSnapshot) -> String {
    let after = project_snapshot(params).await;
    let mut notes = Vec::new();
    for id in after.containers.difference(&before.containers) {
        let ok = docker_cli(params, &["rm", "-f", id]).await.is_some();
        notes.push(format!("容器 {id} {}", if ok { "已删除" } else { "删除失败" }));
    }
    for id in after.networks.difference(&before.networks) {
        let ok = docker_cli(params, &["network", "rm", id]).await.is_some();
        notes.push(format!("网络 {id} {}", if ok { "已删除" } else { "删除失败" }));
    }
    for id in after.volumes.difference(&before.volumes) {
        let ok = docker_cli(params, &["volume", "rm", id]).await.is_some();
        notes.push(format!("卷 {id} {}", if ok { "已删除" } else { "删除失败" }));
    }
    if notes.is_empty() {
        "无本次新建资源需回滚".into()
    } else {
        notes.join("；")
    }
}

/// 可取消 + 流式输出版：逐行回调 (stdout|stderr, line)；
/// up 取消时按 rollback_on_cancel 回滚本次新建资源并在错误中说明。
pub async fn run_compose_streaming(
    params: &ComposeParams,
    action: ComposeAction,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    on_line: Option<ComposeLineCallback>,
) -> Result<ComposeOutput> {
    let args = compose_args(params, action)?;
    let snapshot = if action == ComposeAction::Up && params.rollback_on_cancel {
        Some(project_snapshot(params).await)
    } else {
        None
    };
    let mut child = tokio::process::Command::new("docker")
        .args(&args)
        .envs(params.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| DockerError::Connect(format!("无法执行 docker CLI: {e}")))?;
    use tokio::io::AsyncBufReadExt;
    let collect = |pipe: Option<tokio::process::ChildStdout>, kind: &'static str, on_line: Option<ComposeLineCallback>| {
        tokio::spawn(async move {
            let mut all = String::new();
            if let Some(pipe) = pipe {
                let mut lines = tokio::io::BufReader::new(pipe).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(cb) = &on_line {
                        cb(kind.to_string(), line.clone());
                    }
                    all.push_str(&line);
                    all.push('\n');
                }
            }
            all
        })
    };
    let out_task = collect(child.stdout.take(), "stdout", on_line.clone());
    let err_pipe = child.stderr.take();
    let err_task = tokio::spawn(async move {
        let mut all = String::new();
        if let Some(pipe) = err_pipe {
            let mut lines = tokio::io::BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(cb) = &on_line {
                    cb("stderr".to_string(), line.clone());
                }
                all.push_str(&line);
                all.push('\n');
            }
        }
        all
    });
    let status = loop {
        if let Some(flag) = &cancel {
            if flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let _ = out_task.await;
                let _ = err_task.await;
                let rollback = match &snapshot {
                    Some(before) => rollback_new_resources(params, before).await,
                    None => "未启用回滚".into(),
                };
                return Err(DockerError::Compose {
                    code: None,
                    stderr: format!("已取消执行；回滚：{rollback}"),
                });
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            Err(e) => return Err(DockerError::Connect(format!("docker compose 等待失败: {e}"))),
        }
    };
    let stdout = out_task.await.unwrap_or_default();
    let stderr = err_task.await.unwrap_or_default();
    if !status.success() {
        return Err(DockerError::Compose {
            code: status.code(),
            stderr: format!("{stderr}{stdout}"),
        });
    }
    Ok(ComposeOutput { stdout, stderr, exit_code: status.code() })
}

/// 可取消版（非流式收集）。
pub async fn run_compose_cancellable(
    params: &ComposeParams,
    action: ComposeAction,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<ComposeOutput> {
    run_compose_streaming(params, action, cancel, None).await
}

pub async fn compose_up(params: &ComposeParams) -> Result<ComposeOutput> {
    run_compose(params, ComposeAction::Up).await
}
pub async fn compose_down(params: &ComposeParams) -> Result<ComposeOutput> {
    run_compose(params, ComposeAction::Down).await
}

/// 配置校验：config --services 成功即配置可解析，返回服务清单；
/// 失败透传 compose 的校验错误（变量未定义/语法错误等）。
pub async fn compose_validate(params: &ComposeParams) -> Result<Vec<String>> {
    let out = run_compose(params, ComposeAction::Config).await?;
    Ok(out.stdout.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}
