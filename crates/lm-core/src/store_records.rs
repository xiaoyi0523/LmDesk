use super::*;

impl AssetStore {
    // -- 查询历史 -----------------------------------------------------------

    /// 新增一条查询历史：`id` 为空时生成 UUID，`created_at` 为 0 时填
    /// 当前时间。`result_json` 超过 [`QUERY_HISTORY_RESULT_MAX_BYTES`]
    /// （256KB）时按字符边界截断并追加 [`QUERY_HISTORY_TRUNCATION_MARKER`]，
    /// 截断后总长不超过上限。返回落盘后的完整记录。
    pub fn history_add(&self, mut entry: QueryHistory) -> Result<QueryHistory> {
        if entry.id.trim().is_empty() {
            entry.id = uuid::Uuid::new_v4().to_string();
        }
        if entry.created_at == 0 {
            entry.created_at = now_secs();
        }
        entry.result_json = truncate_result_json(entry.result_json);
        self.conn.execute(
            &format!(
                "INSERT INTO query_history({HISTORY_COLUMNS}) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"
            ),
            params![
                entry.id,
                entry.asset_id,
                entry.asset_name,
                entry.kind,
                entry.sql,
                entry.result_json,
                entry.duration_ms,
                i64::from(entry.success),
                entry.error,
                i64::from(entry.favorite),
                entry.created_at,
            ],
        )?;
        Ok(entry)
    }

