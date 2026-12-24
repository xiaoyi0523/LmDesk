use super::*;

#[derive(Serialize)]
pub struct UpdateInfo {
    pub message: String,
    pub has_update: bool,
    pub url: Option<String>,
    pub current_version: String,
    pub latest_version: String,
    pub channel: String,
    pub prerelease: bool,
    pub notes: String,
    /// 与当前安装形态匹配的资产下载地址（deb/AppImage/msi/dmg），无则 None。
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
    /// 当前安装形态：deb / appimage / macos / windows / linux-other。
    pub install_kind: String,
    /// 发布 tag（如 v0.2.0-beta.1），beta 通道拼 manifest 地址用。
    pub tag: String,
}

/// 识别安装形态（审计四-14）：AppImage 环境变量、dpkg 记录、平台。
pub(crate) fn install_kind() -> &'static str {
    if std::env::var_os("APPIMAGE").is_some() {
        return "appimage";
    }
    #[cfg(target_os = "macos")]
    return "macos";
    #[cfg(windows)]
    return "windows";
    #[cfg(target_os = "linux")]
    {
        let dpkg = std::process::Command::new("dpkg-query")
            .args(["-W", "-f=${Status}", "lmdesk"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("install ok installed"))
            .unwrap_or(false);
        if dpkg { return "deb"; }
        "linux-other"
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    "other"
}

/// 从 release assets 里挑与安装形态匹配的包。
pub(crate) fn pick_update_asset(release: &serde_json::Value, kind: &str) -> (Option<String>, Option<String>) {
    let Some(assets) = release.get("assets").and_then(|a| a.as_array()) else {
        return (None, None);
    };
    let exts: &[&str] = match kind {
        "deb" => &[".deb"],
        "appimage" => &[".AppImage"],
        "macos" => &[".dmg"],
        "windows" => &[".msi", "-setup.exe", ".exe"],
        _ => &[".AppImage", ".deb"],
    };
    for ext in exts {
        for asset in assets {
            let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name.ends_with(ext) {
                return (
                    asset.get("browser_download_url").and_then(|u| u.as_str()).map(str::to_string),
                    Some(name.to_string()),
                );
            }
        }
    }
    (None, None)
}

/// 版本号解析：`v1.2.3-beta.1` -> ([1,2,3], Some("beta.1"))。
pub(crate) fn parse_version(raw: &str) -> Option<(Vec<u64>, Option<String>)> {
    let raw = raw.trim().trim_start_matches(['v', 'V']);
    if raw.is_empty() {
        return None;
    }
    let (core, pre) = match raw.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (raw, None),
    };
    let mut parts = Vec::new();
    for seg in core.split('.') {
        parts.push(seg.parse::<u64>().ok()?);
    }
    if parts.is_empty() {
        return None;
    }
    Some((parts, pre))
}

/// remote 是否比 current 新（核心版本优先；同核心时正式版 > 预发布版）。
pub(crate) fn version_newer(remote: &str, current: &str) -> bool {
    let (Some((r, r_pre)), Some((c, c_pre))) = (parse_version(remote), parse_version(current))
    else {
        return false;
    };
    let len = r.len().max(c.len());
    for i in 0..len {
        let (rv, cv) = (
            r.get(i).copied().unwrap_or(0),
            c.get(i).copied().unwrap_or(0),
        );
        if rv != cv {
            return rv > cv;
        }
    }
    match (r_pre, c_pre) {
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(a), Some(b)) => a > b,
        (None, None) => false,
    }
}

/// 由一条 GitHub release JSON 组装检查结果（纯函数，便于单测）。
pub(crate) fn update_info_from_release(channel_label: &str, release: &serde_json::Value) -> UpdateInfo {
    let current = env!("CARGO_PKG_VERSION");
    let tag = release.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    let url = release.get("html_url").and_then(|v| v.as_str()).map(str::to_string);
    let kind = install_kind();
    let (asset_url, asset_name) = pick_update_asset(release, kind);
    let base = |message: String, has_update: bool| UpdateInfo {
        message,
        has_update,
        url: url.clone(),
        current_version: current.to_string(),
        latest_version: tag.trim_start_matches('v').to_string(),
        channel: channel_label.to_string(),
        prerelease: release.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false),
        notes: release.get("body").and_then(|v| v.as_str()).unwrap_or("").chars().take(4000).collect(),
        asset_url: asset_url.clone(),
        asset_name: asset_name.clone(),
        install_kind: kind.to_string(),
        tag: tag.to_string(),
    };
    if tag.is_empty() || parse_version(tag).is_none() {
        return base(format!("{channel_label}：最新发布版本信息不完整（当前 v{current}）"), false);
    }
    if version_newer(tag, current) {
        base(format!("{channel_label}：发现新版本 {tag}（当前 v{current}）"), true)
    } else if version_newer(current, tag) {
        // 当前高于该通道最新（如预发布切回正式）：明确不降级
        base(format!("{channel_label}：当前 v{current} 已高于该通道最新 {tag}，不降级"), false)
    } else {
        base(format!("{channel_label}：已是最新版本（当前 v{current}，最新 {tag}）"), false)
    }
}

