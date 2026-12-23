use super::*;

#[test]
fn sync_kind_check_all() {
// 13 种数据源同类型放行
for kind in [
    AssetKind::Mysql, AssetKind::Postgres, AssetKind::Sqlite, AssetKind::Redis,
    AssetKind::Duckdb, AssetKind::SqlServer, AssetKind::Mongo, AssetKind::Clickhouse,
    AssetKind::Elasticsearch, AssetKind::Cassandra, AssetKind::Doris,
    AssetKind::Starrocks, AssetKind::Tdengine,
] {
    let a = Asset::new("a", kind);
    let b = Asset::new("b", kind);
    assert_eq!(sync_kind_check(&a, &b).unwrap(), (kind.as_str(), kind.as_str()));
}
// 跨类型放行（类型映射矩阵管线），返回两边 kind
assert_eq!(
    sync_kind_check(
        &Asset::new("a", AssetKind::Mysql),
        &Asset::new("b", AssetKind::Postgres),
    )
    .unwrap(),
    ("mysql", "postgres")
);
assert_eq!(
    sync_kind_check(
        &Asset::new("a", AssetKind::Sqlite),
        &Asset::new("b", AssetKind::Redis),
    )
    .unwrap(),
    ("sqlite", "redis")
);
// 非数据库连接拒绝（源或目标任一侧）
for kind in [AssetKind::Docker, AssetKind::Ssh, AssetKind::Ftp, AssetKind::Telnet, AssetKind::Serial, AssetKind::LocalTerminal] {
    let err = sync_kind_check(&Asset::new("a", kind), &Asset::new("b", AssetKind::Mysql)).unwrap_err();
    assert!(err.contains("暂不支持"), "{kind}: {err}");
    let err = sync_kind_check(&Asset::new("a", AssetKind::Mysql), &Asset::new("b", kind)).unwrap_err();
    assert!(err.contains("暂不支持"), "{kind}: {err}");
}
}

#[test]
fn params_boundaries_more() {
// ssh_params：端口/私钥路径透传；缺用户名不报错（由 lm-ssh validate 拦）
let mut asset = Asset::new("h", AssetKind::Ssh);
asset.host = Some("jump.example.com".into());
asset.port = Some(2222);
asset.extra = serde_json::json!({ "private_key_path": "/home/u/.ssh/id_ed25519" });
let p = ssh_params(&asset).unwrap();
assert_eq!(p.port, 2222);
assert_eq!(p.private_key_path.as_deref(), Some("/home/u/.ssh/id_ed25519"));
assert_eq!(p.username, "");
assert!(p.password.is_none());
// ftp_params：自定义端口/账号/密码
let mut ftp = Asset::new("f", AssetKind::Ftp);
ftp.host = Some("ftp.example.com".into());
ftp.port = Some(2121);
ftp.username = Some("u".into());
ftp.password = Some("pw".into());
let p = ftp_params(&ftp).unwrap();
assert_eq!(p.port, 2121);
assert_eq!(p.username, "u");
assert_eq!(p.password, "pw");
// docker_params：无 host 默认本机 socket；ssh:// host 走 Ssh endpoint
let mut docker = Asset::new("d", AssetKind::Docker);
docker.host = None;
docker.port = None;
assert!(matches!(
    docker_params(&docker).endpoint,
    lm_docker::DockerEndpoint::UnixSocket { .. }
));
docker.host = Some("ssh://root@jump:2222".into());
assert!(matches!(
    docker_params(&docker).endpoint,
    lm_docker::DockerEndpoint::Ssh { .. }
));
// fnv1a 已知向量：空输入为 offset basis
assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
assert_ne!(fnv1a(b"a"), fnv1a(b"b"));
// store_path 在平台数据目录 LmDesk 下
assert!(store_path().ends_with("LmDesk/assets.db"), "{:?}", store_path());
}

