// 系统通知（Mac/Windows/Linux 原生）：统一走 tauri-plugin-notification。
// - 标题/正文/声音/图标（应用图标由系统按 bundle identifier 取）
// - 点击回应用：setup 时注册 on_action，点击后 show_main_window 并
//   emit system-notify-click（带 extra 里的跳转目标），前端定位页面；
//   Windows 仅 toast 在屏时报告点击（进操作中心后不再报告，插件限制）。
// - 权限：插件桌面端恒 Granted 读不到系统开关；macOS 改走
//   UNUserNotificationCenter 原生读授权状态，未决定时弹系统授权框，
//   已拒绝时自动打开系统设置通知页（定位到本应用），不让用户自己找；
//   Windows/Linux 仍走插件。发送失败如实报错，前端回退应用内 toast。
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

/// 权限状态/申请。返回 {permission, openedSettings}：
/// macOS 原生读授权状态（见 macos 模块），request=true 且已拒绝时
/// 自动打开系统设置通知页并置 openedSettings，前端据此提示；
/// 其余桌面平台插件恒 granted，openedSettings 恒 false。
#[tauri::command]
pub(crate) async fn system_notify_permission<R: Runtime>(
    app: AppHandle<R>,
    request: Option<bool>,
) -> Result<Value, String> {
    let request = request.unwrap_or(false);
    #[cfg(target_os = "macos")]
    {
        // dev 裸二进制无 bundle，UNUserNotificationCenter 会抛异常；
        // 开发态不查原生状态，按插件口径放行。
        if !tauri::is_dev() {
            let (permission, opened) =
                macos::permission(&app.config().identifier, request).await;
            return Ok(json!({
                "permission": permission, "openedSettings": opened,
            }));
        }
    }
    let state = if request {
        app.notification().request_permission()
    } else {
        app.notification().permission_state()
    }
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "permission": format!("{state:?}").to_lowercase(),
        "openedSettings": false,
    }))
}

/// macOS 通知设置页深链：直达本应用的通知开关（macOS 13+ 标识，
/// 旧系统回退旧偏好面板标识由 open_settings 兜底）。
#[cfg(any(target_os = "macos", test))]
fn macos_notify_settings_url(identifier: &str) -> String {
    format!(
        "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={identifier}"
    )
}

/// UNAuthorizationStatus 原始值 → 前端权限词：
/// 2 已授权 / 3 临时授权 / 4 短暂授权均可发；1 已拒绝；0 未决定。
#[cfg(any(target_os = "macos", test))]
fn macos_permission_word(status: isize) -> &'static str {
    match status {
        2..=4 => "granted",
        1 => "denied",
        _ => "prompt",
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ptr::NonNull;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use block2::RcBlock;
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNNotificationSettings, UNUserNotificationCenter,
    };
    use tokio::sync::oneshot;

    use super::{macos_notify_settings_url, macos_permission_word};

    /// 读当前授权状态原始值；回调不回（异常环境）超时返回 None。
    async fn authorization_status() -> Option<isize> {
        let (tx, rx) = oneshot::channel::<isize>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        // RcBlock 不是 Send：必须在 await 前 drop，否则 async 命令
        // future 不 Send，macOS 打包编译直接失败（0.1.9 实测）。
        // 系统会 copy completion handler，drop 本地 block 不影响回调。
        {
            let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
                // SAFETY: 系统回调期间 settings 指针有效，只读授权状态后即弃。
                let status = unsafe { settings.as_ref() }.authorizationStatus().0;
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(status);
                }
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .getNotificationSettingsWithCompletionHandler(&block);
        }
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .ok()
            .and_then(Result::ok)
    }

    /// 未决定时弹系统授权框；返回是否授权，回调超时按未授权处理。
    async fn request_authorization() -> bool {
        let (tx, rx) = oneshot::channel::<bool>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        // 同上：RcBlock 在 await 前 drop，系统 copy handler 不受影响。
        {
            let block = RcBlock::new(move |granted: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(granted.as_bool());
                }
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert
                        | UNAuthorizationOptions::Sound
                        | UNAuthorizationOptions::Badge,
                    &block,
                );
        }
        // 授权框等用户点选，给足时间；超时不假装授权。
        tokio::time::timeout(Duration::from_secs(120), rx)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false)
    }

    /// 自动打开系统设置通知页（定位本应用）；新标识打不开回退旧标识，
    /// 再不行打开通知总页。任一成功即 true。
    fn open_settings(identifier: &str) -> bool {
        let urls = [
            macos_notify_settings_url(identifier),
            format!(
                "x-apple.systempreferences:com.apple.preference.notifications?id={identifier}"
            ),
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
                .to_string(),
        ];
        urls.iter().any(|url| {
            std::process::Command::new("open")
                .arg(url)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
    }

    /// request=false 只读状态；request=true 时未决定弹授权框、
    /// 已拒绝（或读不到状态）自动开设置页。返回 (权限词, 是否已开设置页)。
    pub(super) async fn permission(identifier: &str, request: bool) -> (&'static str, bool) {
        let mut status = authorization_status().await;
        if request && status == Some(0) {
            // 未决定：先弹系统授权框，点完再读真实状态
            let _ = request_authorization().await;
            status = authorization_status().await;
        }
        let word = status.map(macos_permission_word).unwrap_or("denied");
        if request && word != "granted" {
            // 已拒绝/仍未决定/状态读不到：直接把设置页打开到本应用，
            // 不只提示用户自己去找。
            return (word, open_settings(identifier));
        }
        (word, false)
    }
}

#[cfg(test)]
mod tests {
    use super::{macos_notify_settings_url, macos_permission_word, trunc};

    #[test]
    fn notify_text_redacted_and_truncated() {
        let long = "x".repeat(600);
        assert_eq!(trunc(&long, 500).chars().count(), 500);
        // 校验位合法的身份证形态进通知前被脱敏
        let masked = trunc("证件 11010519491231002X 请核对", 500);
        assert!(!masked.contains("11010519491231002X"), "{masked}");
    }

    #[test]
    fn macos_permission_word_maps_status() {
        assert_eq!(macos_permission_word(0), "prompt");
        assert_eq!(macos_permission_word(1), "denied");
        assert_eq!(macos_permission_word(2), "granted");
        assert_eq!(macos_permission_word(3), "granted");
        assert_eq!(macos_permission_word(4), "granted");
    }

    #[test]
    fn macos_settings_url_targets_app() {
        assert_eq!(
            macos_notify_settings_url("app.lmdesk"),
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=app.lmdesk"
        );
    }
}
