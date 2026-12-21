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

/// 构建 docker compose 命令参数（不含程序名 "docker"）。纯函数，便于单测。
pub fn compose_args(params: &ComposeParams, action: ComposeAction) -> Result<Vec<String>> {
    let file = resolve_compose_file(&params.compose_file)?;
    let mut args = vec![
        "compose".to_string(),
        "-f".to_string(),
        file.to_string_lossy().into_owned(),
    ];
    if let Some(name) = &params.project_name {
        if name.trim().is_empty() {
            return Err(DockerError::InvalidParams("project_name 不能为空".into()));
        }
        args.push("-p".into());
        args.push(name.clone());
    }
    match action {
        ComposeAction::Up => {
            args.push("up".into());
            if params.detach {
                args.push("-d".into());
            }
        }
        ComposeAction::Down => {
            args.push("down".into());
            if params.remove_volumes {
                args.push("-v".into());
            }
        }
        ComposeAction::Ps => args.push("ps".into()),
        ComposeAction::Logs => {
            args.push("logs".into());
            args.push("--no-color".into());
            args.push("--tail".into());
            args.push("200".into());
        }
        ComposeAction::Restart => args.push("restart".into()),
        ComposeAction::Stop => args.push("stop".into()),
        ComposeAction::Pull => args.push("pull".into()),
    }
    for s in &params.services {
        if s.trim().is_empty() || s.starts_with('-') {
            return Err(DockerError::InvalidParams(format!("service 名无效: {s}")));
        }
        args.push(s.clone());
    }
    Ok(args)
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

/// 可取消版：cancel 标志置 true 后 kill 子进程并返回取消错误。
pub async fn run_compose_cancellable(
    params: &ComposeParams,
    action: ComposeAction,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<ComposeOutput> {
    let args = compose_args(params, action)?;
    let mut child = tokio::process::Command::new("docker")
        .args(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| DockerError::Connect(format!("无法执行 docker CLI: {e}")))?;
    use tokio::io::AsyncReadExt;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(p) = out_pipe.as_mut() { let _ = p.read_to_end(&mut buf).await; }
        buf
    });
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(p) = err_pipe.as_mut() { let _ = p.read_to_end(&mut buf).await; }
        buf
    });
    let status = loop {
        if let Some(flag) = &cancel {
            if flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(DockerError::Compose {
                    code: None,
                    stderr: "已取消执行".into(),
                });
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            Err(e) => return Err(DockerError::Connect(format!("docker compose 等待失败: {e}"))),
        }
    };
    let output = std::process::Output {
        status,
        stdout: out_task.await.unwrap_or_default(),
        stderr: err_task.await.unwrap_or_default(),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(DockerError::Compose {
            code: output.status.code(),
            stderr: format!("{stderr}{stdout}"),
        });
    }
    Ok(ComposeOutput {
        stdout,
        stderr,
        exit_code: output.status.code(),
    })
}

pub async fn compose_up(params: &ComposeParams) -> Result<ComposeOutput> {
    run_compose(params, ComposeAction::Up).await
}
pub async fn compose_down(params: &ComposeParams) -> Result<ComposeOutput> {
    run_compose(params, ComposeAction::Down).await
}

