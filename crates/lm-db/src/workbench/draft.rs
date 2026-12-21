//! DB06 草稿自动保存与崩溃恢复：查询标签内容落盘（原子写），
//! 异常退出后可恢复并标明原连接；恢复只回填编辑器，绝不自动执行。

use super::*;
use std::path::{Path, PathBuf};

/// 一份查询草稿（对应一个查询标签）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryDraft {
    pub id: String,
    /// 原连接 id（恢复时标明；连接已删时前端提示另选）。
    pub asset_id: String,
    #[serde(default)]
    pub asset_name: String,
    #[serde(default)]
    pub kind: String,
    /// 标签目标库/schema。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(default)]
    pub title: String,
    pub sql: String,
    /// 光标位置（字符偏移）。
    #[serde(default)]
    pub cursor: usize,
    pub updated_at: i64,
    /// 是否有未保存到「保存查询」的修改（草稿本身即自动保存）。
    #[serde(default = "default_true")]
    pub dirty: bool,
}

fn default_true() -> bool {
    true
}

/// 草稿文件存储：一份草稿一个 JSON 文件，原子替换写；
/// 损坏文件改名 .bad 隔离而不是让恢复整体失败。
pub struct DraftStore {
    dir: PathBuf,
}

impl DraftStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        DraftStore { dir: dir.into() }
    }

    fn file_for(&self, id: &str) -> Result<PathBuf> {
        // id 只允许安全字符，防路径穿越
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DbError::Query(format!("草稿 id 不合法: {id:?}")));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    /// 保存（覆盖）草稿：写临时文件后 rename，崩溃不留半截文件。
    pub fn save(&self, draft: &QueryDraft) -> Result<()> {
        let path = self.file_for(&draft.id)?;
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| DbError::Other(format!("创建草稿目录失败: {e}")))?;
        let tmp = self.dir.join(format!(".{}.tmp", draft.id));
        let body = serde_json::to_string_pretty(draft)?;
        std::fs::write(&tmp, body).map_err(|e| DbError::Other(format!("写草稿失败: {e}")))?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            DbError::Other(format!("落盘草稿失败: {e}"))
        })
    }

    /// 列出全部草稿（新到旧）。损坏文件隔离为 .bad 并跳过。
    pub fn list(&self) -> Vec<QueryDraft> {
        let mut drafts = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return drafts;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            match std::fs::read_to_string(&path)
                .ok()
                .and_then(|body| serde_json::from_str::<QueryDraft>(&body).ok())
            {
                Some(draft) => drafts.push(draft),
                None => {
                    let bad = path.with_extension("json.bad");
                    let _ = std::fs::rename(&path, bad);
                }
            }
        }
        drafts.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        drafts
    }

    pub fn load(&self, id: &str) -> Result<Option<QueryDraft>> {
        let path = self.file_for(id)?;
        if !path.exists() {
            return Ok(None);
        }
        let body = std::fs::read_to_string(&path)
            .map_err(|e| DbError::Other(format!("读草稿失败: {e}")))?;
        Ok(Some(serde_json::from_str(&body)?))
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        let path = self.file_for(id)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| DbError::Other(format!("删草稿失败: {e}")))?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// 通用 JSON 集合落盘（筛选预设/片段/备份计划共用）：整表原子写。
pub fn save_json_collection<T: Serialize>(path: &Path, items: &[T]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| DbError::Other(format!("创建目录失败: {e}")))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(items)?)
        .map_err(|e| DbError::Other(format!("写文件失败: {e}")))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        DbError::Other(format!("落盘文件失败: {e}"))
    })
}

/// 读 JSON 集合：文件不存在返回空；损坏时隔离 .bad 并返回空（不崩）。
pub fn load_json_collection<T: for<'de> Deserialize<'de>>(path: &Path) -> Vec<T> {
    let Ok(body) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<T>>(&body) {
        Ok(items) => items,
        Err(_) => {
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Vec::new()
        }
    }
}
