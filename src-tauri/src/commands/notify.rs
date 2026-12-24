// 系统通知（Mac/Windows/Linux 原生）：统一走 tauri-plugin-notification。
// - 标题/正文/声音/图标（应用图标由系统按 bundle identifier 取）
// - 点击回应用：setup 时注册 on_action，点击后 show_main_window 并
//   emit system-notify-click（带 extra 里的跳转目标），前端定位页面；
//   Windows 仅 toast 在屏时报告点击（进操作中心后不再报告，插件限制）。
// - 权限：桌面端插件恒 Granted（系统级开关在系统设置里，应用内
//   无法读到被关状态）；发送失败如实报错，前端回退应用内 toast。
// - 正文先脱敏截断，密钥/身份证等不进系统通知中心。
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Runtime};
use tauri_plugin_notification::NotificationExt;

use super::app::show_main_window;

fn trunc(text: &str, max: usize) -> String {
    lm_core::guard::redact_str(text).chars().take(max).collect()
}

/// 注册点击回调（setup 调用一次）。通知须在注册之后发出才报告点击。
pub(crate) fn register_notify_click<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let _ = app.notification().on_action(move |performed| {
        if performed.action_id() == "dismiss" {
            return;
        }
        let target = performed
            .notification()
            .and_then(|n| n.extra().get("target").cloned())
            .unwrap_or(Value::Null);
        show_main_window(&handle);
        let _ = handle.emit("system-notify-click", json!({ "target": target }));
    });
}

pub(crate) struct SystemNotify<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub sound: bool,
    pub target: Value,
}

/// 发一条原生系统通知。sound=true 时带系统默认提示音
/// （macOS "default"、Windows 默认 toast 音，Linux 多数忽略）。
pub(crate) fn send_system_notification<R: Runtime>(
    app: &AppHandle<R>,
    n: &SystemNotify<'_>,
) -> Result<(), String> {
    let title = trunc(n.title, 120);
    let body = trunc(n.body, 500);
    let mut builder = app
        .notification()
        .builder()
        .title(if title.is_empty() { "LmDesk".into() } else { title })
        .body(body)
        .extra("target", n.target.clone());
    if n.sound {
        builder = builder.sound("default");
    }
    builder.show().map_err(|e| format!("系统通知发送失败：{e}"))
}

/// 前端统一入口：category/level 供前端分级已判定，后端只负责真发。
#[tauri::command]
pub(crate) fn system_notify_send<R: Runtime>(
    app: AppHandle<R>,
    title: String,
    body: String,
    sound: Option<bool>,
    target: Option<Value>,
) -> Result<Value, String> {
    send_system_notification(&app, &SystemNotify {
        title: &title,
        body: &body,
        sound: sound.unwrap_or(false),
        target: target.unwrap_or(Value::Null),
    })?;
    Ok(json!({ "sent": true, "permission": "granted" }))
}

/// 权限状态/申请：桌面端恒 granted；真被系统关掉时发送不报错也
/// 不显示，设置页引导用户去系统设置核对（文案明示，不假装能读）。
#[tauri::command]
pub(crate) fn system_notify_permission<R: Runtime>(
    app: AppHandle<R>,
    request: Option<bool>,
) -> Result<Value, String> {
    let state = if request.unwrap_or(false) {
        app.notification().request_permission()
    } else {
        app.notification().permission_state()
    }
    .map_err(|e| e.to_string())?;
    Ok(json!({ "permission": format!("{state:?}").to_lowercase() }))
}

#[cfg(test)]
mod tests {
    use super::trunc;

    #[test]
    fn notify_text_redacted_and_truncated() {
        let long = "x".repeat(600);
        assert_eq!(trunc(&long, 500).chars().count(), 500);
        // 校验位合法的身份证形态进通知前被脱敏
        let masked = trunc("证件 11010519491231002X 请核对", 500);
        assert!(!masked.contains("11010519491231002X"), "{masked}");
    }
}
