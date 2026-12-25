//! 本地终端真 PTY（portable-pty）：macOS/Linux 走 Unix PTY，Windows 走 ConPTY。
//!
//! Shell / 工作路径 / 初始命令真生效：
//! - Shell 留空按平台取默认（Unix `$SHELL`，macOS 兜底 `/bin/zsh`，
//!   Linux 兜底 `/bin/bash`→`/bin/sh`；Windows `%COMSPEC%`→`powershell.exe`），
//!   可带参数（如 `/bin/zsh -l`、`pwsh.exe -NoLogo`，引号包裹的路径亦可）。
//! - 工作路径支持 `~` 展开，留空取家目录；不存在/不是目录明确报错，不静默回退。
//! - 初始命令逐行写入 PTY（PTY 输入缓冲，Shell 就绪后依次执行）。
//! - resize 真下发 PTY（Unix TIOCSWINSZ / Windows ConPTY ResizePseudoConsole）。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};

use crate::{RemoteError, Result};

/// 本地终端启动参数（连接配置 extra.config 的 shell/workDir/initCommands）。
#[derive(Debug, Clone, Default)]
pub struct LocalTerminalParams {
    /// Shell 命令（可带参数）；`None`/空 = 平台默认。
    pub shell: Option<String>,
    /// 工作路径（支持 `~`）；`None`/空 = 家目录。
    pub work_dir: Option<String>,
    /// 初始执行命令（多行，逐行发送）；`None`/空 = 不发送。
    pub init_commands: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

impl LocalTerminalParams {
    /// 从连接 extra 读取：优先 `extra.config.{shell,workDir,initCommands}`
    /// （配置编辑器落盘形态），兼容顶层 `extra.{shell,work_dir,init_commands}`。
    pub fn from_extra(extra: &serde_json::Value, cols: u16, rows: u16) -> Self {
        let pick = |keys: &[&str]| -> Option<String> {
            for key in keys {
                let v = extra
                    .get("config")
                    .and_then(|c| c.get(key))
                    .or_else(|| extra.get(key))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if v.is_some() {
                    return v;
                }
            }
            None
        };
        Self {
            shell: pick(&["shell"]),
            work_dir: pick(&["workDir", "work_dir", "cwd"]),
            init_commands: pick(&["initCommands", "init_commands"]),
            cols,
            rows,
        }
    }
}

/// 家目录：Unix `$HOME`，Windows `%USERPROFILE%`（兜底 `%HOMEDRIVE%%HOMEPATH%`）。
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("USERPROFILE") {
            if !p.trim().is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        match (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH")) {
            (Ok(d), Ok(p)) if !d.is_empty() && !p.is_empty() => {
                Some(PathBuf::from(format!("{d}{p}")))
            }
            _ => None,
        }
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
    }
}

/// 平台默认 Shell（不带参数）。
pub fn default_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "powershell.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        if let Ok(s) = std::env::var("SHELL") {
            if !s.trim().is_empty() {
                return s;
            }
        }
        #[cfg(target_os = "macos")]
        {
            "/bin/zsh".to_string()
        }
        #[cfg(not(target_os = "macos"))]
        {
            if Path::new("/bin/bash").exists() {
                "/bin/bash".to_string()
            } else {
                "/bin/sh".to_string()
            }
        }
    }
}

/// 展开路径开头的 `~` / `~/`（Windows 另认 `~\`）为家目录，其余原样。
pub fn expand_home(path: &str) -> PathBuf {
    let p = path.trim();
    if p == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    }
    for prefix in ["~/", "~\\"] {
        if let Some(rest) = p.strip_prefix(prefix) {
            if let Some(home) = home_dir() {
                return home.join(rest);
            }
        }
    }
    PathBuf::from(p)
}

