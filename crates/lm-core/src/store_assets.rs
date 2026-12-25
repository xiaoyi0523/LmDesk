use super::*;

impl AssetStore {
    /// 打开（不存在则创建）位于 `path` 的连接库，并用主密码解锁。
    ///
    /// 首次创建时生成随机盐并写入密码校验器；之后打开会先校验主密码，
    /// 不正确时返回 [`CoreError::WrongPassword`]。`path` 为 `:memory:` 时
    /// 使用内存库。父目录不存在时会自动创建。
    pub fn open(path: &Path, master_password: &str) -> Result<Self> {
        if path.as_os_str() != ":memory:" {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
        }
        let conn = Connection::open(path)?;
        // 性能：WAL 减少写阻塞、NORMAL 同步在 WAL 下兼顾安全与速度、
        // 8MB 页缓存。内存库无 WAL 概念，journal_mode 会被忽略。
        let _ = conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; \
             PRAGMA cache_size=-8000; PRAGMA temp_store=MEMORY; \
             PRAGMA busy_timeout=5000;",
        );
        conn.execute_batch(SCHEMA)?;
        // ai_messages 后加列（usage/reasoning/图片）：旧库补列，新库已含
        {
            let mut stmt = conn.prepare("PRAGMA table_info(ai_messages)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<std::result::Result<_, _>>()?;
            for (col, ddl) in [
                ("reasoning_content", "TEXT NOT NULL DEFAULT ''"),
                ("images_json", "TEXT NOT NULL DEFAULT '[]'"),
                ("prompt_tokens", "INTEGER"),
                ("completion_tokens", "INTEGER"),
                ("total_tokens", "INTEGER"),
                ("tool_calls_json", "TEXT NOT NULL DEFAULT '[]'"),
            ] {
                if !cols.iter().any(|c| c == col) {
                    conn.execute_batch(&format!(
                        "ALTER TABLE ai_messages ADD COLUMN {col} {ddl};"
                    ))?;
                }
            }
        }

        let salt_b64: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![META_SALT],
                |row| row.get(0),
            )
            .optional()?;

        let (salt, is_new) = match salt_b64 {
            Some(encoded) => (
                BASE64
                    .decode(encoded.trim())
                    .map_err(|_| CoreError::Invalid("meta 中的盐损坏".to_string()))?,
                false,
            ),
            None => {
                let mut salt = vec![0u8; 16];
                OsRng.fill_bytes(&mut salt);
                (salt, true)
            }
        };
        let key = derive_key(master_password, &salt)?;

