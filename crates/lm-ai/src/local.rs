//! 本机工具执行器：文件 / Shell / 网络 / 图表 / 任务清单。
//!
//! 应用层执行器把不带 asset_id（或本机语义）的工具转到这里；
//! 带 SSH asset_id 的同名工具由应用层走远端实现。

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::agent::{AgentEvent, ToolOutcome};
use crate::local_files::{
    arg_bool, arg_str, arg_u64, copy_path, delete_path, edit_file, expand_home, glob_files,
    grep_files, list_dir, make_dir, move_path, read_file, write_file,
};
use crate::local_shell::ShellRegistry;
use crate::local_web::{web_fetch_approved, web_search};
use crate::tools::validate_chart;

/// 本机工具集合（持有 Shell 注册表，Clone 共享后台会话）。
#[derive(Clone, Default)]
pub struct LocalTools {
    pub shells: ShellRegistry,
    /// B18: 本轮 Agent 取消标志，前台 bash 轮询并杀进程
    cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    /// Agent 会话键（request_id）：前台 Shell 按会话隔离取消（11）
    session: Arc<Mutex<String>>,
}

impl LocalTools {
    pub fn new(shells: ShellRegistry) -> Self {
        LocalTools {
            shells,
            cancel: Arc::new(Mutex::new(None)),
            session: Arc::new(Mutex::new(String::new())),
        }
    }

    /// 绑定本轮对话取消标志（停止生成时前台 Shell 一并终止）。
    pub fn bind_cancel(&self, cancel: Arc<AtomicBool>) {
        if let Ok(mut guard) = self.cancel.lock() {
            *guard = Some(cancel);
        }
    }

