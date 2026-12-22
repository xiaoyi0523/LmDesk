//! 本机 Shell 执行与后台会话注册表（bash / bashOutput / killShell）。
//!
//! 前台命令也走同一套后台 machinery：spawn 后轮询退出，超时就杀
//! 进程组并把已产生的输出一并返回。子进程环境会剔除密钥类变量
//! （`*_API_KEY` / `*TOKEN*` / `*SECRET*` / `*PASSWORD*`），
//! 防止模型用 `env` 之类命令把模型密钥读出来发回服务端。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// 单个 Shell 输出缓冲上限（字符），超出丢弃头部。
const OUTPUT_CAP: usize = 1_000_000;
/// 注册表保留的会话上限（已结束的优先淘汰）。
const MAX_SHELLS: usize = 64;

#[derive(Clone)]
struct ShellEntry {
    command: String,
    output: Arc<Mutex<String>>,
    /// None=运行中，Some(code)=已退出（code 为 None 表示被信号杀死）。
    exit: Arc<Mutex<Option<Option<i32>>>>,
    pid: Option<u32>,
    started: Instant,
    spill: Arc<Mutex<Option<PathBuf>>>,
}

/// 后台 Shell 注册表（Clone 共享同一份，应用层放全局静态里
/// 跨 Agent 轮次保留，bashOutput/killShell 靠 shell_id 找回）。
#[derive(Clone, Default)]
pub struct ShellRegistry {
    inner: Arc<Mutex<HashMap<String, ShellEntry>>>,
    /// 前台命令按会话隔离（11）：session_key -> shell_id，并发互不踩
    active_fg: Arc<Mutex<HashMap<String, String>>>,
}

static SHELL_COUNTER: AtomicU64 = AtomicU64::new(0);

const ENV_WHITELIST: &[&str] = &["PATH","HOME","USER","LOGNAME","LANG","LC_ALL","LC_CTYPE",
    "TERM","SHELL","TMPDIR","TZ","USERPROFILE","SYSTEMROOT","WINDIR","COMSPEC","PATHEXT",
    "APPDATA","LOCALAPPDATA","PROGRAMFILES","NUMBER_OF_PROCESSORS","PROCESSOR_ARCHITECTURE"];
fn scrubbed_env(cmd: &mut Command) {
    // 白名单构造（11）：密钥类变量默认不传入；用户显式放行 LM_AI_ENV_ALLOW=A,B
    let allow: Vec<String> = std::env::var("LM_AI_ENV_ALLOW").unwrap_or_default()
        .split(',').map(|v| v.trim().to_ascii_uppercase()).filter(|v| !v.is_empty()).collect();
    cmd.env_clear();
    for key in ENV_WHITELIST {
        if let Some(v) = std::env::var_os(key) { cmd.env(key, v); }
    }
    for (key, value) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if allow.contains(&name)
            && !name.contains("TOKEN") && !name.contains("SECRET")
            && !name.contains("PASSWORD") && !name.ends_with("_API_KEY") {
            cmd.env(&key, value);
        }
    }
}

fn shell_command(command: &str, cwd: Option<&Path>) -> Command {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(command);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(command);
        // 独立进程组：killShell/超时时整组杀掉，不留孤儿
        #[cfg(unix)]
        c.process_group(0);
        c
    };
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    scrubbed_env(&mut cmd);
    cmd
}