#[test]
fn locked_state_commands_and_misc() {
use tauri::Manager as _;
let app = mock_app(app_state(None));
let state = app.state::<AppState>();
// 未解锁：所有走连接库的命令明确报错
assert!(asset_list(state.clone(), None).unwrap_err().contains("未解锁"));
assert!(setting_get(state.clone(), "k".into()).is_err());
assert!(setting_set(state.clone(), "k".into(), "v".into()).is_err());
assert!(asset_trash_list(state.clone()).is_err());
assert!(tunnel_list(state.clone()).is_err());
assert!(history_list(state.clone(), None, None, false, 10).is_err());
assert!(asset_health_list(state.clone()).is_err());
assert!(asset_export(state.clone(), None).is_err());
// 隧道状态：未运行
let status = tunnel_status_of(&state, "no-such-tunnel");
assert!(!status.running);
assert!(status.local_addr.is_none());
assert_eq!(status.stats.connections, 0);
let status = tunnel_stop(state.clone(), "no-such-tunnel".into()).unwrap();
assert!(!status.running);
// backup_now 参数校验（不触碰真实连接库路径的成功分支）
assert!(backup_now(state.clone(), "  ".into()).is_err());
let dir = temp_dir("backup-file");
let file = dir.join("not-a-dir");
std::fs::write(&file, b"x").unwrap();
assert!(backup_now(state.clone(), file.to_string_lossy().into_owned()).is_err());
let _ = std::fs::remove_dir_all(&dir);
// 无状态命令
let info = app_info();
assert_eq!(info.name, "LmDesk");
assert_eq!(info.shell, "Tauri 2");
assert!(!info.version.is_empty());
let drivers = driver_list();
assert_eq!(drivers.len(), 13);
assert!(drivers.iter().any(|d| d.kind == "mysql" && d.name == "MySQL"));
assert!(app_data_dir().unwrap().ends_with("LmDesk"));
let stats = storage_stats();
assert!(stats.data_dir_bytes >= stats.cache_bytes);
// 串口枚举不报错（无硬件时为空列表）
let _ = serial_ports().unwrap();
// 缓存失效：全部种类 + None + 空 id 都不 panic
for kind in AssetKind::ALL {
    evict_asset_caches(&state, "some-id", Some(kind));
}
evict_asset_caches(&state, "some-id", None);
evict_asset_caches(&state, "", None);
clear_connection_caches(&state);
}

#[test]
fn ai_model_and_preset_commands() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("ai-cmd");
let state = app.state::<AppState>();

// 模型配置：保存后列表不含密钥、has_api_key 为真
assert!(ai_models_list(state.clone()).unwrap().is_empty());
let saved = ai_model_save(
    state.clone(),
    ModelConfigInput {
        id: String::new(),
        name: "我的模型".into(),
        base_url: "https://api.example.com/v1".into(),
        api_key: Some("sk-cmd-secret-1".into()),
        model: "gpt-x".into(),
        temperature: Some(0.5),
        max_tokens: Some(2048),
        stream: true,
        context_window: Some(64000),
        custom_headers: vec![CustomHeaderInput {
            name: "X-Token".into(),
            value: Some("header-secret-1".into()),
        }],
        proxy: Some("http://user:proxy-secret-1@127.0.0.1:7890".into()),
        proxy_clear: false,
    },
)
.unwrap();
assert!(!saved.id.is_empty());
assert!(saved.has_api_key);
let list = ai_models_list(state.clone()).unwrap();
assert_eq!(list.len(), 1);
let json = serde_json::to_string(&list).unwrap();
assert!(!json.contains("sk-cmd-secret-1"), "列表不能带密钥: {json}");
assert!(!json.contains("header-secret-1"), "列表不能带请求头值: {json}");
assert!(!json.contains("proxy-secret-1"), "列表不能带代理密码: {json}");
assert_eq!(list[0].custom_header_names, vec!["X-Token"]);
assert_eq!(list[0].proxy_display, "http://127.0.0.1:7890");
assert_eq!(list[0].context_window, Some(64000));

// 编辑时 api_key 留空保留旧密钥；落盘为加密设置、无明文
let edited = ai_model_save(
    state.clone(),
    ModelConfigInput {
        id: saved.id.clone(),
        name: "改名".into(),
        base_url: "https://api.example.com/v1".into(),
        api_key: None,
        model: "gpt-y".into(),
        temperature: None,
        max_tokens: None,
        stream: false,
        context_window: Some(64000),
        // 请求头值与代理留空 = 保留已存秘密
        custom_headers: vec![CustomHeaderInput {
            name: "X-Token".into(),
            value: None,
        }],
        proxy: None,
        proxy_clear: false,
    },
)
.unwrap();
assert!(edited.has_api_key, "留空应保留旧密钥");
assert_eq!(edited.model, "gpt-y");
{
    let guard = state.store.lock().unwrap();
    let store = guard.as_ref().unwrap();
    let raw = store.setting_get("ai_models").unwrap().unwrap();
    assert!(raw.starts_with("enc:"), "{raw}");
    assert!(!raw.contains("sk-cmd-secret-1"));
    let loaded = ai_models_load(store).unwrap();
    assert_eq!(loaded[0].api_key, "sk-cmd-secret-1");
    assert_eq!(loaded[0].custom_headers[0].value, "header-secret-1");
    assert!(loaded[0].proxy.contains("proxy-secret-1"));
}
assert!(ai_model_delete(state.clone(), saved.id.clone()).unwrap());
assert!(!ai_model_delete(state.clone(), saved.id).unwrap());
assert!(ai_models_list(state.clone()).unwrap().is_empty());