    /// 列出查询历史，按 `created_at` 倒序（同秒按插入顺序倒序）。
    ///
    /// - `search` 非空时对 sql / asset_name 做大小写不敏感的包含匹配；
    /// - `asset_id` 非空时只看该连接的历史；
    /// - `only_favorite` 为真时只看收藏；
    /// - `limit` 为 0 时取默认 200，上限 1000。
    /// 只回摘要（P04），不带 result_json 全文；详情走 history_get。
    pub fn history_list(
        &self,
        search: Option<&str>,
        asset_id: Option<&str>,
        only_favorite: bool,
        limit: usize,
    ) -> Result<Vec<QueryHistorySummary>> {
        let limit = if limit == 0 { 200 } else { limit.min(1000) };
        let mut sql = format!("SELECT {HISTORY_SUMMARY_COLUMNS} FROM query_history WHERE 1=1");
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        if only_favorite {
            sql.push_str(" AND favorite != 0");
        }
        if let Some(asset_id) = asset_id.map(str::trim).filter(|s| !s.is_empty()) {
            sql.push_str(" AND asset_id = ?");
            values.push(asset_id.to_string().into());
        }
        if let Some(term) = search.map(str::trim).filter(|s| !s.is_empty()) {
            let pattern = format!("%{}%", escape_like(&term.to_lowercase()));
            sql.push_str(
                " AND (sql LIKE ? ESCAPE '\\' OR asset_name LIKE ? ESCAPE '\\')",
            );
            values.push(pattern.clone().into());
            values.push(pattern.into());
        }
        sql.push_str(" ORDER BY created_at DESC, rowid DESC LIMIT ?");
        values.push((limit as i64).into());
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), history_summary_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 按 ID 取一条完整历史（含 result_json），列表展开时懒加载（P04）。
    pub fn history_get(&self, id: &str) -> Result<Option<QueryHistory>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {HISTORY_COLUMNS} FROM query_history WHERE id = ?1"),
                params![id],
                history_row,
            )
            .optional()?)
    }

    /// 分页查询历史（审计四-16）：offset/limit + 总数 + 时间范围筛选，
    /// 不再只能看最新 200 条。返回 (本页记录, 符合条件总数)。
    pub fn history_page(
        &self,
        search: Option<&str>,
        asset_id: Option<&str>,
        only_favorite: bool,
        from_ts: Option<i64>,
        to_ts: Option<i64>,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<QueryHistorySummary>, i64)> {
        let limit = if limit == 0 { 100 } else { limit.min(500) };
        let mut where_sql = String::from(" WHERE 1=1");
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        if only_favorite {
            where_sql.push_str(" AND favorite != 0");
        }
        if let Some(asset_id) = asset_id.map(str::trim).filter(|s| !s.is_empty()) {
            where_sql.push_str(" AND asset_id = ?");
            values.push(asset_id.to_string().into());
        }
        if let Some(term) = search.map(str::trim).filter(|s| !s.is_empty()) {
            let pattern = format!("%{}%", escape_like(&term.to_lowercase()));
            where_sql.push_str(
                " AND (sql LIKE ? ESCAPE '\\' OR asset_name LIKE ? ESCAPE '\\')",
            );
            values.push(pattern.clone().into());
            values.push(pattern.into());
        }
        if let Some(from) = from_ts.filter(|v| *v > 0) {
            where_sql.push_str(" AND created_at >= ?");
            values.push(from.into());
        }
        if let Some(to) = to_ts.filter(|v| *v > 0) {
            where_sql.push_str(" AND created_at <= ?");
            values.push(to.into());
        }
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM query_history{where_sql}"),
            rusqlite::params_from_iter(values.iter().cloned()),
            |r| r.get(0),
        )?;
        let sql = format!(
            "SELECT {HISTORY_SUMMARY_COLUMNS} FROM query_history{where_sql} \
             ORDER BY created_at DESC, rowid DESC LIMIT ? OFFSET ?"
        );
        values.push((limit as i64).into());
        values.push((offset as i64).into());
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), history_summary_row)?;
        Ok((rows.collect::<std::result::Result<_, _>>()?, total))
    }

    /// 批量删除查询历史，返回删除条数。
    pub fn history_delete_many(&self, ids: &[String]) -> Result<usize> {
        let mut n = 0;
        for id in ids {
            n += self
                .conn
                .execute("DELETE FROM query_history WHERE id = ?1", params![id])?;
        }
        Ok(n)
    }

    /// 删除一条查询历史，返回是否确实删掉了一条。
    pub fn history_delete(&self, id: &str) -> Result<bool> {
        let affected = self
            .conn
            .execute("DELETE FROM query_history WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    /// 清空查询历史，返回删除条数。`keep_favorites` 为真时保留收藏记录。
    pub fn history_clear(&self, keep_favorites: bool) -> Result<usize> {
        let affected = if keep_favorites {
            self.conn
                .execute("DELETE FROM query_history WHERE favorite = 0", [])?
        } else {
            self.conn.execute("DELETE FROM query_history", [])?
        };
        Ok(affected)
    }

    /// 设置一条查询历史的收藏状态，返回记录是否存在。
    pub fn history_set_favorite(&self, id: &str, favorite: bool) -> Result<bool> {
        let affected = self.conn.execute(
            "UPDATE query_history SET favorite = ?2 WHERE id = ?1",
            params![id, i64::from(favorite)],
        )?;
        Ok(affected > 0)
    }

    /// 按保留天数清理过期查询历史，返回删除条数。
    ///
    /// - `retention_days` 为 `None` 或 `<= 0`：永久保留，不清理（返回 0）；
    /// - `Some(days)`：删除 `created_at < now - days * 86400` 的记录；
    ///   **收藏记录豁免**，无论多旧都不会被清理。
    pub fn history_cleanup(&self, retention_days: Option<i64>) -> Result<usize> {
        let days = match retention_days {
            Some(days) if days > 0 => days,
            _ => return Ok(0),
        };
        let cutoff = now_secs().saturating_sub(days.saturating_mul(86_400));
        let affected = self.conn.execute(
            "DELETE FROM query_history WHERE created_at < ?1 AND favorite = 0",
            params![cutoff],
        )?;
        Ok(affected)
    }

    /// 低频版过期清理（P04）：距上次清理不足 6 小时直接跳过，
    /// 查询热路径调用本方法，不再每次查询都扫表删除。
    /// 手动「立即清理」仍走 history_cleanup 强制执行。
    pub fn history_cleanup_maybe(&self, retention_days: Option<i64>) -> Result<usize> {
        const INTERVAL_SECS: i64 = 6 * 3600;
        if !matches!(retention_days, Some(days) if days > 0) {
            return Ok(0);
        }
        let now = now_secs();
        let last = self
            .setting_get("query_history_last_cleanup_at")?
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(0);
        if now - last < INTERVAL_SECS {
            return Ok(0);
        }
        let removed = self.history_cleanup(retention_days)?;
        let _ = self.setting_set("query_history_last_cleanup_at", &now.to_string());
        Ok(removed)
    }

    // -- 连接健康检查 -------------------------------------------------------

    /// 记录一次连接健康检查结果（按 `asset_id` 覆盖更新），返回落盘记录。
    ///
    /// `online` 为真时 `status = "online"` 且 `last_success_at` 更新为
    /// 当前时间；为假时 `status = "offline"`，`last_success_at` 保留
    /// 上一次成功的时间（从未成功过则仍为 `None`）。
    /// `checked_at` 始终刷新为当前时间。`asset_id` 为空返回
    /// [`CoreError::Invalid`]。
    pub fn health_record(
        &self,
        asset_id: &str,
        online: bool,
        latency_ms: Option<i64>,
        error: Option<&str>,
    ) -> Result<AssetHealth> {
        if asset_id.trim().is_empty() {
            return Err(CoreError::Invalid("asset_id 不能为空".to_string()));
        }
        let now = now_secs();
        let status = if online { "online" } else { "offline" };
        self.conn.execute(
            &format!(
                "INSERT INTO asset_health({HEALTH_COLUMNS}) \
                 VALUES(?1,?2,?3,?4,?5,?6) \
                 ON CONFLICT(asset_id) DO UPDATE SET \
                 status = excluded.status, \
                 latency_ms = excluded.latency_ms, \
                 error = excluded.error, \
                 checked_at = excluded.checked_at, \
                 last_success_at = COALESCE(excluded.last_success_at, \
                                            asset_health.last_success_at)"
            ),
            params![
                asset_id,
                status,
                latency_ms,
                error,
                now,
                online.then_some(now),
            ],
        )?;
        // 刚写入，必然存在
        Ok(self
            .health_get(asset_id)?
            .expect("health_record 写入后应能读回"))
    }

    /// 列出全部连接的健康检查记录，按最近检查时间倒序、asset_id 升序。
    pub fn health_list(&self) -> Result<Vec<AssetHealth>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {HEALTH_COLUMNS} FROM asset_health \
             ORDER BY checked_at DESC, asset_id ASC"
        ))?;
        let rows = stmt.query_map([], health_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 取一条连接的健康检查记录，从未检查过返回 `None`。
    pub fn health_get(&self, asset_id: &str) -> Result<Option<AssetHealth>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {HEALTH_COLUMNS} FROM asset_health WHERE asset_id = ?1"
                ),
                params![asset_id],
                health_row,
            )
            .optional()?)
    }

    /// 读一条设置，不存在返回 `None`。
    pub fn setting_get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// 写一条设置（存在则覆盖）。
    pub fn setting_set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// 把连接库一致性备份到 `dest`（SQLite `VACUUM INTO`，含未落盘的
    /// journal 内容，不怕备份途中有人写库）。`dest` 父目录不存在时自动
    /// 创建；`dest` 已存在时报错，不覆盖已有备份。
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        Self::prepare_backup_dest(dest)?;
        let dest_str = dest.to_str().ok_or_else(|| {
            CoreError::Invalid(format!("备份路径不是有效 UTF-8: {}", dest.display()))
        })?;
        self.conn.execute("VACUUM INTO ?1", params![dest_str])?;
        Ok(())
    }

    /// B11: 未解锁时也对库文件做 `VACUUM INTO` 一致性快照（含 WAL），
    /// 校验新文件可读后才算成功；勿只复制主文件以免漏掉未合并提交。
    pub fn backup_file_to(src: &Path, dest: &Path) -> Result<()> {
        if !src.exists() {
            return Err(CoreError::Invalid(format!(
                "连接库文件不存在: {}",
                src.display()
            )));
        }
        Self::prepare_backup_dest(dest)?;
        let dest_str = dest.to_str().ok_or_else(|| {
            CoreError::Invalid(format!("备份路径不是有效 UTF-8: {}", dest.display()))
        })?;
        let conn = Connection::open(src)?;
        let _ = conn.execute_batch("PRAGMA busy_timeout=5000;");
        conn.execute("VACUUM INTO ?1", params![dest_str])?;
        // 校验新备份可读
        let verify = Connection::open(dest)?;
        let _: i64 = verify.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
        Ok(())
    }

    fn prepare_backup_dest(dest: &Path) -> Result<()> {
        if dest.exists() {
            return Err(CoreError::Invalid(format!(
                "备份文件已存在，不覆盖: {}",
                dest.display()
            )));
        }
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        Ok(())
    }

    /// 按保留份数清理目录里的 assets-backup-*.db（新到旧保留 keep 份），返回删除数。
    pub fn prune_backups(dir: &Path, keep: usize) -> Result<usize> {
        let keep = keep.max(1);
        let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with("assets-backup-") && name.ends_with(".db") {
                    let modified = e.metadata().and_then(|m| m.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    files.push((modified, e.path()));
                }
            }
        }
        files.sort_by(|a, b| b.0.cmp(&a.0));
        let mut removed = 0;
        for (_, path) in files.into_iter().skip(keep) {
            if std::fs::remove_file(&path).is_ok() { removed += 1; }
        }
        Ok(removed)
    }

    /// 删除一条设置，返回是否确实删掉了一条。
    pub fn setting_delete(&self, key: &str) -> Result<bool> {
        let affected = self
            .conn
            .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(affected > 0)
    }

    /// 按前缀删除设置（清理旧版明文残留，如 setting:ai-model/ 下的旧 API Key 行）。
    pub fn setting_delete_prefix(&self, prefix: &str) -> Result<usize> {
        let pattern = format!("{}%", prefix.replace('%', "\\%").replace('_', "\\_"));
        let affected = self.conn.execute(
            "DELETE FROM settings WHERE key LIKE ?1 ESCAPE '\\'",
            params![pattern],
        )?;
        Ok(affected)
    }

    /// 写一条敏感设置（如 AI 模型配置 JSON，内含 API 密钥）：
    /// 用主密钥 cipher（AES-256-GCM）加密后以 `enc:` 前缀存 settings 表，
    /// 明文绝不落盘。
    pub fn secret_setting_set(&self, key: &str, value: &str) -> Result<()> {
        let encoded = format!("enc:{}", encrypt_with(&self.cipher, value)?);
        self.setting_set(key, &encoded)
    }

    /// 读一条敏感设置并解密；不存在返回 `None`。
    /// 值不是 `enc:` 前缀说明不是本方法写入的（或数据损坏），明确报错，
    /// 不把疑似明文当密钥返回。
    pub fn secret_setting_get(&self, key: &str) -> Result<Option<String>> {
        let Some(raw) = self.setting_get(key)? else {
            return Ok(None);
        };
        let encoded = raw.strip_prefix("enc:").ok_or_else(|| {
            CoreError::Invalid(format!("敏感设置 {key} 格式不正确（缺少 enc: 前缀）"))
        })?;
        Ok(Some(decrypt_with(&self.cipher, encoded)?))
    }

}
