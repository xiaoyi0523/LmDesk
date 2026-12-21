//! 项目工作空间（路线图 SPACE01-04）：连接以 id 被多项目引用（不复制
//! 凭据）、删项目只移除关联、按项目恢复标签/草稿/布局（不自动重跑）、
//! 数据库-宿主机/容器-服务/备份-目标显式关联与慢查询跳转、项目内
//! 统一搜索与收藏。存储为可序列化结构，由应用层落盘（设置/连接库）。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created_at_ms: i64,
}

/// 项目对连接的引用：只存连接 id + 环境/角色，不存凭据副本。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectRef {
    pub project_id: String,
    pub asset_id: String,
    /// 生产 / 测试 / 开发 等环境名
    #[serde(default)]
    pub env: String,
    /// 主库 / 从库 / API 服务器 等角色
    #[serde(default)]
    pub role: String,
}

/// 连接摘要（由应用层从连接库现读现给，保证引用显示最新目标）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AssetSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub database: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResolvedRef {
    pub project_id: String,
    pub asset_id: String,
    pub env: String,
    pub role: String,
    /// 连接已被删除时为 None（引用保留并标注失效，不静默消失）
    pub asset: Option<AssetSummary>,
    /// 最新目标展示串，如 mysql://host:3306/db
    pub target_label: String,
}