// 预设：内置 7 条、不可删；自定义可增删；重置恢复
let presets = ai_presets_list(state.clone()).unwrap();
assert_eq!(presets.len(), 7);
assert!(presets.iter().all(|p| p.builtin));
assert!(ai_preset_delete(state.clone(), "builtin-general".into()).is_err());
let custom = ai_preset_save(
    state.clone(),
    PromptPreset {
        id: String::new(),
        name: "自定义".into(),
        scene: "general".into(),
        system_prompt: "你是自定义助手".into(),
        extra: serde_json::json!({}),
        builtin: false,
    },
)
.unwrap();
assert!(!custom.id.is_empty() && !custom.builtin);
assert_eq!(ai_presets_list(state.clone()).unwrap().len(), 8);
assert!(ai_preset_delete(state.clone(), custom.id).unwrap());
// 编辑内置预设后重置恢复；重置时自定义预设必须保留（不整表删除）
let mut edited_builtin = presets[0].clone();
edited_builtin.system_prompt = "被改过的".into();
ai_preset_save(state.clone(), edited_builtin).unwrap();
let kept = ai_preset_save(
    state.clone(),
    PromptPreset {
        id: String::new(),
        name: "重置要保留".into(),
        scene: "general".into(),
        system_prompt: "自定义内容".into(),
        extra: serde_json::json!({}),
        builtin: false,
    },
)
.unwrap();
let reset = ai_presets_reset(state.clone()).unwrap();
assert_eq!(reset.len(), 8, "7 内置 + 1 自定义");
assert_ne!(reset[0].system_prompt, "被改过的");
let kept_after = reset.iter().find(|p| p.id == kept.id).expect("自定义预设被误删");
assert_eq!(kept_after.system_prompt, "自定义内容");
assert!(!kept_after.builtin);
// 重置结果已落盘，再读仍在
assert_eq!(ai_presets_list(state.clone()).unwrap().len(), 8);

// 会话命令往返
let session = ai_session_create(state.clone(), "未命名会话".into(), None).unwrap();
ai_message_append(
    state.clone(),
    session.id.clone(),
    "user".into(),
    "你好".into(),
    None,
    None,
    None,
    None,
)
.unwrap();
ai_message_append(
    state.clone(),
    session.id.clone(),
    "assistant".into(),
    "你好，有什么可以帮你".into(),
    Some("先打招呼".into()),
    None,
    Some(AiUsageInput {
        prompt_tokens: 10,
        completion_tokens: 5,
        total_tokens: 15,
    }),
    None,
)
.unwrap();
let msgs = ai_messages_list(state.clone(), session.id.clone()).unwrap();
assert_eq!(msgs.len(), 2);
assert_eq!(msgs[1].reasoning_content, "先打招呼");
assert_eq!(msgs[1].total_tokens, Some(15));
// 标题自动定 + model 更新可恢复，usage 聚合进会话列表
assert!(ai_session_update(state.clone(), session.id.clone(), None, Some("m1".into())).unwrap());
let sessions = ai_sessions_list(state.clone()).unwrap();
assert_eq!(sessions[0].title, "你好");
assert_eq!(sessions[0].model_id.as_deref(), Some("m1"));
assert_eq!(sessions[0].total_tokens, 15);
assert_eq!(ai_sessions_list(state.clone()).unwrap().len(), 1);
assert!(ai_session_delete(state.clone(), session.id).unwrap());

// MCP 状态：未启动
let status = ai_mcp_status(state.clone()).unwrap();
assert!(!status.running && status.port.is_none());
let status = ai_mcp_stop(state.clone()).unwrap();
assert!(!status.running);

let _ = std::fs::remove_dir_all(&dir);
}