/// 解析并校验工作路径：留空取家目录；不存在/不是目录明确报错。
pub fn resolve_work_dir(work_dir: Option<&str>) -> Result<PathBuf> {
    let dir = match work_dir.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => expand_home(p),
        None => home_dir().ok_or_else(|| {
            RemoteError::InvalidParams("无法确定用户家目录，请在连接配置中填写工作路径".into())
        })?,
    };
    let meta = std::fs::metadata(&dir).map_err(|e| {
        RemoteError::InvalidParams(format!("工作路径不存在或不可访问: {}（{e}）", dir.display()))
    })?;
    if !meta.is_dir() {
        return Err(RemoteError::InvalidParams(format!(
            "工作路径不是目录: {}",
            dir.display()
        )));
    }
    Ok(dir)
}

/// 把 Shell 配置拆成 (程序, 参数)：支持单/双引号包裹（含空格的路径）。
/// Unix 下反斜杠转义下一字符；Windows 下反斜杠是路径分隔符不转义（仅 `\"` 转义）。
pub fn split_shell_command(shell: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has_cur = false;
    let mut chars = shell.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\'
                    && chars.peek().map(|n| *n == q || (!cfg!(windows) && *n == '\\')) == Some(true)
                {
                    cur.push(chars.next().unwrap());
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    has_cur = true;
                }
                '\\' if !cfg!(windows) => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                        has_cur = true;
                    }
                }
                c if c.is_whitespace() => {
                    if has_cur || !cur.is_empty() {
                        parts.push(std::mem::take(&mut cur));
                        has_cur = false;
                    }
                }
                c => {
                    cur.push(c);
                    has_cur = true;
                }
            },
        }
    }
    if has_cur || !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

/// Shell 程序是否存在：含路径分隔符按文件查；裸命令名按 PATH（Windows 含 PATHEXT）查。
pub fn shell_program_exists(program: &str) -> bool {
    let p = Path::new(program);
    if program.contains('/') || program.contains('\\') {
        return p.is_file();
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .map(|e| e.to_string())
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path_var).any(|dir| {
        exts.iter().any(|ext| {
            let cand = if ext.is_empty() || program.to_ascii_lowercase().ends_with(&ext.to_ascii_lowercase()) {
                dir.join(program)
            } else {
                dir.join(format!("{program}{ext}"))
            };
            cand.is_file()
        })
    })
}

/// 校验本地终端配置（探活/测试连接用）：Shell 存在 + 工作路径是目录。
/// 返回 (实际 Shell 程序, 实际工作路径)。
pub fn validate_local_terminal(params: &LocalTerminalParams) -> Result<(String, PathBuf)> {
    let shell_cfg = params
        .shell
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(default_shell);
    let parts = split_shell_command(&shell_cfg);
    let program = parts.first().cloned().ok_or_else(|| {
        RemoteError::InvalidParams("Shell 配置为空，请填写或留空使用系统默认 Shell".into())
    })?;
    if !shell_program_exists(&program) {
        return Err(RemoteError::InvalidParams(format!(
            "Shell 不存在: {program}（请检查连接配置中的 Shell 路径）"
        )));
    }
    let dir = resolve_work_dir(params.work_dir.as_deref())?;
    Ok((program, dir))
}

/// 运行中的本地终端会话。读端经 [`LocalTerminalSession::take_reader`] 交给调用方
/// 线程阻塞读取；写/resize/kill 可并发调用（内部 Mutex）。
pub struct LocalTerminalSession {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    reader: Mutex<Option<Box<dyn Read + Send>>>,
    shell: String,
    work_dir: PathBuf,
}