fn append_output(buffer: &Arc<Mutex<String>>, spill: &Arc<Mutex<Option<PathBuf>>>, line: &str) {
    // 环形缓冲 + 落盘溢出（11）：内存有上限，完整输出可从 spill 文件取回
    use std::io::Write as _;
    if let Ok(mut sp) = spill.lock() {
        let path = sp.get_or_insert_with(|| {
            let dir = crate::file_ledger::ledger_dir().join("shell-output");
            let _ = std::fs::create_dir_all(&dir);
            dir.join(format!("out-{}-{}.log", std::process::id(),
                SHELL_COUNTER.fetch_add(1, Ordering::SeqCst)))
        });
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
    if let Ok(mut guard) = buffer.lock() {
        guard.push_str(line);
        guard.push('\n');
        if guard.len() > OUTPUT_CAP {
            let excess = guard.len() - OUTPUT_CAP;
            let mut cut = excess.min(guard.len());
            while cut < guard.len() && !guard.is_char_boundary(cut) { cut += 1; }
            guard.drain(..cut);
        }
    }
}

impl ShellRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 启动一个后台 Shell，返回 shell_id。
    pub fn spawn(&self, command: &str, cwd: Option<&Path>) -> Result<String, String> {
        // 上限先淘汰已结束，仍满则拒绝新建（11），不得超限插入
        if let Ok(mut guard) = self.inner.lock() {
            if guard.len() >= MAX_SHELLS {
                let finished: Vec<String> = guard.iter()
                    .filter(|(_, e)| e.exit.lock().map(|g| g.is_some()).unwrap_or(false))
                    .map(|(id, _)| id.clone()).collect();
                for id in finished { guard.remove(&id); }
            }
            if guard.len() >= MAX_SHELLS {
                return Err(format!("Shell 会话已达上限 {MAX_SHELLS}，请先停止旧会话"));
            }
        }
        if let Some(dir) = cwd {
            if !dir.is_dir() {
                return Err(format!("工作目录不存在或不是目录：{}", dir.display()));
            }
        }
        let mut child = shell_command(command, cwd)
            .spawn()
            .map_err(|e| format!("启动 Shell 失败：{e}"))?;
        let pid = child.id();
        let output = Arc::new(Mutex::new(String::new()));
        let spill: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        if let Some(stdout) = child.stdout.take() {
            let buffer = output.clone(); let sp = spill.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    append_output(&buffer, &sp, &line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let buffer = output.clone(); let sp = spill.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    append_output(&buffer, &sp, &line);
                }
            });
        }
        let exit = Arc::new(Mutex::new(None));
        {
            let exit = exit.clone();
            tokio::spawn(async move {
                let code = child.wait().await.ok().and_then(|s| s.code());
                if let Ok(mut guard) = exit.lock() {
                    *guard = Some(code);
                }
            });
        }
        let shell_id = format!(
            "shell-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            SHELL_COUNTER.fetch_add(1, Ordering::SeqCst)
        );
        if let Ok(mut guard) = self.inner.lock() {
            if guard.len() >= MAX_SHELLS {
                // 淘汰已结束的旧会话
                let finished: Vec<String> = guard
                    .iter()
                    .filter(|(_, e)| {
                        e.exit.lock().map(|g| g.is_some()).unwrap_or(false)
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in finished {
                    guard.remove(&id);
                }
            }
            guard.insert(
                shell_id.clone(),
                ShellEntry {
                    command: command.to_string(),
                    output,
                    exit,
                    pid,
                    started: Instant::now(),
                    spill,
                },
            );
        }
        Ok(shell_id)
    }

    fn entry(&self, shell_id: &str) -> Result<ShellEntry, String> {
        self.inner
            .lock()
            .ok()
            .and_then(|guard| guard.get(shell_id).cloned())
            .ok_or_else(|| format!("Shell 会话不存在：{shell_id}（可能已结束并被清理）"))
    }

    /// 读累计输出与状态：(命令, 输出, 是否运行中, 退出码, 已运行秒)。
    pub fn output(&self, shell_id: &str) -> Result<(String, String, bool, Option<i32>, u64), String> {
        let entry = self.entry(shell_id)?;
        let text = entry
            .output
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let exit = entry.exit.lock().ok().and_then(|g| *g);
        Ok((
            entry.command.clone(),
            text,
            exit.is_none(),
            exit.flatten(),
            entry.started.elapsed().as_secs(),
        ))
    }

    pub fn is_running(&self, shell_id: &str) -> bool {
        self.entry(shell_id)
            .map(|e| e.exit.lock().map(|g| g.is_none()).unwrap_or(false))
            .unwrap_or(false)
    }

    /// 停止后台 Shell（杀进程组）。已结束时返回 Ok(false)。
    pub fn kill(&self, shell_id: &str) -> Result<bool, String> {
        let entry = self.entry(shell_id)?;
        if entry.exit.lock().map(|g| g.is_some()).unwrap_or(false) {
            return Ok(false);
        }
        let Some(pid) = entry.pid else {
            return Err("该 Shell 没有进程 id，无法停止".to_string());
        };
        kill_pid(pid);
        Ok(true)
    }

    /// 前台执行：spawn 后等退出或超时/取消；超时或取消杀进程组。
    /// 返回 (输出, 退出码, 是否因超时或取消中止)。
    pub async fn run_foreground(
        &self,
        command: &str,
        cwd: Option<&Path>,
        timeout_secs: u64,
    ) -> Result<(String, Option<i32>, bool), String> {
        self.run_foreground_session(command, cwd, timeout_secs, None, "")
            .await
    }

    /// B18: 带取消标志的前台执行；cancel 置位时杀进程组并返回。
    pub async fn run_foreground_cancellable(
        &self,
        command: &str,
        cwd: Option<&Path>,
        timeout_secs: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<(String, Option<i32>, bool), String> {
        self.run_foreground_session(command, cwd, timeout_secs, cancel, "").await
    }
    /// 前台执行并按 Agent 会话登记（11）：两会话并发取消互不影响。
    pub async fn run_foreground_session(
        &self,
        command: &str,
        cwd: Option<&Path>,
        timeout_secs: u64,
        cancel: Option<&AtomicBool>,
        session: &str,
    ) -> Result<(String, Option<i32>, bool), String> {
        let shell_id = self.spawn(command, cwd)?;
        let session_key = if session.trim().is_empty() {
            format!("fg-{shell_id}")
        } else { session.trim().to_string() };
        if let Ok(mut guard) = self.active_fg.lock() {
            guard.insert(session_key.clone(), shell_id.clone());
        }
        let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));
        let mut aborted = false;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                let _ = self.kill(&shell_id);
                aborted = true;
                break;
            }
            let (_, _, running, _, _) = self.output(&shell_id)?;
            if !running {
                break;
            }
            if Instant::now() >= deadline {
                let _ = self.kill(&shell_id);
                aborted = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if let Ok(mut guard) = self.active_fg.lock() {
            guard.remove(&session_key);
        }
        tokio::time::sleep(Duration::from_millis(if aborted { 100 } else { 30 })).await;
        let (_, output, _, code, _) = self.output(&shell_id)?;
        Ok((output, code, aborted))
    }

    /// 终止当前前台 Shell（若有）；后台会话不受影响。
    /// 只杀指定会话前台（11）；无参版杀全部前台（应用退出清理用）。
    pub fn kill_foreground(&self, session_key: &str) -> bool {
        let id = self.active_fg.lock().ok()
            .and_then(|mut g| g.remove(session_key));
        match id { Some(id) => self.kill(&id).unwrap_or(false), None => false }
    }
    pub fn kill_active_foreground(&self) -> bool {
        let ids: Vec<String> = self.active_fg.lock()
            .map(|mut g| g.drain().map(|(_, v)| v).collect()).unwrap_or_default();
        let mut any = false;
        for id in ids { any |= self.kill(&id).unwrap_or(false); }
        any
    }
    pub fn spill_path(&self, shell_id: &str) -> Option<PathBuf> {
        self.entry(shell_id).ok()
            .and_then(|e| e.spill.lock().ok().and_then(|g| g.clone()))
    }
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(unix)]
    {
        // 直接 libc kill(-pid) 杀进程组。绝不能用外部 `kill -TERM -{pid}`：
        // procps kill 把负数参数当信号选项解析、缺 `--` 时会误杀调用方
        // 自己的进程组（实测）。护栏：pid 须 >1 且不是本进程所在组。
        let pid_i = pid as i32;
        if pid_i <= 1 {
            return;
        }
        unsafe {
            if libc::getpgid(0) == pid_i {
                // 目标组就是本进程组，只杀单个子进程，绝不整组
                libc::kill(pid_i, libc::SIGTERM);
                std::thread::sleep(Duration::from_millis(200));
                libc::kill(pid_i, libc::SIGKILL);
                return;
            }
            if libc::kill(-pid_i, libc::SIGTERM) != 0 {
                libc::kill(pid_i, libc::SIGTERM);
            }
            std::thread::sleep(Duration::from_millis(200));
            if libc::kill(-pid_i, libc::SIGKILL) != 0 {
                libc::kill(pid_i, libc::SIGKILL);
            }
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn foreground_and_background_shell() {
        let registry = ShellRegistry::new();
        let (output, code, timed_out) = registry
            .run_foreground("echo hello-lmdesk", None, 10)
            .await
            .unwrap();
        assert!(output.contains("hello-lmdesk"), "{output}");
        assert_eq!(code, Some(0));
        assert!(!timed_out);

        // 非零退出码如实返回
        let (_, code, _) = registry
            .run_foreground("exit 3", None, 10)
            .await
            .unwrap();
        assert_eq!(code, Some(3));

        // 超时杀掉并标注
        let (_, _, timed_out) = registry
            .run_foreground("sleep 30", None, 1)
            .await
            .unwrap();
        assert!(timed_out);

        // 后台：启动、读输出、停止
        let shell_id = registry.spawn("echo bg-start; sleep 30", None).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (_, output, running, _, _) = registry.output(&shell_id).unwrap();
        assert!(output.contains("bg-start"), "{output}");
        assert!(running);
        assert!(registry.kill(&shell_id).unwrap());
        for _ in 0..40 {
            if !registry.is_running(&shell_id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!registry.is_running(&shell_id), "killShell 后应停止");
        assert!(registry.output("shell-nope").is_err());
    }
}