// ---- SPACE02 会话恢复 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SavedTab {
    pub id: String,
    /// sql | terminal | docker | files | monitor
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub sql_draft: String,
    #[serde(default)]
    pub filter: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SavedSession {
    pub project_id: String,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active_tab_id: String,
    /// 终端布局描述（分屏结构 JSON 文本，原样恢复）
    #[serde(default)]
    pub terminal_layout: String,
    #[serde(default)]
    pub saved_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RestoreTab {
    pub tab: SavedTab,
    /// 连接仍存在可重连；已删除则只能看草稿
    pub reconnect_available: bool,
    /// 恒为 false：恢复不自动重跑任何命令/SQL
    pub auto_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RestorePlan {
    pub project_id: String,
    pub tabs: Vec<RestoreTab>,
    pub active_tab_id: String,
    pub terminal_layout: String,
}

// ---- SPACE03 显式关联 ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    DatabaseHost,
    ContainerService,
    BackupTarget,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Relation {
    pub kind: RelationKind,
    pub from_id: String,
    pub to_id: String,
    #[serde(default)]
    pub note: String,
}

/// 从慢查询跳转：同时间段主机指标窗口 + 关联容器日志入口。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JumpTargets {
    pub database_asset_id: String,
    pub host_asset_ids: Vec<String>,
    pub container_ids: Vec<String>,
    pub window_from_ms: i64,
    pub window_to_ms: i64,
}

// ---- SPACE04 搜索与收藏 ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Connection,
    Table,
    Script,
    Document,
    Task,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchItem {
    pub id: String,
    pub kind: SearchKind,
    pub title: String,
    pub project_id: String,
    pub project_name: String,
    #[serde(default)]
    pub env: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub keywords: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub item: SearchItem,
    pub score: i64,
    pub favorite: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SpaceStore {
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub refs: Vec<ProjectRef>,
    #[serde(default)]
    pub relations: Vec<Relation>,
    #[serde(default)]
    pub sessions: HashMap<String, SavedSession>,
    /// 收藏的常用操作/搜索项 id
    #[serde(default)]
    pub favorites: Vec<String>,
}

impl SpaceStore {
    pub fn add_project(&mut self, project: Project) -> Result<(), String> {
        if project.name.trim().is_empty() {
            return Err("项目名称不能为空".into());
        }
        if self.projects.iter().any(|p| p.id == project.id) {
            return Err(format!("项目 id 已存在：{}", project.id));
        }
        self.projects.push(project);
        Ok(())
    }

    /// SPACE01：同一连接可被多个项目引用；同项目内重复引用去重更新。
    pub fn link_asset(&mut self, r: ProjectRef) -> Result<(), String> {
        if !self.projects.iter().any(|p| p.id == r.project_id) {
            return Err(format!("项目不存在：{}", r.project_id));
        }
        if let Some(existing) = self
            .refs
            .iter_mut()
            .find(|x| x.project_id == r.project_id && x.asset_id == r.asset_id && x.env == r.env)
        {
            existing.role = r.role;
            return Ok(());
        }
        self.refs.push(r);
        Ok(())
    }

    pub fn unlink_asset(&mut self, project_id: &str, asset_id: &str, env: &str) {
        self.refs
            .retain(|r| !(r.project_id == project_id && r.asset_id == asset_id && r.env == env));
    }

    /// 删项目只移除关联与该项目会话，不删除原连接（连接不在本存储内）。
    pub fn delete_project(&mut self, project_id: &str) {
        self.projects.retain(|p| p.id != project_id);
        self.refs.retain(|r| r.project_id != project_id);
        self.sessions.remove(project_id);
    }

    /// 按当前连接清单解析引用：连接改名/改 host 后所有引用显示最新目标。
    pub fn resolve_refs(&self, project_id: &str, assets: &[AssetSummary]) -> Vec<ResolvedRef> {
        let by_id: HashMap<&str, &AssetSummary> = assets.iter().map(|a| (a.id.as_str(), a)).collect();
        self.refs
            .iter()
            .filter(|r| r.project_id == project_id)
            .map(|r| {
                let asset = by_id.get(r.asset_id.as_str()).map(|a| (*a).clone());
                let target_label = match &asset {
                    Some(a) => {
                        let host = a.host.clone().unwrap_or_default();
                        let port = a.port.map(|p| format!(":{p}")).unwrap_or_default();
                        let db = a.database.as_deref().map(|d| format!("/{d}")).unwrap_or_default();
                        if host.is_empty() {
                            format!("{}（{}）", a.name, a.kind)
                        } else {
                            format!("{}://{}{}{}", a.kind, host, port, db)
                        }
                    }
                    None => "连接已删除（引用失效）".into(),
                };
                ResolvedRef {
                    project_id: r.project_id.clone(),
                    asset_id: r.asset_id.clone(),
                    env: r.env.clone(),
                    role: r.role.clone(),
                    asset,
                    target_label,
                }
            })
            .collect()
    }

    pub fn save_session(&mut self, session: SavedSession) {
        self.sessions.insert(session.project_id.clone(), session);
    }

    /// SPACE02：恢复计划——草稿/筛选/布局原样带回，auto_run 恒 false，
    /// 连接已不存在的标签 reconnect_available=false（前端给重连/改绑入口）。
    pub fn restore_plan(&self, project_id: &str, assets: &[AssetSummary]) -> Option<RestorePlan> {
        let session = self.sessions.get(project_id)?;
        let ids: std::collections::HashSet<&str> = assets.iter().map(|a| a.id.as_str()).collect();
        Some(RestorePlan {
            project_id: project_id.into(),
            tabs: session
                .tabs
                .iter()
                .map(|t| RestoreTab {
                    reconnect_available: t.asset_id.is_empty() || ids.contains(t.asset_id.as_str()),
                    auto_run: false,
                    tab: t.clone(),
                })
                .collect(),
            active_tab_id: session.active_tab_id.clone(),
            terminal_layout: session.terminal_layout.clone(),
        })
    }

    pub fn add_relation(&mut self, rel: Relation) {
        if !self.relations.contains(&rel) {
            self.relations.push(rel);
        }
    }

    /// SPACE03：慢查询（数据库连接 + 时刻）→ 宿主机指标与容器日志跳转。
    pub fn jump_from_slow_query(&self, database_asset_id: &str, at_ms: i64, window_ms: i64) -> JumpTargets {
        let mut hosts = Vec::new();
        let mut containers = Vec::new();
        for rel in &self.relations {
            match rel.kind {
                RelationKind::DatabaseHost if rel.from_id == database_asset_id => {
                    hosts.push(rel.to_id.clone())
                }
                RelationKind::ContainerService
                    if rel.to_id == database_asset_id || hosts.contains(&rel.to_id) =>
                {
                    containers.push(rel.from_id.clone())
                }
                _ => {}
            }
        }
        // 容器关联宿主机时第二遍补齐（顺序无关）
        for rel in &self.relations {
            if rel.kind == RelationKind::ContainerService
                && hosts.contains(&rel.to_id)
                && !containers.contains(&rel.from_id)
            {
                containers.push(rel.from_id.clone());
            }
        }
        hosts.sort();
        hosts.dedup();
        containers.sort();
        containers.dedup();
        JumpTargets {
            database_asset_id: database_asset_id.into(),
            host_asset_ids: hosts,
            container_ids: containers,
            window_from_ms: at_ms - window_ms.max(0),
            window_to_ms: at_ms + window_ms.max(0),
        }
    }

    pub fn toggle_favorite(&mut self, item_id: &str) -> bool {
        if let Some(pos) = self.favorites.iter().position(|f| f == item_id) {
            self.favorites.remove(pos);
            false
        } else {
            self.favorites.push(item_id.into());
            true
        }
    }

    /// SPACE04：项目内（或全部项目）统一搜索，结果带项目与环境；
    /// 标题命中权重高于关键词，收藏置顶加权。
    pub fn search(&self, items: &[SearchItem], query: &str, project_id: Option<&str>) -> Vec<SearchHit> {
        let q = query.trim().to_lowercase();
        let mut hits: Vec<SearchHit> = items
            .iter()
            .filter(|i| project_id.map_or(true, |p| i.project_id == p))
            .filter_map(|i| {
                if q.is_empty() {
                    return Some((i.clone(), 0));
                }
                let title = i.title.to_lowercase();
                let mut score = 0i64;
                if title == q {
                    score += 100;
                } else if title.starts_with(&q) {
                    score += 60;
                } else if title.contains(&q) {
                    score += 40;
                }
                if i.keywords.to_lowercase().contains(&q) {
                    score += 15;
                }
                if i.env.to_lowercase().contains(&q) || i.project_name.to_lowercase().contains(&q) {
                    score += 10;
                }
                if score == 0 {
                    None
                } else {
                    Some((i.clone(), score))
                }
            })
            .map(|(item, score)| {
                let favorite = self.favorites.contains(&item.id);
                SearchHit { item, score: score + if favorite { 25 } else { 0 }, favorite }
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.item.title.cmp(&b.item.title)));
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(id: &str, host: &str) -> AssetSummary {
        AssetSummary {
            id: id.into(), name: format!("连接{id}"), kind: "mysql".into(),
            host: Some(host.into()), port: Some(3306), database: Some("app".into()),
        }
    }

    #[test]
    fn space01_multi_project_ref_delete_only_unlinks_latest_target() {
        let mut store = SpaceStore::default();
        store.add_project(Project { id: "p1".into(), name: "灵萌".into(), created_at_ms: 0 }).unwrap();
        store.add_project(Project { id: "p2".into(), name: "报表".into(), created_at_ms: 0 }).unwrap();
        let r = |p: &str| ProjectRef { project_id: p.into(), asset_id: "a1".into(), env: "生产".into(), role: "主库".into() };
        store.link_asset(r("p1")).unwrap();
        store.link_asset(r("p2")).unwrap();
        store.link_asset(r("p1")).unwrap(); // 去重
        assert_eq!(store.refs.len(), 2);
        // 连接改 host 后引用显示最新目标
        let resolved = store.resolve_refs("p1", &[asset("a1", "10.0.0.9")]);
        assert_eq!(resolved[0].target_label, "mysql://10.0.0.9:3306/app");
        // 删项目只移除关联，另一项目引用与连接本身不受影响
        store.delete_project("p1");
        assert_eq!(store.refs.len(), 1);
        assert_eq!(store.resolve_refs("p2", &[asset("a1", "10.0.0.9")]).len(), 1);
        // 连接被删：引用标注失效
        let gone = store.resolve_refs("p2", &[]);
        assert!(gone[0].asset.is_none());
        assert!(gone[0].target_label.contains("失效"));
    }

    #[test]
    fn space02_restore_never_auto_runs() {
        let mut store = SpaceStore::default();
        store.add_project(Project { id: "p1".into(), name: "灵萌".into(), created_at_ms: 0 }).unwrap();
        store.save_session(SavedSession {
            project_id: "p1".into(),
            tabs: vec![
                SavedTab { id: "t1".into(), kind: "sql".into(), title: "查询".into(),
                           asset_id: "a1".into(), sql_draft: "DELETE FROM t".into(), filter: "status=1".into() },
                SavedTab { id: "t2".into(), kind: "terminal".into(), title: "终端".into(),
                           asset_id: "gone".into(), sql_draft: String::new(), filter: String::new() },
            ],
            active_tab_id: "t1".into(),
            terminal_layout: "{\"split\":\"vertical\"}".into(),
            saved_at_ms: 1,
        });
        let plan = store.restore_plan("p1", &[asset("a1", "h")]).unwrap();
        assert!(plan.tabs.iter().all(|t| !t.auto_run), "恢复绝不自动重跑");
        assert_eq!(plan.tabs[0].tab.sql_draft, "DELETE FROM t");
        assert!(plan.tabs[0].reconnect_available);
        assert!(!plan.tabs[1].reconnect_available);
        assert_eq!(plan.terminal_layout, "{\"split\":\"vertical\"}");
    }

    #[test]
    fn space03_relations_and_slow_query_jump() {
        let mut store = SpaceStore::default();
        store.add_relation(Relation { kind: RelationKind::DatabaseHost, from_id: "db1".into(), to_id: "host1".into(), note: String::new() });
        store.add_relation(Relation { kind: RelationKind::ContainerService, from_id: "api-container".into(), to_id: "host1".into(), note: String::new() });
        store.add_relation(Relation { kind: RelationKind::BackupTarget, from_id: "backup1".into(), to_id: "db1".into(), note: String::new() });
        let jump = store.jump_from_slow_query("db1", 1_000_000, 300_000);
        assert_eq!(jump.host_asset_ids, vec!["host1"]);
        assert_eq!(jump.container_ids, vec!["api-container"]);
        assert_eq!((jump.window_from_ms, jump.window_to_ms), (700_000, 1_300_000));
    }

    #[test]
    fn space04_search_shows_project_env_and_favorites() {
        let mut store = SpaceStore::default();
        let item = |id: &str, kind, title: &str, env: &str| SearchItem {
            id: id.into(), kind, title: title.into(), project_id: "p1".into(),
            project_name: "灵萌".into(), env: env.into(), asset_id: "a1".into(), keywords: String::new(),
        };
        let items = vec![
            item("1", SearchKind::Connection, "生产主库", "生产"),
            item("2", SearchKind::Table, "orders", "生产"),
            item("3", SearchKind::Script, "orders 清理脚本", "测试"),
            item("4", SearchKind::Document, "部署说明", "生产"),
        ];
        let hits = store.search(&items, "orders", Some("p1"));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].item.id, "2", "标题精确命中优先");
        assert_eq!(hits[0].item.project_name, "灵萌");
        assert_eq!(hits[0].item.env, "生产");
        assert!(store.toggle_favorite("3"));
        let hits = store.search(&items, "orders", Some("p1"));
        assert!(hits.iter().find(|h| h.item.id == "3").unwrap().favorite);
        assert!(!store.toggle_favorite("3"));
        assert!(store.search(&items, "不存在", None).is_empty());
    }
}