    pub fn bind_session(&self, session: &str) {
        if let Ok(mut guard) = self.session.lock() {
            *guard = session.to_string();
        }
    }
    pub fn session_key(&self) -> String {
        self.session.lock().map(|g| g.clone()).unwrap_or_default()
    }
    /// 该工具是否由本机执行器负责（应用层据此分发）。
    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "bash" | "bashOutput" | "killShell" | "read" | "write" | "edit" | "delete"
                | "glob" | "grep" | "ls" | "mkdir" | "move" | "copy" | "webSearch"
                | "webfetch" | "render_chart" | "todo_write"
        )
    }

    pub async fn execute(&self, name: &str, args: &Value) -> Result<ToolOutcome, String> {
        match name {
            "read" => read_file(args),
            "write" => write_file(args),
            "edit" => edit_file(args),
            "delete" => delete_path(args),
            "glob" => glob_files(args),
            "grep" => grep_files(args),
            "ls" => list_dir(args),
            "mkdir" => make_dir(args),
            "move" => move_path(args),
            "copy" => copy_path(args),
            "webSearch" => web_search(args).await,
            "webfetch" => web_fetch_approved(args, arg_bool(args, "__approved_private")).await,
            "bash" => self.bash(args).await,
            "bashOutput" => self.bash_output(args),
            "killShell" => self.kill_shell(args),
            "render_chart" => {
                let chart = validate_chart(args)?;
                let summary = format!(
                    "已渲染{}图「{}」（{} 个类目、{} 个系列）",
                    match chart["chart_type"].as_str().unwrap_or("bar") {
                        "line" => "折线",
                        "pie" => "饼",
                        _ => "柱状",
                    },
                    chart["title"].as_str().unwrap_or(""),
                    chart["labels"].as_array().map(|a| a.len()).unwrap_or(0),
                    chart["series"].as_array().map(|a| a.len()).unwrap_or(0),
                );
                Ok(ToolOutcome::ok(summary)
                    .with_card(chart.clone())
                    .with_event(AgentEvent::Chart { chart }))
            }
            "todo_write" => {
                let todos = args
                    .get("todos")
                    .and_then(|v| v.as_array())
                    .ok_or("todo_write 缺少 todos 数组")?;
                let mut normalized = Vec::new();
                for item in todos {
                    let content = item.get("content").and_then(|v| v.as_str()).unwrap_or("");
                    let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("");
                    if content.trim().is_empty()
                        || !matches!(status, "pending" | "in_progress" | "completed")
                    {
                        return Err(format!(
                            "todo_write 条目不合法：content={content} status={status}（status 只能 pending/in_progress/completed）"
                        ));
                    }
                    normalized.push(json!({"content": content, "status": status}));
                }
                let done = normalized
                    .iter()
                    .filter(|t| t["status"] == "completed")
                    .count();
                Ok(ToolOutcome::ok(format!(
                    "任务清单已更新（{done}/{} 已完成）",
                    normalized.len()
                ))
                .with_event(AgentEvent::Todo {
                    todos: Value::Array(normalized),
                }))
            }
            other => Err(format!("本机执行器不处理工具：{other}")),
        }
    }

    async fn bash(&self, args: &Value) -> Result<ToolOutcome, String> {
        let command = arg_str(args, "command").trim();
        if command.is_empty() {
            return Err("bash 缺少 command".to_string());
        }
        let cwd_raw = arg_str(args, "cwd").trim();
        let cwd = if cwd_raw.is_empty() {
            None
        } else {
            Some(expand_home(cwd_raw))
        };
        if arg_bool(args, "run_in_background") {
            let shell_id = self.shells.spawn(command, cwd.as_deref())?;
            return Ok(ToolOutcome::ok(format!(
                "已在后台启动，shell_id={shell_id}。用 bashOutput 查看输出，killShell 停止。"
            ))
            .with_card(json!({"shell_id": shell_id, "command": command, "background": true})));
        }
        let timeout = arg_u64(args, "timeout_secs").unwrap_or(60).clamp(1, 600);
        let cancel = self
            .cancel
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let (output, code, aborted) = self
            .shells
            .run_foreground_session(
                command,
                cwd.as_deref(),
                timeout,
                cancel.as_deref(),
                &self.session_key(),
            )
            .await?;
        let mut text = output;
        if text.trim().is_empty() {
            text = "（无输出）\n".to_string();
        }
        if aborted {
            let cancelled = cancel
                .as_ref()
                .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst));
            if cancelled {
                text.push_str("\n（已停止生成，前台命令已终止）");
            } else {
                text.push_str(&format!(
                    "\n（命令超时 {timeout} 秒，已停止；长任务请用 run_in_background=true）"
                ));
            }
            return Ok(ToolOutcome::error(text)
                .with_card(json!({"command": command, "exit_code": code, "timed_out": true})));
        }
        let card = json!({"command": command, "exit_code": code});
        if code == Some(0) {
            Ok(ToolOutcome::ok(text).with_card(card))
        } else {
            text.push_str(&format!(
                "\n（退出码 {}）",
                code.map(|c| c.to_string()).unwrap_or_else(|| "被信号杀死".into())
            ));
            Ok(ToolOutcome::error(text).with_card(card))
        }
    }

    fn bash_output(&self, args: &Value) -> Result<ToolOutcome, String> {
        let shell_id = arg_str(args, "shell_id").trim();
        if shell_id.is_empty() {
            return Err("bashOutput 缺少 shell_id".to_string());
        }
        let (command, output, running, code, elapsed) = self.shells.output(shell_id)?;
        let tail: String = {
            let chars: Vec<char> = output.chars().collect();
            if chars.len() > 100_000 {
                chars[chars.len() - 100_000..].iter().collect()
            } else {
                output
            }
        };
        let status = if running {
            format!("运行中（已 {elapsed} 秒）")
        } else {
            format!(
                "已结束（退出码 {}，共 {elapsed} 秒）",
                code.map(|c| c.to_string()).unwrap_or_else(|| "被信号杀死".into())
            )
        };
        Ok(ToolOutcome::ok(format!(
            "命令: {command}\n状态: {status}\n输出:\n{}",
            if tail.trim().is_empty() { "（暂无输出）" } else { &tail }
        ))
        .with_card(json!({
            "shell_id": shell_id, "running": running, "exit_code": code,
            "spill_path": self.shells.spill_path(shell_id)
                .map(|p| p.display().to_string()),
        })))
    }

    fn kill_shell(&self, args: &Value) -> Result<ToolOutcome, String> {
        let shell_id = arg_str(args, "shell_id").trim();
        if shell_id.is_empty() {
            return Err("killShell 缺少 shell_id".to_string());
        }
        if self.shells.kill(shell_id)? {
            Ok(ToolOutcome::ok(format!("已停止 Shell {shell_id}")))
        } else {
            Ok(ToolOutcome::ok(format!("Shell {shell_id} 已经结束，无需停止")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_dispatch_chart_todo_bash() {
        let tools = LocalTools::default();
        let out = tools
            .execute(
                "render_chart",
                &json!({"title": "销量", "labels": ["a"], "series": [{"name": "s", "data": [1]}]}),
            )
            .await
            .unwrap();
        assert!(matches!(out.events[0], AgentEvent::Chart { .. }));
        assert!(tools
            .execute("render_chart", &json!({"title": "x"}))
            .await
            .is_err());

        let out = tools
            .execute(
                "todo_write",
                &json!({"todos": [
                    {"content": "查数据", "status": "completed"},
                    {"content": "画图", "status": "in_progress"},
                ]}),
            )
            .await
            .unwrap();
        assert!(out.content.contains("1/2"), "{}", out.content);
        assert!(matches!(out.events[0], AgentEvent::Todo { .. }));
        assert!(tools
            .execute("todo_write", &json!({"todos": [{"content": "x", "status": "bogus"}]}))
            .await
            .is_err());

        let out = tools
            .execute("bash", &json!({"command": "echo local-bash-ok"}))
            .await
            .unwrap();
        assert!(out.content.contains("local-bash-ok"));
        let out = tools
            .execute("bash", &json!({"command": "echo bg-ok; sleep 5", "run_in_background": true}))
            .await
            .unwrap();
        let shell_id = out.card.unwrap()["shell_id"].as_str().unwrap().to_string();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let out = tools
            .execute("bashOutput", &json!({"shell_id": shell_id}))
            .await
            .unwrap();
        assert!(out.content.contains("bg-ok"), "{}", out.content);
        assert!(out.content.contains("运行中"), "{}", out.content);
        tools
            .execute("killShell", &json!({"shell_id": shell_id}))
            .await
            .unwrap();
    }
}
