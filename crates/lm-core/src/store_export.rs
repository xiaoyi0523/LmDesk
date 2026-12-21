use super::*;

impl AssetStore {
    /// 导出全部未删除连接为 JSON 数组字符串（含明文密码，注意妥善保管）。
    /// 回收站中的连接不导出。等价于 `export_json_encrypted(None)`。
    pub fn export_json(&self) -> Result<String> {
        self.export_json_encrypted(None)
    }

    /// 导出全部未删除连接，可选导出密码加密。
    ///
    /// - `password` 为 `None`：明文 JSON 数组，与 [`AssetStore::export_json`]
    ///   完全兼容；
    /// - `password` 为 `Some(pw)`：输出 JSON 信封
    ///   `{format: "lmdesk-export-encrypted", version: 1, salt: base64,
    ///   data: base64(nonce ‖ 密文)}`，密钥由导出密码经 Argon2id
    ///   （随机 16 字节盐）派生，AES-256-GCM 加密的明文即连接 JSON 数组。
    ///   导出密码与主密码相互独立，空密码返回 [`CoreError::Invalid`]，
    ///   避免误以为已加密实际导出明文。
    pub fn export_json_encrypted(&self, password: Option<&str>) -> Result<String> {
        let assets = self.list(None)?;
        let plaintext = serde_json::to_string_pretty(&assets)?;
        let password = match password {
            None => return Ok(plaintext),
            Some("") => {
                return Err(CoreError::Invalid(
                    "导出密码不能为空；不需要加密请传 None".to_string(),
                ))
            }
            Some(password) => password,
        };
        let mut salt = vec![0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let key = derive_key(password, &salt)?;
        let envelope = serde_json::json!({
            "format": EXPORT_ENCRYPTED_FORMAT,
            "version": EXPORT_ENCRYPTED_VERSION,
            "salt": BASE64.encode(&salt),
            "data": encrypt_str(&key, &plaintext)?,
        });
        Ok(serde_json::to_string_pretty(&envelope)?)
    }

    /// 导入明文 JSON 数组（[`AssetStore::export_json`] 的产物），按 id
    /// 覆盖写入，返回导入条数。传入加密信封时返回
    /// [`CoreError::ExportPasswordRequired`]，请改用
    /// [`AssetStore::import_json_encrypted`] 并提供导出密码。
    pub fn import_json(&self, json: &str) -> Result<usize> {
        self.import_json_encrypted(json, None)
    }

    /// 导入导出文件，自动识别明文与加密信封两种格式，返回导入条数。
    ///
    /// - 明文 JSON 数组：直接导入（`password` 被忽略，传了也不报错）；
    /// - 加密信封（`format` 为 `lmdesk-export-encrypted`）：必须提供导出
    ///   密码，未提供（`None` 或空串）返回
    ///   [`CoreError::ExportPasswordRequired`]，密码错误或文件损坏返回
    ///   [`CoreError::WrongExportPassword`]，版本不支持返回
    ///   [`CoreError::Invalid`]。
    ///
    /// 写入按 id 覆盖（id 为空时生成新 UUID，时间戳为 0 时填当前时间）；
    /// 导入的连接一律为未删除状态（文件中的 `deleted_at` 被忽略）。
    /// 整个导入在一个事务里完成，失败不落半成品。
    pub fn import_json_encrypted(
        &self,
        content: &str,
        password: Option<&str>,
    ) -> Result<usize> {
        let content = content.trim_start_matches('\u{feff}');
        let value: serde_json::Value = serde_json::from_str(content)?;
        match &value {
            serde_json::Value::Array(_) => self.import_assets_json(content),
            serde_json::Value::Object(map)
                if map.get("format").and_then(|f| f.as_str())
                    == Some(EXPORT_ENCRYPTED_FORMAT) =>
            {
                let version = map.get("version").and_then(|v| v.as_u64());
                if version != Some(EXPORT_ENCRYPTED_VERSION) {
                    return Err(CoreError::Invalid(format!(
                        "不支持的加密导出版本: {}",
                        map.get("version")
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "缺失".to_string())
                    )));
                }
                let password = match password {
                    Some(password) if !password.is_empty() => password,
                    _ => return Err(CoreError::ExportPasswordRequired),
                };
                let salt_b64 = map
                    .get("salt")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        CoreError::Invalid("加密导出文件损坏：缺少 salt".to_string())
                    })?;
                let data = map
                    .get("data")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        CoreError::Invalid("加密导出文件损坏：缺少 data".to_string())
                    })?;
                let salt = BASE64.decode(salt_b64.trim()).map_err(|_| {
                    CoreError::Invalid("加密导出文件损坏：salt 不是合法 base64".to_string())
                })?;
                let key = derive_key(password, &salt)?;
                let plaintext = decrypt_str(&key, data)
                    .map_err(|_| CoreError::WrongExportPassword)?;
                self.import_assets_json(&plaintext)
            }
            _ => Err(CoreError::Invalid(
                "无法识别的导入文件格式（应为连接 JSON 数组或 lmdesk 加密导出信封）"
                    .to_string(),
            )),
        }
    }

    /// 明文连接 JSON 数组的实际导入（事务内按 id 覆盖，`deleted_at` 一律清空）。
    pub(crate) fn import_assets_json(&self, json: &str) -> Result<usize> {
        let mut assets: Vec<Asset> = serde_json::from_str(json)?;
        let now = now_secs();
        for asset in &mut assets {
            if asset.id.trim().is_empty() {
                asset.id = uuid::Uuid::new_v4().to_string();
            }
            if asset.created_at == 0 {
                asset.created_at = now;
            }
            if asset.updated_at == 0 {
                asset.updated_at = asset.created_at;
            }
            asset.deleted_at = None;
        }
        let tx = self.conn.unchecked_transaction()?;
        for asset in &assets {
            let password_enc = self.encrypt_password(asset)?;
            let extra_enc = self.encrypt_extra(asset)?;
            tx.execute(
                &format!(
                    "INSERT OR REPLACE INTO assets({ASSET_COLUMNS}) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)"
                ),
                params![
                    asset.id,
                    asset.name,
                    asset.kind.as_str(),
                    asset.group,
                    asset.host,
                    asset.port.map(i64::from),
                    asset.username,
                    password_enc,
                    asset.database,
                    extra_enc,
                    asset.created_at,
                    asset.updated_at,
                    asset.last_connected_at,
                    asset.deleted_at,
                    i64::from(asset.favorite),
                    serde_json::to_string(&asset.tags)?,
                ],
            )?;
        }
        tx.commit()?;
        Ok(assets.len())
    }

    // -- 内部 ---------------------------------------------------------------

    pub(crate) fn encrypt_password(&self, asset: &Asset) -> Result<Option<String>> {
        asset
            .password
            .as_deref()
            .map(|pw| encrypt_with(&self.cipher, pw))
            .transpose()
    }

    pub(crate) fn encrypt_extra(&self, asset: &Asset) -> Result<String> {
        encrypt_with(&self.cipher, &serde_json::to_string(&asset.extra)?)
    }

    pub(crate) fn insert_row(&self, asset: &Asset) -> Result<()> {
        self.conn.execute(
            &format!(
                "INSERT INTO assets({ASSET_COLUMNS}) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)"
            ),
            params![
                asset.id,
                asset.name,
                asset.kind.as_str(),
                asset.group,
                asset.host,
                asset.port.map(i64::from),
                asset.username,
                self.encrypt_password(asset)?,
                asset.database,
                self.encrypt_extra(asset)?,
                asset.created_at,
                asset.updated_at,
                asset.last_connected_at,
                asset.deleted_at,
                i64::from(asset.favorite),
                serde_json::to_string(&asset.tags)?,
            ],
        )?;
        Ok(())
    }

    /// 批量解密原始行；任一行损坏（含未知连接种类）整批报错，不静默跳过。
    pub(crate) fn collect_assets(&self, raw_rows: Vec<RawRow>) -> Result<Vec<Asset>> {
        raw_rows
            .into_iter()
            .map(|raw| self.decrypt_row(raw))
            .collect()
    }

    pub(crate) fn decrypt_row(&self, raw: RawRow) -> Result<Asset> {
        let kind = AssetKind::from_str(&raw.kind)
            .ok_or_else(|| CoreError::Invalid(format!("未知的连接种类: {}", raw.kind)))?;
        let password = raw
            .password_enc
            .as_deref()
            .map(|enc| decrypt_with(&self.cipher, enc))
            .transpose()?;
        let extra: serde_json::Value =
            serde_json::from_str(&decrypt_with(&self.cipher, &raw.extra_enc)?)?;
        Ok(Asset {
            id: raw.id,
            name: raw.name,
            kind,
            group: raw.group,
            host: raw.host,
            port: raw.port.and_then(|p| u16::try_from(p).ok()),
            username: raw.username,
            password,
            database: raw.database,
            extra,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
            last_connected_at: raw.last_connected_at,
            deleted_at: raw.deleted_at,
            favorite: raw.favorite != 0,
            tags: serde_json::from_str(&raw.tags)?,
        })
    }
}
