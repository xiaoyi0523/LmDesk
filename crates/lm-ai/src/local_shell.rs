//! 本机 Shell 执行与后台会话注册表（bash / bashOutput / killShell）。
//!
//! 前台命令也走同一套后台 machinery：spawn 后轮询退出，超时就杀
//! 进程组并把已产生的输出一并返回。子进程环境会剔除密钥类变量
//! （`*_API_KEY` / `*TOKEN*` / `*SECRET*` / `*PASSWORD*`），
//! 防止模型用 `env` 之类命令把模型密钥读出来发回服务端。

use std::collections::HashMap;
use std::path::Path;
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
}

/// 后台 Shell 注册表（Clone 共享同一份，应用层放全局静态里
/// 跨 Agent 轮次保留，bashOutput/killShell 靠 shell_id 找回）。
#[derive(Clone, Default)]
pub struct ShellRegistry {
    inner: Arc<Mutex<HashMap<String, ShellEntry>>>,
    /// B18: 当前前台命令的 shell_id，取消时一并杀掉
    active_fg: Arc<Mutex<Option<String>>>,
}

static SHELL_COUNTER: AtomicU64 = AtomicU64::new(0);

fn scrubbed_env(cmd: &mut Command) {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.ends_with("_API_KEY")
            || name.contains("TOKEN")
            || name.contains("SECRET")
            || name.contains("PASSWORD")
            || name == "LM_AI_TEST_KEY"
        {
            cmd.env_remove(&key);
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

fn append_output(buffer: &Arc<Mutex<String>>, line: &str) {
    if let Ok(mut guard) = buffer.lock() {
        guard.push_str(line);
        guard.push('\n');
        if guard.chars().count() > OUTPUT_CAP {
            let excess = guard.chars().count() - OUTPUT_CAP;
            let cut: usize = guard.chars().take(excess).map(|c| c.len_utf8()).sum();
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
        if let Some(stdout) = child.stdout.take() {
            let buffer = output.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    append_output(&buffer, &line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let buffer = output.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    append_output(&buffer, &line);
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
        self.run_foreground_cancellable(command, cwd, timeout_secs, None)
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
        let shell_id = self.spawn(command, cwd)?;
        if let Ok(mut guard) = self.active_fg.lock() {
            *guard = Some(shell_id.clone());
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
            if guard.as_deref() == Some(shell_id.as_str()) {
                *guard = None;
            }
        }
        tokio::time::sleep(Duration::from_millis(if aborted { 100 } else { 30 })).await;
        let (_, output, _, code, _) = self.output(&shell_id)?;
        Ok((output, code, aborted))
    }

    /// 终止当前前台 Shell（若有）；后台会话不受影响。
    pub fn kill_active_foreground(&self) -> bool {
        let id = self
            .active_fg
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        match id {
            Some(shell_id) => self.kill(&shell_id).unwrap_or(false),
            None => false,
        }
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
        // 先杀进程组（负 pid），失败再杀单个进程；TERM 后补 KILL
        let group = format!("-{pid}");
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &group])
            .output();
        std::thread::sleep(Duration::from_millis(200));
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &group])
            .output();
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .output();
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
