use super::*;

impl AssetStore {
    // -- AI 会话 -----------------------------------------------------------

    /// 新建 AI 会话（标题为空时给默认标题）。
    pub fn ai_session_create(
        &self,
        title: &str,
        model_id: Option<&str>,
    ) -> Result<AiSession> {
        let now = now_secs();
        let session = AiSession {
            id: uuid::Uuid::new_v4().to_string(),
            title: if title.trim().is_empty() {
                "新对话".to_string()
            } else {
                title.trim().to_string()
            },
            model_id: model_id.map(str::to_string),
            created_at: now,
            updated_at: now,
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
        };
        self.conn.execute(
            "INSERT INTO ai_sessions(id, title, model_id, created_at, updated_at) \
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![
                session.id,
                session.title,
                session.model_id,
                session.created_at,
                session.updated_at
            ],
        )?;
        Ok(session)
    }

    /// 全部 AI 会话，最近更新的在前。
    pub fn ai_sessions_list(&self) -> Result<Vec<AiSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.title, s.model_id, s.created_at, s.updated_at, \
                    COALESCE(SUM(m.prompt_tokens),0), COALESCE(SUM(m.completion_tokens),0), \
                    COALESCE(SUM(m.total_tokens),0) \
             FROM ai_sessions s LEFT JOIN ai_messages m ON m.session_id = s.id \
             GROUP BY s.id ORDER BY s.updated_at DESC, s.rowid DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AiSession {
                id: row.get(0)?,
                title: row.get(1)?,
                model_id: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
                prompt_tokens: row.get(5)?,
                completion_tokens: row.get(6)?,
                total_tokens: row.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 更新会话标题与所用模型（标题为空保持原值；model_id 传 None
    /// 表示不改，传 Some("") 清空）。会话不存在返回 false。
    pub fn ai_session_update(
        &self,
        id: &str,
        title: Option<&str>,
        model_id: Option<&str>,
    ) -> Result<bool> {
        let now = now_secs();
        let affected = match (title.map(str::trim).filter(|t| !t.is_empty()), model_id) {
            (Some(t), Some(m)) => self.conn.execute(
                "UPDATE ai_sessions SET title = ?2, model_id = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, t, (!m.trim().is_empty()).then(|| m.trim()), now],
            )?,
            (Some(t), None) => self.conn.execute(
                "UPDATE ai_sessions SET title = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, t, now],
            )?,
            (None, Some(m)) => self.conn.execute(
                "UPDATE ai_sessions SET model_id = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, (!m.trim().is_empty()).then(|| m.trim()), now],
            )?,
            (None, None) => {
                return Ok(self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM ai_sessions WHERE id = ?1)",
                    params![id],
                    |row| row.get(0),
                )?)
            }
        };
        Ok(affected > 0)
    }

    /// 删除 AI 会话并级联删除其全部消息，返回会话是否确实存在。
    pub fn ai_session_delete(&self, id: &str) -> Result<bool> {
        self.conn
            .execute("DELETE FROM ai_messages WHERE session_id = ?1", params![id])?;
        let affected = self
            .conn
            .execute("DELETE FROM ai_sessions WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    /// 某会话的全部消息，按写入顺序。
    pub fn ai_messages_list(&self, session_id: &str) -> Result<Vec<AiMessage>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, role, content, created_at, reasoning_content, \
                    images_json, prompt_tokens, completion_tokens, total_tokens, \
                    tool_calls_json \
             FROM ai_messages \
             WHERE session_id = ?1 ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            let images_json: String = row.get(6)?;
            let tool_calls_json: String = row.get(10).unwrap_or_else(|_| "[]".into());
            Ok(AiMessage {
                id: row.get(0)?,
                session_id: row.get(1)?,
                role: row.get(2)?,
                content: row.get(3)?,
                created_at: row.get(4)?,
                reasoning_content: row.get(5)?,
                images: serde_json::from_str(&images_json).unwrap_or_default(),
                prompt_tokens: row.get(7)?,
                completion_tokens: row.get(8)?,
                total_tokens: row.get(9)?,
                tool_calls: serde_json::from_str(&tool_calls_json).unwrap_or_default(),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 给会话追加一条消息，并刷新会话的 `updated_at`。
    /// 会话不存在返回 [`CoreError::NotFound`]，role 非法返回
    /// [`CoreError::Invalid`]。
    pub fn ai_message_append(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
    ) -> Result<AiMessage> {
        self.ai_message_append_full(session_id, role, content, &AiMessageMeta::default())
    }

    /// 同 [`Self::ai_message_append`]，附带 usage / reasoning / 图片落库；
    /// 首条 user 消息自动成为会话标题（标题仍是默认值时）。
    pub fn ai_message_append_full(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        meta: &AiMessageMeta,
    ) -> Result<AiMessage> {
        if !matches!(role, "user" | "assistant" | "system") {
            return Err(CoreError::Invalid(format!("消息 role 不合法: {role}")));
        }
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_sessions WHERE id = ?1)",
            params![session_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(CoreError::NotFound(format!("AI 会话不存在: {session_id}")));
        }
        let (prompt_tokens, completion_tokens, total_tokens) = match meta.usage {
            Some((p, c, t)) => (Some(p), Some(c), Some(t)),
            None => (None, None, None),
        };
        let message = AiMessage {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            created_at: now_secs(),
            reasoning_content: meta.reasoning_content.clone(),
            images: meta.images.clone(),
            prompt_tokens,
            completion_tokens,
            total_tokens,
            // A16：工具证据落库前脱敏限长，只存摘要
            tool_calls: crate::ai_policy::sanitize_tool_evidence(&meta.tool_calls),
        };
        self.conn.execute(
            "INSERT INTO ai_messages(id, session_id, role, content, created_at, \
                    reasoning_content, images_json, prompt_tokens, completion_tokens, \
                    total_tokens, tool_calls_json) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                message.id,
                message.session_id,
                message.role,
                message.content,
                message.created_at,
                message.reasoning_content,
                serde_json::to_string(&message.images).unwrap_or_else(|_| "[]".into()),
                message.prompt_tokens,
                message.completion_tokens,
                message.total_tokens,
                serde_json::to_string(&message.tool_calls)
                    .unwrap_or_else(|_| "[]".into())
            ],
        )?;
        // 首条 user 消息定标题（默认标题时），重启后会话列表可辨认
        if role == "user" {
            let title: String = content.trim().chars().take(24).collect();
            let title = if title.is_empty() && !meta.images.is_empty() {
                "图片消息".to_string()
            } else {
                title
            };
            if !title.is_empty() {
                self.conn.execute(
                    "UPDATE ai_sessions SET title = ?2 \
                     WHERE id = ?1 AND title IN ('', '未命名会话', '新对话')",
                    params![session_id, title],
                )?;
            }
        }
        self.conn.execute(
            "UPDATE ai_sessions SET updated_at = ?2 WHERE id = ?1",
            params![session_id, message.created_at],
        )?;
        Ok(message)
    }

}