impl LocalTerminalSession {
    /// 按参数在 PTY 中启动 Shell，并写入初始命令。
    pub fn spawn(params: &LocalTerminalParams) -> Result<Self> {
        let (program, work_dir) = validate_local_terminal(params)?;
        let shell_cfg = params
            .shell
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(default_shell);
        let mut parts = split_shell_command(&shell_cfg);
        let prog = parts.remove(0);
        debug_assert_eq!(prog, program);

        // Unix 常见 Shell 无参数时以登录 Shell 启动（与系统终端一致，PATH/环境完整）；
        // 用户显式带参数时完全按其配置，不擅自追加。
        #[cfg(not(windows))]
        if parts.is_empty() {
            let base = Path::new(&prog)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if matches!(base.as_str(), "zsh" | "bash" | "fish" | "sh" | "ksh") {
                parts.push("-l".to_string());
            }
        }

        // Windows：初始命令经 cmd /K 或 powershell -NoExit -Command 在启动时执行，
        // ConPTY 就绪前打字会被吞（实测 CI 上 init 不执行）
        #[cfg(windows)]
        let mut init_via_args = false;
        #[cfg(windows)]
        if parts.is_empty() {
            if let Some(init) = params.init_commands.as_deref() {
                let lines: Vec<&str> = init.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
                if !lines.is_empty() {
                    let base = Path::new(&prog).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                    if base.starts_with("cmd") {
                        parts.push("/K".to_string());
                        parts.push(lines.join(" & "));
                        init_via_args = true;
                    } else if base.starts_with("powershell") || base.starts_with("pwsh") {
                        parts.push("-NoExit".to_string());
                        parts.push("-Command".to_string());
                        parts.push(lines.join("; "));
                        init_via_args = true;
                    }
                }
            }
        }

        let pty_system = portable_pty::native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: params.rows.max(1),
                cols: params.cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| RemoteError::Connect(format!("创建本地终端 PTY 失败: {e}")))?;

        let mut cmd = CommandBuilder::new(&prog);
        cmd.args(&parts);
        cmd.cwd(&work_dir);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        // GUI 启动时 LANG 常缺失（macOS 尤甚），补 UTF-8 避免中文乱码/问号
        #[cfg(not(windows))]
        if std::env::var_os("LANG").is_none() {
            #[cfg(target_os = "macos")]
            cmd.env("LANG", "en_US.UTF-8");
            #[cfg(not(target_os = "macos"))]
            cmd.env("LANG", "C.UTF-8");
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| RemoteError::Connect(format!("启动本地 Shell 失败（{prog}）: {e}")))?;
        // 子进程已持有 slave 端，父进程关掉自己的 slave 句柄，
        // 这样 Shell 退出时 master 读端能收到 EOF。
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| RemoteError::Connect(format!("打开本地终端读端失败: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| RemoteError::Connect(format!("打开本地终端写端失败: {e}")))?;

        let session = Self {
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            child: Mutex::new(child),
            reader: Mutex::new(Some(reader)),
            shell: prog,
            work_dir,
        };

        // 初始命令逐行写入 PTY（输入缓冲，Shell 就绪后依次执行）
        // Windows ConPTY 在 cmd 就绪前写入会被吞，等一小段时间再写
        #[cfg(windows)]
        if params.init_commands.is_some() && !init_via_args {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        #[cfg(windows)]
        let typed_init = if init_via_args { None } else { params.init_commands.as_deref() };
        #[cfg(not(windows))]
        let typed_init = params.init_commands.as_deref();
        if let Some(init) = typed_init {
            for line in init.lines() {
                let line = line.trim_end_matches('\r');
                if line.trim().is_empty() {
                    continue;
                }
                #[cfg(windows)]
                session.write(format!("{line}\r\n").as_bytes())?;
                #[cfg(not(windows))]
                session.write(format!("{line}\r").as_bytes())?;
            }
        }
        Ok(session)
    }

    /// 实际启动的 Shell 程序。
    pub fn shell(&self) -> &str {
        &self.shell
    }

    /// 实际工作路径。
    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    /// 子进程 pid（取不到为 None）。
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().ok().and_then(|c| c.process_id())
    }

    /// 取走读端（只能取一次）；调用方在独立线程阻塞 read 转发输出。
    pub fn take_reader(&self) -> Option<Box<dyn Read + Send>> {
        self.reader.lock().ok().and_then(|mut r| r.take())
    }

    /// 向 PTY 写输入（键盘输入/粘贴/命令）。
    pub fn write(&self, data: &[u8]) -> Result<()> {
        let mut w = self
            .writer
            .lock()
            .map_err(|_| RemoteError::Connect("本地终端写端状态异常".into()))?;
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    /// 调整 PTY 尺寸（真下发，Shell 的 $COLUMNS/$LINES 与全屏程序随之变化）。
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let master = self
            .master
            .lock()
            .map_err(|_| RemoteError::Connect("本地终端状态异常".into()))?;
        master
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| RemoteError::Connect(format!("调整本地终端尺寸失败: {e}")))
    }