        if is_new {
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                params![META_SALT, BASE64.encode(&salt)],
            )?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                params!["kdf", "argon2id"],
            )?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                params!["schema_version", "1"],
            )?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                params![META_VERIFIER, encrypt_str(&key, VERIFIER_PLAINTEXT)?],
            )?;
        } else {
            let verifier: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = ?1",
                    params![META_VERIFIER],
                    |row| row.get(0),
                )
                .optional()?;
            match verifier {
                Some(encoded) => {
                    let plain = decrypt_str(&key, &encoded)
                        .map_err(|_| CoreError::WrongPassword)?;
                    if plain != VERIFIER_PLAINTEXT {
                        return Err(CoreError::WrongPassword);
                    }
                }
                None => {
                    return Err(CoreError::Invalid(
                        "连接库损坏：meta 中缺少密码校验器".to_string(),
                    ));
                }
            }
        }

        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
        Ok(AssetStore {
            conn,
            cipher,
            secrets_migration_done: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// 新建连接：`id` 为空时生成 UUID，时间戳为 0 时填当前时间。
    /// 返回落盘后的完整连接。id 与已有连接冲突时返回数据库错误。
    pub fn create(&self, mut asset: Asset) -> Result<Asset> {
        let now = now_secs();
        if asset.id.trim().is_empty() {
            asset.id = uuid::Uuid::new_v4().to_string();
        }
        if asset.created_at == 0 {
            asset.created_at = now;
        }
        if asset.updated_at == 0 {
            asset.updated_at = asset.created_at;
        }
        self.insert_row(&asset)?;
        Ok(asset)
    }

    /// 按 id 取一条未删除连接（已解密），不存在或已在回收站中返回 `None`。
    pub fn get(&self, id: &str) -> Result<Option<Asset>> {
        let row = self
            .conn
            .query_row(
                &format!(
                    "SELECT {ASSET_COLUMNS} FROM assets \
                     WHERE id = ?1 AND deleted_at IS NULL"
                ),
                params![id],
                raw_row,
            )
            .optional()?;
        row.map(|raw| self.decrypt_row(raw)).transpose()
    }

    /// 列出未删除连接，收藏置顶，其后按 `updated_at` 倒序、名称升序
    /// （`favorite DESC, updated_at DESC, name ASC`）。`search` 非空时对
    /// name / host / username / group / kind / tags（标签 JSON 文本，
    /// 含标签名与颜色）做大小写不敏感的包含匹配。
    pub fn list(&self, search: Option<&str>) -> Result<Vec<Asset>> {
        let term = search.map(str::trim).filter(|s| !s.is_empty());
        let mut stmt;
        let rows;
        let raw_rows: Vec<RawRow> = match term {
            Some(term) => {
                let pattern = format!("%{}%", escape_like(&term.to_lowercase()));
                // LIKE 对 ASCII 大小写不敏感（term 已小写），无需逐列 LOWER
                stmt = self.conn.prepare_cached(&format!(
                    "SELECT {ASSET_COLUMNS} FROM assets WHERE deleted_at IS NULL AND (\
                     name LIKE ?1 ESCAPE '\\' OR COALESCE(host,'') LIKE ?1 ESCAPE '\\' \
                     OR COALESCE(username,'') LIKE ?1 ESCAPE '\\' \
                     OR COALESCE(grp,'') LIKE ?1 ESCAPE '\\' \
                     OR kind LIKE ?1 ESCAPE '\\' \
                     OR tags LIKE ?1 ESCAPE '\\') \
                     ORDER BY favorite DESC, updated_at DESC, name ASC"
                ))?;
                rows = stmt.query_map(params![pattern], raw_row)?;
                rows.collect::<std::result::Result<_, _>>()?
            }
            None => {
                stmt = self.conn.prepare_cached(&format!(
                    "SELECT {ASSET_COLUMNS} FROM assets WHERE deleted_at IS NULL \
                     ORDER BY favorite DESC, updated_at DESC, name ASC"
                ))?;
                rows = stmt.query_map([], raw_row)?;
                rows.collect::<std::result::Result<_, _>>()?
            }
        };
        self.collect_assets(raw_rows)
    }

    /// 列出回收站中的连接（已解密），按删除时间倒序（最近删的在前）。
    pub fn trash_list(&self) -> Result<Vec<Asset>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ASSET_COLUMNS} FROM assets WHERE deleted_at IS NOT NULL \
             ORDER BY deleted_at DESC, updated_at DESC, name ASC"
        ))?;
        let rows = stmt.query_map([], raw_row)?;
        let raw_rows: Vec<RawRow> = rows.collect::<std::result::Result<_, _>>()?;
        self.collect_assets(raw_rows)
    }

    /// 更新已有连接（按 id 定位），`updated_at` 刷新为当前时间，
    /// `created_at` 以库中原值为准；`last_connected_at` 传 `None` 时保留原值。
    /// 连接不存在或已在回收站中时返回 [`CoreError::NotFound`]
    /// （传入的 `deleted_at` 被忽略，更新不改变删除状态）。
    pub fn update(&self, mut asset: Asset) -> Result<Asset> {
        let existing = self
            .get(&asset.id)?
            .ok_or_else(|| CoreError::NotFound(asset.id.clone()))?;
        asset.created_at = existing.created_at;
        if asset.last_connected_at.is_none() {
            asset.last_connected_at = existing.last_connected_at;
        }
        asset.deleted_at = None;
        asset.updated_at = now_secs();
        self.conn.execute(
            "UPDATE assets SET name=?2, kind=?3, grp=?4, host=?5, port=?6, username=?7, \
             password_enc=?8, database_name=?9, extra_enc=?10, created_at=?11, \
             updated_at=?12, last_connected_at=?13, favorite=?14, tags=?15 \
             WHERE id=?1 AND deleted_at IS NULL",
            params![
                asset.id,
                asset.name,
                asset.kind.as_str(),
                asset.group,
                asset.host,
                asset.port.map(i64::from),
                asset.username,
                self.encrypt_password(&asset)?,
                asset.database,
                self.encrypt_extra(&asset)?,
                asset.created_at,
                asset.updated_at,
                asset.last_connected_at,
                i64::from(asset.favorite),
                serde_json::to_string(&asset.tags)?,
            ],
        )?;
        Ok(asset)
    }

    /// 软删除连接（移入回收站，设 `deleted_at` 为当前时间），
    /// 返回是否确实删掉了一条。已在回收站中或不存在时返回 `false`。
    pub fn delete(&self, id: &str) -> Result<bool> {
        let affected = self.conn.execute(
            "UPDATE assets SET deleted_at = ?2 \
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now_secs()],
        )?;
        Ok(affected > 0)
    }

    /// 从回收站恢复连接（清空 `deleted_at`），返回是否确实恢复了一条。
    /// 连接未删除或不存在时返回 `false`。
    pub fn restore(&self, id: &str) -> Result<bool> {
        let affected = self.conn.execute(
            "UPDATE assets SET deleted_at = NULL \
             WHERE id = ?1 AND deleted_at IS NOT NULL",
            params![id],
        )?;
        Ok(affected > 0)
    }

    /// 彻底删除回收站中的一条连接（不可恢复），返回是否确实删掉了一条。
    /// 只作用于已软删除的连接，未删除连接返回 `false` 且不受影响，
    /// 避免绕过回收站直接永久删除。
    pub fn purge(&self, id: &str) -> Result<bool> {
        let affected = self.conn.execute(
            "DELETE FROM assets WHERE id = ?1 AND deleted_at IS NOT NULL",
            params![id],
        )?;
        Ok(affected > 0)
    }

    /// 清空回收站（彻底删除全部已软删除连接），返回删除条数。
    pub fn empty_trash(&self) -> Result<usize> {
        let affected = self
            .conn
            .execute("DELETE FROM assets WHERE deleted_at IS NOT NULL", [])?;
        Ok(affected)
    }

    /// 记录一次成功连接（刷新 `last_connected_at`，不动 `updated_at`），
    /// 返回连接是否存在（已在回收站中的连接返回 `false`）。
    pub fn touch(&self, id: &str) -> Result<bool> {
        let affected = self.conn.execute(
            "UPDATE assets SET last_connected_at = ?2 \
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now_secs()],
        )?;
        Ok(affected > 0)
    }


    /// 记录打开连接：去重（同连接只一行，刷新 opened_at、open_count+1），
    /// 超过 [`RECENT_OPENS_MAX`] 淘汰最旧；连接不存在/已删返回 false。
    pub fn recent_record(&self, asset_id: &str) -> Result<bool> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM assets WHERE id = ?1 AND deleted_at IS NULL)",
            params![asset_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT INTO recent_opens(asset_id, opened_at, open_count) VALUES(?1, ?2, 1) \
             ON CONFLICT(asset_id) DO UPDATE SET opened_at = ?2, open_count = open_count + 1",
            params![asset_id, now_millis()],
        )?;
        // 清孤儿（连接已删/已 purge）+ 超上限淘汰
        self.conn.execute(
            "DELETE FROM recent_opens WHERE asset_id NOT IN \
             (SELECT id FROM assets WHERE deleted_at IS NULL)",
            [],
        )?;
        self.conn.execute(
            "DELETE FROM recent_opens WHERE asset_id NOT IN \
             (SELECT asset_id FROM recent_opens ORDER BY opened_at DESC LIMIT ?1)",
            params![RECENT_OPENS_MAX as i64],
        )?;
        Ok(true)
    }

    /// 最近打开列表，时间倒序；limit<=0 按上限。
    pub fn recent_list(&self, limit: i64) -> Result<Vec<RecentAsset>> {
        let limit = if limit <= 0 { RECENT_OPENS_MAX as i64 } else { limit.min(500) };
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT a.id, a.name, a.kind, a.grp, a.host, a.port, a.username, a.password_enc, \
             a.database_name, a.extra_enc, a.created_at, a.updated_at, a.last_connected_at, \
             a.deleted_at, a.favorite, a.tags, r.opened_at, r.open_count \
             FROM recent_opens r JOIN assets a ON a.id = r.asset_id \
             WHERE a.deleted_at IS NULL ORDER BY r.opened_at DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map(params![limit], |row| {
            Ok((raw_row(row)?, row.get::<_, i64>(16)?, row.get::<_, i64>(17)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, opened_at, open_count) = row?;
            let asset = self.decrypt_row(raw)?;
            out.push(RecentAsset { asset, opened_at, open_count });
        }
        Ok(out)
    }

    pub fn recent_remove(&self, asset_id: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM recent_opens WHERE asset_id = ?1",
            params![asset_id],
        )? > 0)
    }

    pub fn recent_clear(&self) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM recent_opens", [])?)
    }

    /// 未删除连接总数（不含回收站）。
    pub fn count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM assets WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    }

    // -- 标签全局管理 / 空分组（审计四-32） --------------------------------

    /// 全部标签及引用计数（未删除连接），按计数降序、名称升序。
    pub fn tag_list(&self) -> Result<Vec<(String, String, i64)>> {
        let assets = self.list(None)?;
        let mut map: std::collections::BTreeMap<String, (String, i64)> =
            std::collections::BTreeMap::new();
        for asset in assets {
            for tag in asset.tags {
                let entry = map
                    .entry(tag.name.clone())
                    .or_insert((tag.color.clone(), 0));
                entry.1 += 1;
            }
        }
        let mut out: Vec<(String, String, i64)> =
            map.into_iter().map(|(n, (c, k))| (n, c, k)).collect();
        out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        Ok(out)
    }

    /// 全局改名标签：目标名已存在时合并（同连接去重，保留目标颜色）。
    /// 返回受影响连接数。
    pub fn tag_rename(&self, old: &str, new: &str) -> Result<usize> {
        let old = old.trim();
        let new = new.trim();
        if old.is_empty() || new.is_empty() || old == new {
            return Ok(0);
        }
        let mut affected = 0;
        for mut asset in self.list(None)? {
            if !asset.tags.iter().any(|t| t.name == old) {
                continue;
            }
            let mut seen = std::collections::HashSet::new();
            asset.tags = asset
                .tags
                .into_iter()
                .map(|mut t| {
                    if t.name == old {
                        t.name = new.to_string();
                    }
                    t
                })
                .filter(|t| seen.insert(t.name.clone()))
                .collect();
            self.update(asset)?;
            affected += 1;
        }
        Ok(affected)
    }

    /// 全局删除标签，返回受影响连接数。
    pub fn tag_delete(&self, name: &str) -> Result<usize> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(0);
        }
        let mut affected = 0;
        for mut asset in self.list(None)? {
            let before = asset.tags.len();
            asset.tags.retain(|t| t.name != name);
            if asset.tags.len() != before {
                self.update(asset)?;
                affected += 1;
            }
        }
        Ok(affected)
    }

    /// 空分组清单（存连接库 settings，不再只存 localStorage）。
    pub fn empty_groups(&self) -> Result<Vec<String>> {
        let raw = self.setting_get("empty_groups")?;
        Ok(raw
            .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
            .unwrap_or_default())
    }

    pub fn empty_groups_set(&self, groups: &[String]) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        let cleaned: Vec<String> = groups
            .iter()
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty() && seen.insert(g.clone()))
            .collect();
        self.setting_set("empty_groups", &serde_json::to_string(&cleaned)?)
    }

    /// 全局改名分组（含空分组清单与连接的 grp），返回受影响连接数。
    pub fn group_rename(&self, old: &str, new: &str) -> Result<usize> {
        let old = old.trim();
        let new = new.trim();
        if old.is_empty() || new.is_empty() || old == new {
            return Ok(0);
        }
        let affected = self.conn.execute(
            "UPDATE assets SET grp = ?2 WHERE grp = ?1 AND deleted_at IS NULL",
            params![old, new],
        )?;
        let mut groups = self.empty_groups()?;
        for g in groups.iter_mut() {
            if g == old {
                *g = new.to_string();
            }
        }
        self.empty_groups_set(&groups)?;
        Ok(affected)
    }

    /// 删除分组：连接移回未分组，空分组清单同步移除。返回受影响连接数。
    pub fn group_delete(&self, name: &str) -> Result<usize> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(0);
        }
        let affected = self.conn.execute(
            "UPDATE assets SET grp = NULL WHERE grp = ?1 AND deleted_at IS NULL",
            params![name],
        )?;
        let groups: Vec<String> = self
            .empty_groups()?
            .into_iter()
            .filter(|g| g != name)
            .collect();
        self.empty_groups_set(&groups)?;
        Ok(affected)
    }

    // -- 隧道配置 -----------------------------------------------------------

    /// 列出全部隧道配置，按创建时间升序、名称升序。
    pub fn tunnel_list(&self) -> Result<Vec<TunnelConfig>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {TUNNEL_COLUMNS} FROM tunnels \
             ORDER BY created_at ASC, name ASC"
        ))?;
        let rows = stmt.query_map([], tunnel_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 新建隧道配置：`id` 为空时生成 UUID，时间戳为 0 时填当前时间，
    /// `bind_host` 为空时默认 `127.0.0.1`。校验见 [`validate_tunnel`]，
    /// 不合法返回 [`CoreError::Invalid`]；id 冲突返回数据库错误。
    /// 返回落盘后的完整配置（含规范化后的 `kind`）。
    pub fn tunnel_create(&self, mut cfg: TunnelConfig) -> Result<TunnelConfig> {
        normalize_tunnel(&mut cfg);
        validate_tunnel(&cfg)?;
        let now = now_secs();
        if cfg.id.trim().is_empty() {
            cfg.id = uuid::Uuid::new_v4().to_string();
        }
        if cfg.created_at == 0 {
            cfg.created_at = now;
        }
        if cfg.updated_at == 0 {
            cfg.updated_at = cfg.created_at;
        }
        self.conn.execute(
            &format!(
                "INSERT INTO tunnels({TUNNEL_COLUMNS}) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)"
            ),
            params![
                cfg.id,
                cfg.name,
                cfg.kind,
                cfg.ssh_asset_id,
                cfg.bind_host,
                i64::from(cfg.bind_port),
                cfg.target_host,
                cfg.target_port.map(i64::from),
                cfg.created_at,
                cfg.updated_at,
            ],
        )?;
        Ok(cfg)
    }

    /// 更新已有隧道配置（按 id 定位），`created_at` 以库中原值为准，
    /// `updated_at` 刷新为当前时间。校验同 [`AssetStore::tunnel_create`]；
    /// id 为空返回 [`CoreError::Invalid`]，不存在返回 [`CoreError::NotFound`]。
    pub fn tunnel_update(&self, mut cfg: TunnelConfig) -> Result<TunnelConfig> {
        if cfg.id.trim().is_empty() {
            return Err(CoreError::Invalid("隧道 id 不能为空".to_string()));
        }
        normalize_tunnel(&mut cfg);
        validate_tunnel(&cfg)?;
        let created_at: Option<i64> = self
            .conn
            .query_row(
                "SELECT created_at FROM tunnels WHERE id = ?1",
                params![cfg.id],
                |row| row.get(0),
            )
            .optional()?;
        cfg.created_at = created_at.ok_or_else(|| CoreError::NotFound(cfg.id.clone()))?;
        cfg.updated_at = now_secs();
        self.conn.execute(
            "UPDATE tunnels SET name=?2, kind=?3, ssh_asset_id=?4, bind_host=?5, \
             bind_port=?6, target_host=?7, target_port=?8, created_at=?9, \
             updated_at=?10 WHERE id=?1",
            params![
                cfg.id,
                cfg.name,
                cfg.kind,
                cfg.ssh_asset_id,
                cfg.bind_host,
                i64::from(cfg.bind_port),
                cfg.target_host,
                cfg.target_port.map(i64::from),
                cfg.created_at,
                cfg.updated_at,
            ],
        )?;
        Ok(cfg)
    }

    /// 删除一条隧道配置，返回是否确实删掉了一条。
    pub fn tunnel_delete(&self, id: &str) -> Result<bool> {
        let affected = self
            .conn
            .execute("DELETE FROM tunnels WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

}