/// 按更新通道查 GitHub releases：稳定通道取 latest（不含预发布），
/// 测试通道取 releases 列表首个非草稿（含预发布）。网络失败如实报错并带通道。

// ---- 按通道下载安装（审计四-5/14）----
// stable 走 latest.json，beta 走该预发布 tag 下的 latest-beta.json；
// 签名校验由 updater 插件按 pubkey 做。deb 形态不走插件（面板引导包管理器）。
pub(super) static UPDATE_INSTALL_TASK: std::sync::Mutex<Option<tauri::async_runtime::JoinHandle<()>>> =
    std::sync::Mutex::new(None);

pub(crate) fn update_manifest_url(channel: &str, tag: &str) -> Result<String, String> {
    let beta = channel.contains("测试")
        || channel.eq_ignore_ascii_case("beta")
        || channel.eq_ignore_ascii_case("test");
    if beta {
        if tag.trim().is_empty() {
            return Err("测试通道缺少发布 tag，请先检查更新".into());
        }
        Ok(format!(
            "https://github.com/xiaoyi0523/LmDesk/releases/download/{}/latest-beta.json",
            tag.trim()
        ))
    } else {
        Ok("https://github.com/xiaoyi0523/LmDesk/releases/latest/download/latest.json".into())
    }
}

/// 下载并安装指定通道更新；进度经 update-progress 事件推送，可取消。
#[tauri::command]
pub(crate) async fn update_install_channel(
    app: tauri::AppHandle,
    channel: String,
    tag: String,
) -> Result<serde_json::Value, String> {
    use tauri::Emitter;
    use tauri_plugin_updater::UpdaterExt;
    if install_kind() == "deb" {
        return Err("deb 安装形态请下载 .deb 后用包管理器安装（sudo apt install ./文件.deb），不走应用内覆盖".into());
    }
    let url = update_manifest_url(&channel, &tag)?;
    let endpoint = url.parse().map_err(|e| format!("更新清单地址无效：{e}"))?;
    let updater = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("检查更新清单失败：{e}"))?
        .ok_or("该通道清单未提供可安装的新版本（可能已是最新）")?;
    let version = update.version.clone();
    let app2 = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut downloaded = 0usize;
        let app_progress = app2.clone();
        let result = update
            .download_and_install(
                move |chunk, total| {
                    downloaded += chunk;
                    let _ = app_progress.emit(
                        "update-progress",
                        serde_json::json!({"downloaded": downloaded, "total": total}),
                    );
                },
                || {},
            )
            .await;
        let _ = app2.emit(
            "update-install-done",
            match result {
                Ok(()) => serde_json::json!({"ok": true, "version": version}),
                Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}),
            },
        );
    });
    *UPDATE_INSTALL_TASK.lock().unwrap() = Some(task);
    Ok(serde_json::json!({"ok": true, "started": true}))
}

/// 取消进行中的更新下载（中止任务；已进入安装阶段时请勿取消）。
#[tauri::command]
pub(crate) fn update_install_cancel() -> serde_json::Value {
    if let Some(task) = UPDATE_INSTALL_TASK.lock().unwrap().take() {
        task.abort();
        serde_json::json!({"ok": true, "cancelled": true})
    } else {
        serde_json::json!({"ok": true, "cancelled": false})
    }
}

#[tauri::command]
pub(crate) async fn check_update(channel: String) -> Result<UpdateInfo, String> {
    let beta = channel.contains("测试") || channel.eq_ignore_ascii_case("beta") || channel.eq_ignore_ascii_case("test");
    let label = if channel.trim().is_empty() {
        if beta { "测试通道" } else { "稳定通道" }.to_string()
    } else {
        channel.trim().to_string()
    };
    let url = if beta {
        "https://api.github.com/repos/xiaoyi0523/LmDesk/releases?per_page=20"
    } else {
        "https://api.github.com/repos/xiaoyi0523/LmDesk/releases/latest"
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(format!("LmDesk/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("检查更新失败（{label}）：{e}"))?;
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("检查更新失败（{label}）：网络请求失败：{e}"))?;
    let status = resp.status();
    if status.as_u16() == 404 {
        // 仓库尚无发布（latest 无结果）：如实说明，不算网络失败
        return Ok(update_info_from_release(&label, &serde_json::json!({
            "html_url": "https://github.com/xiaoyi0523/LmDesk/releases"
        })));
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let snippet: String = body.chars().take(200).collect();
        return Err(format!(
            "检查更新失败（{label}）：GitHub 返回 {status}：{snippet}"
        ));
    }
    let data: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("检查更新失败（{label}）：响应解析失败：{e}"))?;
    if beta {
        let Some(list) = data.as_array() else {
            return Err(format!("检查更新失败（{label}）：响应格式不正确"));
        };
        match list
            .iter()
            .find(|r| r.get("draft").and_then(|d| d.as_bool()) != Some(true))
        {
            Some(release) => Ok(update_info_from_release(&label, release)),
            None => Ok(update_info_from_release(&label, &serde_json::json!({
                "html_url": "https://github.com/xiaoyi0523/LmDesk/releases"
            }))),
        }
    } else {
        Ok(update_info_from_release(&label, &data))
    }
}
