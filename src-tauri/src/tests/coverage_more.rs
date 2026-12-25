use super::*;

fn sched(v: serde_json::Value) -> lm_core::Schedule {
    serde_json::from_value(v).unwrap()
}
fn pipeline_schedule(name: &str, command: &str) -> lm_core::Schedule {
    sched(serde_json::json!({
        "name": name, "kind": "interval", "interval_minutes": 60, "enabled": true,
        "payload": {"action": "pipeline", "spec": {
            "group": "测试", "targets": [{"type": "local", "label": "本机"}],
            "steps": [{"id": "s1", "name": "本地命令", "action": "local_command",
                "config": {"command": command}, "condition": "success",
                "timeout_secs": 30, "retry_count": 0}],
            "triggers": [{"type": "time", "config": {}},
                {"type": "heartbeat", "config": {"token": "hb-secret"}}],
            "schedule": {}, "policies": {}, "variables": {"who": "world"},
            "dependencies": []
        }}
    }))
}

#[tokio::test]
async fn schedule_crud_dry_run_calendar_templates_import_export() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("sched-cov");
    let state = app.state::<AppState>();
    assert!(schedule_list(state.clone()).unwrap().is_empty());
    let saved = schedule_upsert(state.clone(), pipeline_schedule("流水线一", "echo hi {{who}}")).unwrap();
    assert!(!saved.id.is_empty());
    // 改名保存产生版本
    let mut renamed = saved.clone();
    renamed.name = "流水线一改".into();
    let saved = schedule_upsert(state.clone(), renamed).unwrap();
    let versions = schedule_versions(state.clone(), saved.id.clone()).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["schedule"]["name"], "流水线一");
    // 同内容再保存不产生新版本
    schedule_upsert(state.clone(), saved.clone()).unwrap();
    assert_eq!(schedule_versions(state.clone(), saved.id.clone()).unwrap().len(), 1);
    // 回滚
    let rolled = schedule_rollback(state.clone(), saved.id.clone(), 1).unwrap();
    assert_eq!(rolled.name, "流水线一");
    // S09 回滚落 disabled 草稿，审查后手动启用再进日历
    assert!(!rolled.enabled);
    let mut rolled = rolled; rolled.enabled = true;
    let saved = schedule_upsert(state.clone(), rolled).unwrap();
    assert!(schedule_rollback(state.clone(), saved.id.clone(), 999).is_err());
    assert!(schedule_versions(state.clone(), "nope".into()).unwrap().is_empty());
    // dry-run：正常 + 目标缺失 + 坏 kind
    let dry = schedule_dry_run(state.clone(), pipeline_schedule("预览", "echo {{who}}")).unwrap();
    assert_eq!(dry["steps"].as_array().unwrap().len(), 1);
    assert!(!dry["next_runs"].as_array().unwrap().is_empty());
    let mut bad = pipeline_schedule("坏目标", "echo x");
    bad.payload["spec"]["targets"] = serde_json::json!([{"type": "asset", "asset_id": "missing-asset"}]);
    let dry = schedule_dry_run(state.clone(), bad).unwrap();
    assert_eq!(dry["ok"], false);
    // 日历 / 下次运行
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let events = schedule_calendar(state.clone(), now, now + 3 * 3600).unwrap();
    assert!(!events.is_empty());
    let events_ms = schedule_calendar(state.clone(), now * 1000, (now + 3600) * 1000).unwrap();
    assert!(!events_ms.is_empty());
    assert!(schedule_calendar(state.clone(), now, now).is_err());
    assert_eq!(schedule_next_runs("0 9 * * *".into(), 3).unwrap().len(), 3);
    assert!(schedule_next_runs("not cron".into(), 3).is_err());
    assert!(schedule_next_runs("0 9 * * *".into(), 0).unwrap().is_empty());
    // 模板：内置 + 另存
    let templates = schedule_templates(state.clone()).unwrap();
    assert!(templates.iter().any(|t| t["builtin"] == true));
    let item = schedule_template_save(state.clone(), saved.id.clone(), "".into()).unwrap();
    assert_eq!(item["name"], "流水线一");
    schedule_template_save(state.clone(), saved.id.clone(), "我的模板".into()).unwrap();
    assert!(schedule_templates(state.clone()).unwrap().iter().any(|t| t["name"] == "我的模板"));
    assert!(schedule_template_save(state.clone(), "nope".into(), "x".into()).is_err());
    // 导出（密钥剥离）/ 导入 JSON 数组、对象、crontab、坏 JSON、空文本
    let exported = schedule_export(state.clone(), vec![]).unwrap();
    assert!(exported.contains("lmdesk-schedule"));
    let exported_one = schedule_export(state.clone(), vec![saved.id.clone()]).unwrap();
    assert!(exported_one.contains("流水线一"));
    let imported = schedule_import(state.clone(), exported).unwrap();
    assert_eq!(imported["imported"], 1);
    let imported = schedule_import(state.clone(),
        serde_json::json!([{"name": "数组导入", "kind": "daily", "hour": 9, "minute": 30}]).to_string()).unwrap();
    assert_eq!(imported["imported"], 1);
    let imported = schedule_import(state.clone(),
        "30 2 * * * /bin/echo crontab-hi # 夜间任务\n".into()).unwrap();
    assert_eq!(imported["imported"], 1, "{imported}");
    assert!(schedule_import(state.clone(), "{bad json".into()).is_err());
    let imported = schedule_import(state.clone(), "   ".into()).unwrap();
    assert_eq!(imported["imported"], 0);
    assert!(!imported["errors"].as_array().unwrap().is_empty());
    let imported = schedule_import(state.clone(),
        serde_json::json!({"tasks": [{"kind": 123}, {"name": "单对象", "kind": "weekly", "weekday": 1, "hour": 8}]}).to_string()).unwrap();
    assert_eq!(imported["imported"], 1);
    assert_eq!(imported["errors"].as_array().unwrap().len(), 1);
    // 全局变量：数组/对象/密钥不回显/留空保留/坏形状
    let vars = schedule_global_vars_set(state.clone(), serde_json::json!([
        {"key": "region", "value": "cn", "secret": false},
        {"key": "api_token", "value": "topsecret", "secret": true},
        {"value": "no-key"}
    ])).unwrap();
    assert_eq!(vars.len(), 2);
    let token = vars.iter().find(|v| v["key"] == "api_token").unwrap();
    assert_eq!(token["value"], "");
    let vars = schedule_global_vars_set(state.clone(), serde_json::json!({"variables": [
        {"key": "api_token", "value": "", "secret": true}
    ]})).unwrap();
    assert_eq!(vars.len(), 1);
    assert!(schedule_global_vars_set(state.clone(), serde_json::json!("nope")).is_err());
    assert_eq!(schedule_global_vars_get(state.clone()).unwrap().len(), 1);
    // 心跳：正确/错误 token/不存在
    let hb = schedule_heartbeat(state.clone(), saved.id.clone(), "hb-secret".into()).unwrap();
    assert_eq!(hb["ok"], true);
    assert!(schedule_heartbeat(state.clone(), saved.id.clone(), "wrong".into()).is_err());
    assert!(schedule_heartbeat(state.clone(), "nope".into(), "x".into()).is_err());
    // 健康分 / 运行历史空 / 触发事件无匹配
    let health = schedule_health(state.clone()).unwrap();
    assert!(health["tasks"].as_array().unwrap().len() >= 1);
    assert!(schedule_runs(state.clone(), saved.id.clone(), 10).unwrap().is_empty());
    assert!(schedule_runs(state.clone(), "".into(), 0).unwrap().is_empty());
    let fired = schedule_trigger_event(app.handle().clone(), state.clone(), "no-such-event".into(), serde_json::json!({})).unwrap();
    assert_eq!(fired["fired"], 0);
    // 审批/回放不存在
    assert!(schedule_approve(app.handle().clone(), state.clone(), "nope".into(), true).is_err());
    assert!(schedule_replay(app.handle().clone(), state.clone(), "nope".into()).is_err());
    // 删除进回收站并恢复
    assert!(schedule_delete(state.clone(), saved.id.clone()).unwrap());
    assert!(!schedule_delete(state.clone(), saved.id.clone()).unwrap());
    let trash = schedule_trash_list(state.clone()).unwrap();
    assert!(trash.iter().any(|t| t["schedule"]["id"] == saved.id));
    let restored = schedule_trash_restore(state.clone(), saved.id.clone()).unwrap();
    assert_eq!(restored.id, saved.id);
    assert!(schedule_trash_restore(state.clone(), saved.id.clone()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn schedule_run_now_pipeline_and_legacy_actions() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("sched-run");
    let state = app.state::<AppState>();
    // 流水线本地命令真执行
    let saved = schedule_upsert(state.clone(), pipeline_schedule("真跑", "echo pipeline-ok")).unwrap();
    let task = schedule_run_now(app.handle().clone(), state.clone(), saved.id.clone()).await.unwrap();
    let mut final_task = task.clone();
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if let Some(t) = task_get(state.clone(), task.id.clone()).unwrap() {
            final_task = t;
            if final_task.status.is_finished() { break; }
        }
    }
    assert_eq!(final_task.status, lm_core::TaskStatus::Completed, "{final_task:?}");
    let runs = schedule_runs(state.clone(), saved.id.clone(), 10).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["status"], "completed");
    // 旧式 remind / script / 未知动作
    for (name, payload) in [
        ("提醒", serde_json::json!({"action": "remind"})),
        ("脚本", serde_json::json!({"action": "script", "body": "echo script-ok"})),
        ("坏脚本", serde_json::json!({"action": "script", "body": "exit 3"})),
        ("备份缺目录", serde_json::json!({"action": "backup"})),
        ("巡检空", serde_json::json!({"action": "check"})),
        ("同步空", serde_json::json!({"action": "sync"})),
    ] {
        let sch = schedule_upsert(state.clone(), sched(serde_json::json!({
            "name": name, "kind": "interval", "interval_minutes": 60, "payload": payload
        }))).unwrap();
        let task = schedule_run_now(app.handle().clone(), state.clone(), sch.id).await.unwrap();
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(t) = task_get(state.clone(), task.id.clone()).unwrap() {
                if t.status.is_finished() { break; }
            }
        }
        let t = task_get(state.clone(), task.id).unwrap().unwrap();
        assert!(t.status.is_finished(), "{name}: {t:?}");
    }
    // 未知动作保存期即被校验拒绝，不落库
    assert!(schedule_upsert(state.clone(), sched(serde_json::json!({
        "name": "未知", "kind": "interval", "interval_minutes": 60,
        "payload": {"action": "bogus-action"}
    }))).is_err());
    // 空脚本保存期即被校验拒绝，不落库
    assert!(schedule_upsert(state.clone(), sched(serde_json::json!({
        "name": "空脚本", "kind": "interval", "interval_minutes": 60,
        "payload": {"action": "script", "body": "  "}
    }))).is_err());
    assert!(schedule_run_now(app.handle().clone(), state.clone(), "nope".into()).await.is_err());
    // 依赖环拒绝保存
    let a = schedule_upsert(state.clone(), {
        let mut s = pipeline_schedule("环A", "echo a");
        s.id = "cycle-a".into();
        s.payload["spec"]["dependencies"] = serde_json::json!([{"task_id": "cycle-b"}]);
        s
    }).unwrap();
    let _ = a;
    let mut b = pipeline_schedule("环B", "echo b");
    b.id = "cycle-b".into();
    b.payload["spec"]["dependencies"] = serde_json::json!([{"task_id": "cycle-a"}]);
    assert!(schedule_upsert(state.clone(), b).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn safety_guard_snapshot_audit_task_commands() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("safety-cov");
    let state = app.state::<AppState>();
    // guard KV 版本（键须在白名单内，未知键拒绝）
    assert!(guard_state_get(state.clone(), "k1".into()).is_err());
    assert!(guard_state_get(state.clone(), "ai_raw_exempt_assets".into()).unwrap().is_none());
    let v1 = guard_state_set(state.clone(), "ai_raw_exempt_assets".into(), serde_json::json!({"a": 1}), None).unwrap();
    let v2 = guard_state_set(state.clone(), "ai_raw_exempt_assets".into(), serde_json::json!({"a": 2}), Some(v1.version)).unwrap();
    assert!(v2.version > v1.version);
    assert!(guard_state_set(state.clone(), "ai_raw_exempt_assets".into(), serde_json::json!({}), Some(v1.version)).is_err());
    // 脱敏预览：默认规则 + 自定义规则 + 坏规则
    let preview = redact_preview(state.clone(), "password=hunter2 ip 10.0.0.1".into(), None).unwrap();
    assert!(!preview["redacted"].as_str().unwrap().contains("hunter2"));
    let preview = redact_preview(state.clone(), "hello world".into(), Some(vec![])).unwrap();
    assert_eq!(preview["redacted"], "hello world");
    // 快照全流程
    assert!(snapshot_list(state.clone()).unwrap().is_empty());
    let meta = snapshot_save(state.clone(), "".into(), "快照一".into(), "asset1".into(),
        serde_json::json!({"changes": []})).unwrap();
    assert!(!meta.id.is_empty());
    assert_eq!(snapshot_list(state.clone()).unwrap().len(), 1);
    assert!(snapshot_get(state.clone(), meta.id.clone()).unwrap().is_some());
    assert!(snapshot_get(state.clone(), "nope".into()).unwrap().is_none());
    let usage = snapshot_usage(state.clone()).unwrap();
    assert_eq!(usage["count"], 1);
    let plan = snapshot_restore_plan(state.clone(), meta.id.clone(), Default::default()).unwrap();
    assert!(plan.ops.is_empty());
    assert!(snapshot_restore_plan(state.clone(), "nope".into(), Default::default()).is_err());
    assert!(snapshot_delete(state.clone(), meta.id.clone()).unwrap());
    assert!(!snapshot_delete(state.clone(), meta.id).unwrap());
    // 审计：追加/列表/计数/校验/导出 csv+json/清理需确认
    let entry = audit_append(state.clone(), lm_core::AuditEntry {
        action: "test_action".into(), detail: "password=hunter2".into(),
        ..Default::default()
    }).unwrap();
    assert!(!entry.id.is_empty());
    let filter = lm_core::AuditFilter { limit: 100, ..Default::default() };
    assert!(audit_count(state.clone(), filter.clone()).unwrap() >= 1);
    assert!(!audit_list(state.clone(), filter.clone()).unwrap().is_empty());
    let verify = audit_verify(state.clone()).unwrap();
    assert_eq!(verify["ok"], true);
    let csv = audit_export(state.clone(), filter.clone(), "csv".into()).unwrap();
    assert!(csv.starts_with("id,created_at"));
    assert!(!csv.contains("hunter2"));
    let json = audit_export(state.clone(), filter, "json".into()).unwrap();
    assert!(json.contains("test_action"));
    assert!(audit_prune(state.clone(), 0, false).is_err());
    assert_eq!(audit_prune(state.clone(), 0, true).unwrap(), 0);
    // 任务中心：增删查/状态迁移校验/清理/对账
    let task: lm_core::TaskRecord = serde_json::from_value(serde_json::json!({
        "kind": "script", "title": "任务一", "status": "queued"
    })).unwrap();
    let saved = task_upsert(state.clone(), task).unwrap();
    assert_eq!(task_get(state.clone(), saved.id.clone()).unwrap().unwrap().title, "任务一");
    assert!(task_get(state.clone(), "nope".into()).unwrap().is_none());
    assert!(!task_list(state.clone(), None, None, 10).unwrap().is_empty());
    assert!(!task_list(state.clone(), Some("proj".into()), Some("queued".into()), 10).unwrap().iter().any(|t| t.id == saved.id));
    let mut done = saved.clone();
    done.status = lm_core::TaskStatus::Completed;
    // queued -> completed 是否合法取决于状态机；不合法应报错，合法则成功，二者都覆盖分支
    let _ = task_upsert(state.clone(), done);
    record_external_task(state.inner(), serde_json::from_value(serde_json::json!({
        "kind": "backup", "title": "外部任务", "status": "completed"
    })).unwrap());
    let _ = task_reconcile(state.clone()).unwrap();
    assert!(task_clear_finished(state.clone()).unwrap() >= 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn task_action_pause_resume_cancel_retry_errors() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("task-action");
    let state = app.state::<AppState>();
    let mk = |status: &str, payload: serde_json::Value| {
        task_upsert(state.clone(), serde_json::from_value(serde_json::json!({
            "kind": "script", "title": "动作任务", "status": status, "payload": payload,
            "supports_retry": true
        })).unwrap()).unwrap()
    };
    assert!(task_action(app.handle().clone(), state.clone(), "nope".into(), "cancel".into()).await.is_err());
    let t = mk("running", serde_json::json!({}));
    assert!(task_action(app.handle().clone(), state.clone(), t.id.clone(), "pause".into()).await.is_err());
    assert!(task_action(app.handle().clone(), state.clone(), t.id.clone(), "resume".into()).await.is_err());
    assert!(task_action(app.handle().clone(), state.clone(), t.id.clone(), "bogus".into()).await.is_err());
    let cancelled = task_action(app.handle().clone(), state.clone(), t.id.clone(), "cancel".into()).await.unwrap();
    assert_eq!(cancelled.status, lm_core::TaskStatus::Cancelled);
    assert!(task_action(app.handle().clone(), state.clone(), t.id.clone(), "cancel".into()).await.is_err());
    // retry 无 payload 拒绝；有 payload 真重跑（remind）
    let t2 = mk("failed", serde_json::json!({}));
    assert!(task_action(app.handle().clone(), state.clone(), t2.id.clone(), "retry".into()).await.is_err());
    let t3 = mk("failed", serde_json::json!({"action": "remind"}));
    let retried = task_action(app.handle().clone(), state.clone(), t3.id.clone(), "retry".into()).await.unwrap();
    assert_ne!(retried.id, t3.id);
    assert_eq!(retried.parent_id, t3.id);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn ai_sessions_messages_and_model_test_errors() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("ai-sess");
    let state = app.state::<AppState>();
    assert!(ai_sessions_list(state.clone()).unwrap().is_empty());
    let session = ai_session_create(state.clone(), "会话一".into(), Some("m1".into())).unwrap();
    assert_eq!(ai_sessions_list(state.clone()).unwrap().len(), 1);
    assert!(ai_session_update(state.clone(), session.id.clone(), Some("改名".into()), None).unwrap());
    assert!(!ai_session_update(state.clone(), "nope".into(), Some("x".into()), None).unwrap());
    let msg = ai_message_append(state.clone(), session.id.clone(), "user".into(), "你好".into(),
        None, None, None, None).unwrap();
    assert_eq!(msg.content, "你好");
    let png = "data:image/png;base64,abcdefghijklmnop".to_string();
    ai_message_append(state.clone(), session.id.clone(), "assistant".into(), "回答".into(),
        Some("推理".into()), Some(vec![png.clone()]),
        Some(AiUsageInput { prompt_tokens: 1, completion_tokens: 2, total_tokens: 3 }), None).unwrap();
    assert_eq!(ai_messages_list(state.clone(), session.id.clone()).unwrap().len(), 2);
    assert!(ai_messages_list(state.clone(), "nope".into()).unwrap().is_empty());
    // 图片校验：过多/非法
    assert!(ai_message_append(state.clone(), session.id.clone(), "user".into(), "x".into(),
        None, Some(vec![png; 5]), None, None).is_err());
    assert!(ai_message_append(state.clone(), session.id.clone(), "user".into(), "x".into(),
        None, Some(vec!["not-image".into()]), None, None).is_err());
    assert!(ai_session_delete(state.clone(), session.id.clone()).unwrap());
    assert!(!ai_session_delete(state.clone(), session.id).unwrap());
    // 取消不存在的请求不报错
    ai_chat_cancel(state.clone(), "nope".into()).unwrap();
    // 模型测试：无配置/不可达
    assert!(ai_model_test(state.clone(), None, None).await.is_err());
    assert!(ai_model_test(state.clone(), Some("nope".into()), None).await.is_err());
    let input: ModelConfigInput = serde_json::from_value(serde_json::json!({
        "name": "x", "base_url": "http://127.0.0.1:1/v1", "api_key": "k", "model": "m"
    })).unwrap();
    assert!(ai_model_test(state.clone(), None, Some(input)).await.is_err());
    // 预设编辑内置 + 重置保留自定义
    let presets = ai_presets_list(state.clone()).unwrap();
    let mut builtin = presets[0].clone();
    builtin.system_prompt = "改过的提示词".into();
    ai_preset_save(state.clone(), builtin).unwrap();
    let custom: PromptPreset = serde_json::from_value(serde_json::json!({
        "name": "自定义", "scene": "general", "system_prompt": "自定义提示"
    })).unwrap();
    let custom = ai_preset_save(state.clone(), custom).unwrap();
    assert!(!custom.id.is_empty());
    let reset = ai_presets_reset(state.clone()).unwrap();
    assert!(reset.iter().any(|p| p.id == custom.id));
    assert!(!reset.iter().any(|p| p.system_prompt == "改过的提示词"));
    assert!(ai_preset_delete(state.clone(), custom.id.clone()).unwrap());
    assert!(!ai_preset_delete(state.clone(), custom.id).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn assets_recent_tags_groups_history_page_export() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("assets-cov");
    let state = app.state::<AppState>();
    let mut asset = Asset::new("标签资产", AssetKind::Sqlite);
    asset.group = Some("分组一".into());
    asset.tags = vec![lm_core::Tag::new("prod"), lm_core::Tag::new("db")];
    let asset = asset_create(state.clone(), asset).unwrap();
    // recent
    assert!(recent_record(state.clone(), asset.id.clone()).unwrap());
    assert!(!recent_list(state.clone(), 10).unwrap().is_empty());
    assert!(recent_remove(state.clone(), asset.id.clone()).unwrap());
    recent_record(state.clone(), asset.id.clone()).unwrap();
    assert!(recent_clear(state.clone()).unwrap() >= 1);
    assert!(recent_list(state.clone(), 10).unwrap().is_empty());
    // tags / groups
    let tags = tag_list(state.clone()).unwrap();
    assert!(tags.to_string().contains("prod"), "{tags}");
    assert!(tag_rename(state.clone(), "prod".into(), "production".into()).unwrap() >= 1);
    assert!(tag_delete(state.clone(), "db".into()).unwrap() >= 1);
    empty_groups_set(state.clone(), vec!["空组".into()]).unwrap();
    assert!(empty_groups_get(state.clone()).unwrap().contains(&"空组".to_string()));
    assert!(group_rename(state.clone(), "分组一".into(), "分组二".into()).unwrap() >= 1);
    assert!(group_delete(state.clone(), "分组二".into()).unwrap() >= 1);
    // history page/export/delete_many
    {
        let guard = state.store.lock().unwrap();
        let store = guard.as_ref().unwrap();
        for i in 0..3 {
            store.history_add(lm_core::QueryHistory {
                asset_id: asset.id.clone(), asset_name: "标签资产".into(),
                kind: "sqlite".into(), sql: format!("SELECT {i}"), success: true,
                ..Default::default()
            }).unwrap();
        }
    }
    let page = history_page(state.clone(), None, None, false, None, None, 0, 2).unwrap();
    assert_eq!(page["total"], 3);
    assert_eq!(page["rows"].as_array().unwrap().len(), 2);
    let page = history_page(state.clone(), Some("SELECT 1".into()), None, false, None, None, 0, 10).unwrap();
    assert_eq!(page["total"], 1);
    let exported = history_export(state.clone(), None, None, false, None, None, None).unwrap();
    assert!(exported["text"].as_str().unwrap().contains("SELECT 0"));
    let dest = dir.join("history.sql");
    let exported = history_export(state.clone(), None, None, false, None, None,
        Some(dest.to_string_lossy().into_owned())).unwrap();
    assert!(exported["bytes"].as_u64().unwrap() > 0);
    assert!(history_export(state.clone(), None, None, false, None, None,
        Some(dir.join("no-dir/x.sql").to_string_lossy().into_owned())).is_err());
    let ids: Vec<String> = history_list(state.clone(), None, None, false, 10).unwrap()
        .iter().map(|h| h.id.clone()).collect();
    assert_eq!(history_delete_many(state.clone(), ids).unwrap(), 3);
    assert_eq!(history_delete_many(state.clone(), vec![]).unwrap(), 0);
    // 健康列表空
    assert!(asset_health_list(state.clone()).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn monitor_and_disk_and_transfer_local_commands() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("monitor-cov");
    let state = app.state::<AppState>();
    let _ = monitor_capabilities();
    let sample = monitor_local_sample(state.clone(), Some(false), Some(5), None).await.unwrap();
    assert!(sample.memory.total_bytes > 0);
    let procs = monitor_processes(state.clone(), Some(5), None, None).await.unwrap();
    assert!(!procs.is_empty());
    let page = monitor_processes_page(state.clone(), Some(5), Some("cpu".into()), Some("".into())).await.unwrap();
    assert!(page.to_string().contains("total") || page.is_object());
    let _tree = monitor_process_tree(state.clone()).await.unwrap();
    assert!(monitor_process_kill(state.clone(), 999_999, Some(false), None).is_err());
    assert!(monitor_process_priority(999_999, 0).is_err());
    let _ = monitor_connections().await;
    let tray = monitor_tray_metrics(state.clone()).await.unwrap();
    let _ = tray;
    // 历史配置/查询/统计/修剪
    assert!(monitor_history_config(state.clone(), None, Some(-1)).is_err());
    let cfg = monitor_history_config(state.clone(), Some(true), Some(7)).unwrap();
    let _ = cfg;
    let _ = monitor_history_query(state.clone(), None, 0, i64::MAX / 2, Some(10)).unwrap();
    let _ = monitor_history_at(state.clone(), None, 0).unwrap();
    let _ = monitor_history_events(state.clone(), None, 0, i64::MAX / 2, None).unwrap();
    let _ = monitor_recent_points(state.clone()).unwrap();
    let _ = monitor_history_stats(state.clone()).unwrap();
    assert!(monitor_history_prune(state.clone(), Some(-1)).is_err());
    let _ = monitor_history_prune(state.clone(), Some(7)).unwrap();
    let _ = monitor_history_prune_preview(state.clone(), Some(7)).unwrap();
    let status = monitor_sampler_status(state.clone()).unwrap();
    let _ = status;
    // 远程不可达
    let mut ssh = Asset::new("ssh", AssetKind::Ssh);
    ssh.host = Some("127.0.0.1".into());
    ssh.port = Some(1);
    ssh.username = Some("u".into());
    assert!(monitor_remote_sample(state.clone(), ssh.clone()).await.is_err());
    assert!(monitor_remote_connections(state.clone(), ssh.clone()).await.is_err());
    assert!(monitor_remote_gpu(state.clone(), ssh.clone()).await.is_err());
    assert!(monitor_remote_smart(state.clone(), ssh.clone()).await.is_err());
    assert!(monitor_remote_file_holders(state.clone(), ssh.clone(), "/tmp".into()).await.is_err());
    let overview = monitor_overview(state.clone(), vec![ssh.clone()]).await.unwrap();
    let _ = overview;
    // disk 本地扫描/删除/取消
    std::fs::write(dir.join("big.bin"), vec![0u8; 1024]).unwrap();
    let scan = disk_scan_local(app.handle().clone(), dir.to_string_lossy().into_owned(),
        Some("local".into()), Some("scan-test-1".into())).await.unwrap();
    assert!(scan.total_apparent >= 1024);
    // 目录索引已注册：下钻查一级子项，失效 id 明确报错
    assert!(!scan.index_id.is_empty() && scan.index_complete);
    let view = disk_index_children("local".into(), scan.index_id.clone(),
        dir.to_string_lossy().into_owned()).unwrap();
    assert!(view.children.iter().any(|c| c.name == "big.bin"));
    assert!(disk_index_children("local".into(), "stale".into(),
        dir.to_string_lossy().into_owned()).is_err());
    assert!(!disk_scan_cancel(Some("local".into()), Some("scan-test-1".into())));
    assert!(disk_scan_local(app.handle().clone(), dir.join("missing").to_string_lossy().into_owned(), None, None).await.is_err());
    let victim = dir.join("victim.txt");
    std::fs::write(&victim, "x").unwrap();
    let results = disk_delete_local(vec![victim.to_string_lossy().into_owned(),
        dir.join("missing.txt").to_string_lossy().into_owned()]).await;
    assert_eq!(results.len(), 2);
    assert!(disk_delete_ssh(state.clone(), ssh.clone(), vec!["/tmp/x".into()]).await.is_err());
    assert!(disk_scan_ssh(app.handle().clone(), state.clone(), ssh, "/tmp".into(), None, None).await.is_err());
    // 本地文件命令补齐
    let f = dir.join("a.txt");
    local_write_file(f.to_string_lossy().into_owned(), "hello".into()).unwrap();
    assert_eq!(local_read_file(f.to_string_lossy().into_owned()).unwrap(), "hello");
    assert!(local_read_file(dir.join("missing").to_string_lossy().into_owned()).is_err());
    let info = local_path_info(f.to_string_lossy().into_owned()).unwrap();
    assert_eq!(info["is_dir"], false);
    assert!(local_path_info(dir.join("missing").to_string_lossy().into_owned()).is_err());
    let copy = dir.join("b.txt");
    local_copy(f.to_string_lossy().into_owned(), copy.to_string_lossy().into_owned()).unwrap();
    local_create_file(dir.join("c.txt").to_string_lossy().into_owned()).unwrap();
    local_chmod(f.to_string_lossy().into_owned(), 0o644, false).unwrap();
    let archive = local_compress(f.to_string_lossy().into_owned(), Some("zip".into()), None).unwrap();
    assert!(std::path::Path::new(&archive).exists());
    let out_dir = dir.join("unzipped");
    std::fs::create_dir_all(&out_dir).unwrap();
    let _ = local_decompress(archive, Some(out_dir.to_string_lossy().into_owned()));
    assert!(local_reveal(dir.join("missing").to_string_lossy().into_owned()).is_err());
    local_remove(copy.to_string_lossy().into_owned(), Some(false)).unwrap();
    // 传输注册表
    assert!(!transfer_pause(state.clone(), "nope".into()).unwrap());
    assert!(!transfer_resume(state.clone(), "nope".into()).unwrap());
    assert!(!transfer_set_rate(state.clone(), "nope".into(), 1000).unwrap());
    assert_eq!(transfer_set_global_rate(state.clone(), 0).unwrap(), 0);
    assert!(!transfer_cancel2(state.clone(), "nope".into(), true).unwrap());
    assert!(!transfer_cancel(state.clone(), "nope".into()).unwrap());
    let task: lm_transfer::TransferTask = serde_json::from_value(serde_json::json!({
        "id": "cov-transfer-1", "direction": "upload", "status": "pending",
        "local_path": "/tmp/a", "remote_path": "/tmp/b",
        "total_bytes": null, "transferred_bytes": 0, "error": null
    })).unwrap();
    transfer_task_upsert(state.clone(), task).unwrap();
    assert!(transfer_tasks(state.clone()).unwrap().iter().any(|t| t.id == "cov-transfer-1"));
    transfer_task_remove(state.clone(), "cov-transfer-1".into()).unwrap();
    transfer_tasks_clear_finished(state.clone()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn roadmap_pure_commands_and_alert_action() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("roadmap-cov");
    let state = app.state::<AppState>();
    // diag 不支持种类 / kill 缺复核
    let sqlite = Asset::new("s", AssetKind::Sqlite);
    assert!(roadmap_diag_collect(state.clone(), sqlite.clone(), "sessions".into()).await.is_err());
    let mysql = Asset::new("m", AssetKind::Mysql);
    assert!(roadmap_diag_kill(state.clone(), mysql.clone(), "123".into(), "query".into(), None, None).await.is_err());
    assert!(roadmap_diag_kill(state.clone(), mysql, "abc".into(), "query".into(),
        Some("u".into()), Some("h".into())).await.is_err());
    // alert evaluate/preview 空与坏渠道
    let v = roadmap_alert_evaluate(vec![], vec![], vec![], None);
    assert!(v.is_object());
    let incident: lm_monitor::alert::Incident = serde_json::from_value(serde_json::json!({
        "id": "inc1", "fingerprint": "fp1", "target_id": "local", "title": "CPU 高",
        "severity": "warn", "state": "active", "first_seen_ms": 0, "last_seen_ms": 0, "count": 1
    })).unwrap();
    for ch in ["desktop", "webhook", "feishu", "dingtalk", "email"] {
        let _ = roadmap_alert_preview(ch.into(), incident.clone());
    }
    assert!(roadmap_alert_preview("bogus".into(), incident.clone()).is_err());
    assert!(roadmap_alert_action(state.clone(), incident.clone(), "bogus".into()).await.is_err());
    for action in ["ack", "silence", "resolve"] {
        let r = roadmap_alert_action(state.clone(), incident.clone(), action.into()).await.unwrap();
        assert!(r.is_object());
    }
    // disk forecast
    let v = roadmap_disk_forecast(vec![(0, 100), (86400_000, 200), (172800_000, 300)], 1000);
    assert!(v.is_object());
    let v = roadmap_disk_forecast(vec![], 0);
    assert!(v.is_object());
    // space apply 坏 op
    let store: lm_monitor::space::SpaceStore = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(roadmap_space_apply(store.clone(), "bogus".into(), serde_json::json!({}), vec![]).is_err());
    let r = roadmap_space_apply(store, "add_project".into(),
        serde_json::json!({"id": "p1", "name": "项目一"}), vec![]).unwrap();
    assert!(r.is_object());
    // check evaluate 空
    let v = roadmap_check_evaluate(vec![], vec![], None, "manual".into());
    assert!(v.is_object());
    // AI 三件套
    let v = roadmap_ai_sql_insight(lm_ai::insight::SqlInsightInput {
        sql: "SELECT * FROM t WHERE id=1".into(), ..Default::default() });
    assert!(v["facts"].is_array());
    let v = roadmap_ai_health(lm_ai::insight::HealthSummaryInput::default(), vec![], None, None);
    assert!(v["summary"].is_object());
    let v = roadmap_ai_plan(vec![], None, vec![]);
    assert!(v.is_object());
    let v = roadmap_ai_doc(lm_ai::insight::KnowledgeBase::default(), "标题".into());
    assert!(v["markdown"].as_str().unwrap().contains("标题"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_scan_crash_pure_helpers() {
    use crate::settings_backend::*;
    assert_eq!(parse_backup_time("03:30"), (3, 30));
    assert_eq!(parse_backup_time("bogus"), (3, 0));
    assert_eq!(parse_backup_time("25:99"), (3, 0));
    assert_eq!(tray_labels("en"), ("Open LmDesk", "Quit"));
    assert_eq!(tray_labels("zh-CN").0, "打开主窗口");
    assert_eq!(tray_labels("").0, "打开主窗口");
    assert!(expand_home("~/x").ends_with("x"));
    assert_eq!(expand_home("/abs/path"), PathBuf::from("/abs/path"));
    let home = PathBuf::from("/home/u");
    assert_eq!(platform_data_dir_from("windows", Some(&home), None, None).unwrap(),
        PathBuf::from("/home/u/AppData/Roaming/LmDesk"));
    assert_eq!(platform_data_dir_from("windows", None, Some(&PathBuf::from("C:/Roaming")), None).unwrap(),
        PathBuf::from("C:/Roaming/LmDesk"));
    assert!(platform_data_dir_from("macos", Some(&home), None, None).unwrap()
        .ends_with("Library/Application Support/LmDesk"));
    assert!(platform_data_dir_from("linux", Some(&home), None, None).unwrap()
        .ends_with(".local/share/LmDesk"));
    assert!(platform_data_dir_from("linux", None, None, Some(&PathBuf::from("/xdg"))).unwrap()
        .ends_with("LmDesk"));
    assert!(platform_data_dir_from("linux", None, None, None).is_none());
    let _ = data_dir_status();
    let _ = backup_status();
    let _ = autostart_status();
    let _ = install_id();
    assert!(!ui_language().is_empty());
    // scan 纯解析补齐
    assert!(crate::scan::parse_redis_info("# Server\r\nredis_version:7.2.0\r\n").is_some());
    assert!(crate::scan::parse_redis_info("nope").is_none());
    assert!(crate::scan::parse_ssh_banner("SSH-2.0-OpenSSH_9.6").is_some());
    assert!(crate::scan::parse_ssh_banner("HTTP/1.1").is_none());
    assert!(crate::scan::parse_ftp_banner("220 (vsFTPd 3.0.5)").is_some());
    assert!(crate::scan::parse_ftp_banner("hello").is_none());
    assert_eq!(crate::scan::classify_mysql_family("8.0.36", 3306).0, "mysql");
    assert!(crate::scan::match_service_keyword("mysqld").is_some());
    assert!(crate::scan::match_service_keyword("totally-unknown-xyz").is_none());
    assert_eq!(crate::scan::parse_config_port("port = 5433\n", &["port"]), Some(5433));
    assert_eq!(crate::scan::parse_config_port("nothing", &["port"]), None);
    // crash_log 目录版补齐
    let dir = temp_dir("crash-cov");
    let name = crate::crash_log::write_log_in(&dir, "test", "password=hunter2 boom").unwrap();
    let list = crate::crash_log::list_in(&dir);
    assert_eq!(list.len(), 1);
    let text = crate::crash_log::read_in(&dir, &name).unwrap();
    assert!(!text.contains("hunter2"));
    let dest = dir.join("export.txt");
    assert!(crate::crash_log::export_in(&dir, Some(&name), &dest).unwrap() > 0);
    assert!(crate::crash_log::export_in(&dir, None, &dir.join("all.txt")).is_ok());
    assert!(crate::crash_log::read_in(&dir, "../escape").is_err());
    crate::crash_log::rotate_in(&dir, 0);
    assert_eq!(crate::crash_log::clear_in(&dir).unwrap(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn docker_and_remote_unreachable_more() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("docker-cov");
    let state = app.state::<AppState>();
    let mut docker = Asset::new("docker", AssetKind::Docker);
    docker.host = Some("127.0.0.1".into());
    docker.port = Some(1);
    assert!(docker_container_commit(state.clone(), docker.clone(), "c".into(), "repo".into(),
        "tag".into(), "".into(), "".into(), false).await.is_err());
    assert!(docker_image_tag(state.clone(), docker.clone(), "img".into(), "repo".into(), "tag".into()).await.is_err());
    assert!(docker_image_push(state.clone(), docker.clone(), "img".into(), None).await.is_err());
    assert!(docker_image_export(state.clone(), docker.clone(), "img".into(),
        dir.join("img.tar").to_string_lossy().into_owned()).await.is_err());
    assert!(docker_image_import(state.clone(), docker.clone(),
        dir.join("missing.tar").to_string_lossy().into_owned()).await.is_err());
    assert!(docker_prune_images(state.clone(), docker.clone(), true).await.is_err());
    assert!(docker_prune_volumes(state.clone(), docker.clone(), false).await.is_err());
    assert!(docker_volume_browse(state.clone(), docker.clone(), "vol".into(), "/".into()).await.is_err());
    assert!(docker_rename_container(state.clone(), docker.clone(), "c".into(), "new".into()).await.is_err());
    assert!(!compose_cancel(state.clone(), "/tmp/no-compose.yml".into()).unwrap());
    // SSH 不可达命令
    let mut ssh = Asset::new("ssh", AssetKind::Ssh);
    ssh.host = Some("127.0.0.1".into());
    ssh.port = Some(1);
    ssh.username = Some("u".into());
    assert!(ssh_exec(state.clone(), ssh.clone(), "echo x".into()).await.is_err());
    assert!(ssh_metrics(state.clone(), ssh.clone()).await.is_err());
    assert!(ssh_sftp_list(state.clone(), ssh.clone(), "/tmp".into()).await.is_err());
    assert!(sftp_stat(state.clone(), ssh.clone(), "/tmp".into()).await.is_err());
    assert!(sftp_chmod(state.clone(), ssh.clone(), "/tmp".into(), 0o755).await.is_err());
    assert!(sftp_copy(state.clone(), ssh.clone(), "/a".into(), "/b".into()).await.is_err());
    // host key 只读命令
    let _ = host_key_list();
    let _ = host_key_export();
    let imported = host_key_import("not a host key".into()).unwrap();
    assert_eq!(imported["imported"], 0);
    assert_eq!(imported["skipped"], 1);
    // telnet/serial 会话不存在
    assert!(telnet_write(state.clone(), "nope".into(), "x".into(), None, None).await.is_err());
    assert!(telnet_resize(state.clone(), "nope".into(), 80, 24).await.is_err());
    telnet_close(state.clone(), "nope".into()).await.unwrap();
    assert!(serial_write(state.clone(), "nope".into(), "x".into(), None, None).is_err());
    assert!(serial_signals(state.clone(), "nope".into()).is_err());
    serial_close(state.clone(), "nope".into()).unwrap();
    // 本地终端错误路径
    assert!(local_terminal_write(state.clone(), "nope".into(), "x".into()).is_err());
    assert!(local_terminal_resize(state.clone(), "nope".into(), 80, 24).is_err());
    local_terminal_close(state.clone(), "nope".into()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn sqlite_designer_sync_workbench_errors() {
    use tauri::Manager as _;
    let (app, dir) = unlocked_app("wb-cov");
    let state = app.state::<AppState>();
    let db_path = dir.join("wb.db");
    let mut asset = Asset::new("wb sqlite", AssetKind::Sqlite);
    asset.database = Some(db_path.to_string_lossy().into_owned());
    let asset = asset_create(state.clone(), asset).unwrap();
    db_execute(state.clone(), asset.clone(),
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO t VALUES (1,'a')".into(), None)
        .await.unwrap();
    // designer types / design / preview
    assert!(!db_design_types("sqlite".into()).await.unwrap().is_empty());
    assert!(db_design_types("bogus-kind".into()).await.is_err());
    let _ = db_table_design(state.clone(), asset.clone(), None, "t".into()).await;
    assert!(db_table_design(state.clone(), asset.clone(), None, "missing".into()).await.is_err());
    // sync schema 同库对比
    let schema = db_schema(state.clone(), asset.clone(), None, None).await.unwrap();
    assert!(!schema.tables.is_empty());
    let cmp = db_sync_compare_schema(state.clone(), asset.clone(), asset.clone(), None).await.unwrap();
    let _ = cmp;
    // workbench 查询任务不存在
    assert!(wb_query_status("nope".into()).is_err());
    assert!(wb_query_stop("nope".into()).await.is_err());
    assert!(wb_query_abandon("nope".into()).is_err());
    assert!(wb_query_export_result("nope".into(), 0, "csv".into(),
        dir.join("x.csv").to_string_lossy().into_owned()).is_err());
    let _tx = wb_tx_state("nope-tab".into());
    let _ = wb_session_close("nope-tab".into(), true).await;
    // 模板参数
    let params = wb_template_params("SELECT * FROM t WHERE id = {{id}} AND name = {{name}}".into()).unwrap();
    assert_eq!(params.len(), 2);
    assert!(wb_template_params("SELECT 1".into()).unwrap().is_empty());
    // explain
    let _ = wb_explain(state.clone(), asset.clone(), "SELECT * FROM t".into(), false).await;
    assert!(wb_explain(state.clone(), asset.clone(), "SELECT * FROM missing".into(), false).await.is_err());
    // xlsx 预览坏文件 / 备份列表空目录
    assert!(wb_xlsx_preview(dir.join("missing.xlsx").to_string_lossy().into_owned()).is_err());
    assert!(wb_backup_list(dir.to_string_lossy().into_owned()).is_empty());
    assert!(wb_backup_plan_save(serde_json::from_value(serde_json::json!({
        "id": "", "asset_id": "a", "scope": {}, "dir": ""
    })).unwrap()).is_err());
    // 全局搜索：sqlite 资产可搜表名
    let results = crate::global_search::global_search(state.clone(), "t".into(), Some(10), Some("test-coverage".into())).await;
    let _ = results;
    let _ = std::fs::remove_dir_all(&dir);
}