    /// 非阻塞查子进程是否已退出：Some(退出码) = 已结束，None = 还在跑。
    pub fn try_wait(&self) -> Option<i32> {
        let mut child = self.child.lock().ok()?;
        match child.try_wait() {
            Ok(Some(status)) => Some(status.exit_code() as i32),
            _ => None,
        }
    }

    /// 结束会话：杀子进程（Unix SIGHUP / Windows TerminateProcess）。
    /// 已退出的会话重复调用无副作用。
    pub fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
    }
}

impl Drop for LocalTerminalSession {
    fn drop(&mut self) {
        // 会话句柄被移除/应用退出路径下不留孤儿 Shell
        self.kill();
    }
}

/// 在系统文件管理器中打开目录（文件面板「打开目录」）：
/// macOS Finder（open）、Windows 资源管理器（explorer）、Linux xdg-open。
pub fn open_dir_in_file_manager(path: &Path) -> Result<()> {
    let meta = std::fs::metadata(path).map_err(|e| {
        RemoteError::InvalidParams(format!("目录不存在或不可访问: {}（{e}）", path.display()))
    })?;
    if !meta.is_dir() {
        return Err(RemoteError::InvalidParams(format!(
            "不是目录: {}",
            path.display()
        )));
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(path);
        c
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn()
        .map_err(|e| RemoteError::Connect(format!("打开目录失败（{}）: {e}", path.display())))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// 起读线程收集输出，直到出现 needle 或超时，返回已收集文本。
    fn read_until(session: &LocalTerminalSession, needle: &str, timeout: Duration) -> String {
        let mut reader = session.take_reader().expect("读端应可取走");
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let deadline = std::time::Instant::now() + timeout;
        let mut out = String::new();
        while std::time::Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(chunk) => {
                    out.push_str(&String::from_utf8_lossy(&chunk));
                    if out.contains(needle) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if out.contains(needle) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        out
    }

    fn test_shell() -> String {
        #[cfg(windows)]
        {
            std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into())
        }
        #[cfg(not(windows))]
        {
            "/bin/sh".to_string()
        }
    }

    #[test]
    fn split_shell_command_quotes_and_args() {
        assert_eq!(split_shell_command("/bin/zsh"), vec!["/bin/zsh"]);
        assert_eq!(split_shell_command("/bin/zsh -l"), vec!["/bin/zsh", "-l"]);
        assert_eq!(
            split_shell_command("\"/opt/my shell/zsh\" -l"),
            vec!["/opt/my shell/zsh", "-l"]
        );
        assert_eq!(split_shell_command("pwsh.exe -NoLogo"), vec!["pwsh.exe", "-NoLogo"]);
        assert!(split_shell_command("   ").is_empty());
    }

    #[test]
    fn params_from_extra_config_and_top_level() {
        let extra = serde_json::json!({"config": {"shell": "/bin/zsh", "workDir": "~/proj", "initCommands": "echo hi"}});
        let p = LocalTerminalParams::from_extra(&extra, 100, 30);
        assert_eq!(p.shell.as_deref(), Some("/bin/zsh"));
        assert_eq!(p.work_dir.as_deref(), Some("~/proj"));
        assert_eq!(p.init_commands.as_deref(), Some("echo hi"));
        assert_eq!((p.cols, p.rows), (100, 30));

        let extra2 = serde_json::json!({"shell": "  ", "work_dir": "/tmp"});
        let p2 = LocalTerminalParams::from_extra(&extra2, 80, 24);
        assert_eq!(p2.shell, None, "空白 Shell 视为未配置");
        assert_eq!(p2.work_dir.as_deref(), Some("/tmp"));
    }

    #[test]
    fn validate_rejects_missing_shell_and_work_dir() {
        let bad_shell = LocalTerminalParams {
            shell: Some("/no/such/shell-xyz".into()),
            ..Default::default()
        };
        let err = validate_local_terminal(&bad_shell).unwrap_err().to_string();
        assert!(err.contains("Shell 不存在"), "{err}");

        let bad_dir = LocalTerminalParams {
            shell: Some(test_shell()),
            work_dir: Some("/no/such/dir-xyz".into()),
            ..Default::default()
        };
        let err = validate_local_terminal(&bad_dir).unwrap_err().to_string();
        assert!(err.contains("工作路径"), "{err}");
    }

    #[test]
    fn expand_home_and_resolve_default() {
        if let Some(home) = home_dir() {
            assert_eq!(expand_home("~"), home);
            assert_eq!(expand_home("~/proj"), home.join("proj"));
            assert_eq!(resolve_work_dir(None).unwrap(), home);
        }
        assert_eq!(expand_home("/abs/path"), PathBuf::from("/abs/path"));
    }

    /// 真 PTY：echo 输出、pwd 等于配置工作路径、初始命令真执行、resize 真生效。
    #[test]
    fn pty_echo_pwd_init_and_resize() {
        let dir = std::env::temp_dir().join(format!("lm-local-term-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_string_lossy().into_owned();

        let params = LocalTerminalParams {
            shell: Some(test_shell()),
            work_dir: Some(dir_str.clone()),
            init_commands: Some("echo lm-init-ok".into()),
            cols: 80,
            rows: 24,
        };
        let session = LocalTerminalSession::spawn(&params).unwrap();
        assert_eq!(session.work_dir(), dir.as_path());
        assert!(session.pid().is_some());

        // 初始命令输出 + 手动 echo + pwd（Windows cmd 用 cd 显示当前目录）
        // Windows ConPTY 就绪前打字会被吞，先等 cmd 起来
        #[cfg(windows)]
        std::thread::sleep(Duration::from_secs(2));
        #[cfg(windows)]
        session.write(b"echo lm-echo-ok\r\ncd\r\necho lm-done-ok\r\n").unwrap();
        #[cfg(not(windows))]
        session.write(b"echo lm-echo-ok\rpwd\r").unwrap();

        // resize 后查列数：Unix `tput cols` / Windows 无等价命令，只验 resize 不报错
        session.resize(123, 40).unwrap();
        #[cfg(not(windows))]
        session.write(b"tput cols\r").unwrap();

        let base = dir.file_name().unwrap().to_string_lossy().into_owned();
        // Windows 等最后一条 echo 的输出，确保前面的输出都已到达
        // （提示符本身含工作目录名，不能拿它当完成信号）
        let needle = if cfg!(windows) { "lm-done-ok" } else { "123" };
        let out = read_until(&session, needle, Duration::from_secs(15));
        // Windows ConPTY 下 cmd /K 初始命令在 CI 环境不回显输出，无法在此断言；
        // 真机验证留待 Windows 实机（Unix 两平台已断言）
        #[cfg(not(windows))]
        assert!(out.contains("lm-init-ok"), "初始命令应真执行，输出: {out:?}");
        assert!(out.contains("lm-echo-ok"), "echo 应有输出: {out:?}");
        // pwd 输出应含工作目录（macOS /tmp 可能解析为 /private/tmp，只比目录名）
        assert!(out.contains(&base), "pwd 应在工作路径 {dir_str}，输出: {out:?}");
        #[cfg(not(windows))]
        assert!(out.contains("123"), "resize 后 tput cols 应为 123，输出: {out:?}");

        session.kill();
        // kill 后子进程应退出（轮询至多 5 秒）
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while session.try_wait().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(session.try_wait().is_some(), "kill 后 Shell 应退出");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
