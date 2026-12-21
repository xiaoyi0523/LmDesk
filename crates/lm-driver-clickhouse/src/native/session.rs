use super::*;

// ---------------------------------------------------------------------------
// 会话
// ---------------------------------------------------------------------------

/// 原生协议会话（一条 TCP 连接可顺序跑多条查询）。
pub struct NativeSession {
    pub(crate) reader: Reader,
    pub(crate) writer: tokio::net::tcp::OwnedWriteHalf,
    pub hello: ServerHello,
    pub(crate) negotiated: u64,
    pub(crate) settings: Vec<(String, String)>,
    pub(crate) query_timeout: Duration,
}

impl NativeSession {
    pub async fn connect(params: &NativeParams) -> Result<Self> {
        let stream = tokio::time::timeout(
            params.connect_timeout,
            TcpStream::connect((params.host.as_str(), params.port)),
        )
        .await
        .map_err(|_| {
            DbError::Connection(format!(
                "连接 ClickHouse 原生协议超时 {}:{}",
                params.host, params.port
            ))
        })?
        .map_err(|e| {
            DbError::Connection(format!(
                "连接 ClickHouse 原生协议失败 {}:{}: {e}",
                params.host, params.port
            ))
        })?;
        let (read_half, writer) = stream.into_split();
        let mut session = NativeSession {
            reader: Reader::new(read_half),
            writer,
            hello: ServerHello {
                name: String::new(),
                version_major: 0,
                version_minor: 0,
                revision: 0,
                timezone: None,
                display_name: None,
                version_patch: None,
            },
            negotiated: CLIENT_REVISION,
            settings: params.settings.clone(),
            query_timeout: params.query_timeout,
        };
        // ClientHello: 类型 + 客户端名 + 版本 + revision + 库/用户/密码
        let mut out = Vec::new();
        write_varuint(&mut out, CLIENT_HELLO);
        write_string(&mut out, "LmDesk");
        write_varuint(&mut out, 1);
        write_varuint(&mut out, 0);
        write_varuint(&mut out, CLIENT_REVISION);
        write_string(&mut out, &params.database);
        write_string(&mut out, &params.user);
        write_string(&mut out, &params.password);
        session.send(&out).await?;
        let hello = tokio::time::timeout(params.connect_timeout, session.read_hello())
            .await
            .map_err(|_| DbError::Connection("ClickHouse 原生协议握手超时".into()))??;
        session.negotiated = CLIENT_REVISION.min(hello.revision);
        session.hello = hello;
        Ok(session)
    }

    async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.writer
            .write_all(bytes)
            .await
            .map_err(|e| DbError::Connection(format!("ClickHouse 原生协议发送失败: {e}")))?;
        self.writer
            .flush()
            .await
            .map_err(|e| DbError::Connection(format!("ClickHouse 原生协议发送失败: {e}")))
    }

    async fn read_hello(&mut self) -> Result<ServerHello> {
        let packet = self.reader.read_varuint().await?;
        match packet {
            SERVER_HELLO => {
                let name = self.reader.read_string().await?;
                let version_major = self.reader.read_varuint().await?;
                let version_minor = self.reader.read_varuint().await?;
                let revision = self.reader.read_varuint().await?;
                let negotiated = CLIENT_REVISION.min(revision);
                let timezone = if negotiated >= REV_SERVER_TIMEZONE {
                    Some(self.reader.read_string().await?)
                } else {
                    None
                };
                let display_name = if negotiated >= REV_SERVER_DISPLAY_NAME {
                    Some(self.reader.read_string().await?)
                } else {
                    None
                };
                let version_patch = if negotiated >= REV_VERSION_PATCH {
                    Some(self.reader.read_varuint().await?)
                } else {
                    None
                };
                Ok(ServerHello {
                    name,
                    version_major,
                    version_minor,
                    revision,
                    timezone,
                    display_name,
                    version_patch,
                })
            }
            SERVER_EXCEPTION => Err(self.read_exception().await?),
            other => Err(DbError::Connection(format!(
                "ClickHouse 原生协议握手回复异常包类型: {other}（端口可能不是原生 9000）"
            ))),
        }
    }

    async fn read_exception(&mut self) -> Result<DbError> {
        let code = self.reader.read_i32().await?;
        let name = self.reader.read_string().await?;
        let message = self.reader.read_string().await?;
        let _stack = self.reader.read_string().await?;
        let nested = self.reader.read_u8().await?;
        let mut text = format!("Code: {code}. {name}: {message}");
        if nested != 0 {
            // 嵌套异常递归读取并拼接
            let inner = Box::pin(self.read_exception()).await?;
            text.push_str(&format!("（嵌套: {inner}）"));
        }
        // 认证类错误码 516/193 归连接错误，其余查询错误
        if matches!(code, 516 | 193 | 194) {
            Ok(DbError::Connection(text))
        } else {
            Ok(DbError::Query(text))
        }
    }

    /// Ping 探活（服务端回 Pong）。
    pub async fn ping(&mut self) -> Result<()> {
        let mut out = Vec::new();
        write_varuint(&mut out, CLIENT_PING);
        self.send(&out).await?;
        let packet = tokio::time::timeout(self.query_timeout, self.reader.read_varuint())
            .await
            .map_err(|_| DbError::Connection("ClickHouse 原生协议 Ping 超时".into()))??;
        match packet {
            SERVER_PONG => Ok(()),
            SERVER_EXCEPTION => Err(self.read_exception().await?),
            other => Err(DbError::Connection(format!(
                "ClickHouse 原生协议 Ping 回复异常: {other}"
            ))),
        }
    }

    fn build_query_packet(&self, query_id: &str, sql: &str) -> Vec<u8> {
        let mut out = Vec::new();
        write_varuint(&mut out, CLIENT_QUERY);
        write_string(&mut out, query_id);
        if self.negotiated >= REV_CLIENT_INFO {
            out.push(1); // query_kind = INITIAL_QUERY
            write_string(&mut out, ""); // initial_user
            write_string(&mut out, ""); // initial_query_id
            write_string(&mut out, "[::ffff:127.0.0.1]:0"); // initial_address
            out.push(1); // interface = TCP
            write_string(&mut out, ""); // os_user
            write_string(&mut out, ""); // client_hostname
            write_string(&mut out, "LmDesk"); // client_name
            write_varuint(&mut out, 1); // client_version_major
            write_varuint(&mut out, 0); // client_version_minor
            write_varuint(&mut out, self.negotiated); // client_revision
            if self.negotiated >= REV_QUOTA_KEY {
                write_string(&mut out, ""); // quota_key
            }
            if self.negotiated >= REV_DISTRIBUTED_DEPTH {
                write_varuint(&mut out, 0); // distributed_depth
            }
        }
        // Settings：name [flags] value ... 空名结束
        for (name, value) in &self.settings {
            write_string(&mut out, name);
            if self.negotiated >= REV_SETTINGS_AS_STRINGS {
                write_varuint(&mut out, 0); // flags
            }
            write_string(&mut out, value);
        }
        write_string(&mut out, "");
        if self.negotiated >= REV_INTERSERVER_SECRET {
            write_string(&mut out, "");
        }
        write_varuint(&mut out, 2); // stage = Complete
        write_varuint(&mut out, 0); // compression = none
        write_string(&mut out, sql);
        out
    }

    fn build_data_packet(&self, block: &Block) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        write_varuint(&mut out, CLIENT_DATA);
        write_string(&mut out, ""); // 外部表名（空 = 主数据）
        write_block(&mut out, block)?;
        Ok(out)
    }

    /// 执行一条 SQL。INSERT ... VALUES 会拆出 VALUES 行，
    /// 等服务端 sample block 后按列类型回送数据块。
    pub async fn query(&mut self, sql: &str) -> Result<QueryResult> {
        let timeout = self.query_timeout;
        tokio::time::timeout(timeout, self.query_inner(sql))
            .await
            .map_err(|_| {
                DbError::Connection(format!(
                    "ClickHouse 原生协议查询超时（{} 秒）",
                    timeout.as_secs()
                ))
            })?
    }

    async fn query_inner(&mut self, sql: &str) -> Result<QueryResult> {
        let insert = parse_insert_values(sql);
        let (effective_sql, insert_rows) = match &insert {
            Some((head, rows)) => (head.clone(), Some(rows.clone())),
            None => (sql.to_string(), None),
        };
        let query_id = format!(
            "lmdesk-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let packet = self.build_query_packet(&query_id, &effective_sql);
        self.send(&packet).await?;
        if insert_rows.is_none() {
            // 非 INSERT（或 INSERT...SELECT）：紧跟空 Data 块结束外部数据
            let empty = self.build_data_packet(&Block::default())?;
            self.send(&empty).await?;
        }

        let mut columns: Vec<String> = Vec::new();
        let mut rows: Vec<Vec<Json>> = Vec::new();
        let mut written_rows: u64 = 0;
        let mut sample_sent = insert_rows.is_none();
        loop {
            let packet = self.reader.read_varuint().await?;
            match packet {
                SERVER_DATA => {
                    let _table_name = self.reader.read_string().await?;
                    let block = read_block(&mut self.reader).await?;
                    if !sample_sent {
                        // INSERT sample block：按其列定义回送 VALUES 行 + 空块
                        let data_rows = insert_rows.clone().unwrap_or_default();
                        let data_block = Block {
                            columns: block.columns.clone(),
                            rows: data_rows,
                        };
                        let packet = self.build_data_packet(&data_block)?;
                        self.send(&packet).await?;
                        let empty = self.build_data_packet(&Block::default())?;
                        self.send(&empty).await?;
                        sample_sent = true;
                        continue;
                    }
                    if columns.is_empty() && !block.columns.is_empty() {
                        columns = block.columns.iter().map(|(n, _)| n.clone()).collect();
                    }
                    rows.extend(block.rows);
                }
                SERVER_TOTALS | SERVER_EXTREMES | SERVER_LOG | SERVER_PROFILE_EVENTS => {
                    let _table_name = self.reader.read_string().await?;
                    let _block = read_block(&mut self.reader).await?;
                }
                SERVER_TABLE_COLUMNS => {
                    let _table_name = self.reader.read_string().await?;
                    let _columns = self.reader.read_string().await?;
                }
                SERVER_PROGRESS => {
                    let _read_rows = self.reader.read_varuint().await?;
                    let _read_bytes = self.reader.read_varuint().await?;
                    let _total_rows = self.reader.read_varuint().await?;
                    if self.negotiated >= REV_CLIENT_WRITE_INFO {
                        written_rows = self.reader.read_varuint().await?;
                        let _written_bytes = self.reader.read_varuint().await?;
                    }
                }
                SERVER_PROFILE_INFO => {
                    let _rows = self.reader.read_varuint().await?;
                    let _blocks = self.reader.read_varuint().await?;
                    let _bytes = self.reader.read_varuint().await?;
                    let _applied_limit = self.reader.read_u8().await?;
                    let _rows_before_limit = self.reader.read_varuint().await?;
                    let _calculated = self.reader.read_u8().await?;
                }
                SERVER_PART_UUIDS => {
                    let count = self.reader.read_varuint().await?;
                    for _ in 0..count {
                        self.reader.read_exact(16).await?;
                    }
                }
                SERVER_TABLES_STATUS => {
                    return Err(DbError::Connection(
                        "ClickHouse 原生协议收到 TablesStatusResponse（未请求）".into(),
                    ));
                }
                SERVER_EXCEPTION => {
                    return Err(self.read_exception().await?);
                }
                SERVER_END_OF_STREAM => break,
                other => {
                    return Err(DbError::Connection(format!(
                        "ClickHouse 原生协议未知服务端包类型: {other}"
                    )));
                }
            }
        }
        if columns.is_empty() && rows.is_empty() {
            // 写语句：影响行数取 Progress written_rows
            let affected = if written_rows > 0 {
                written_rows
            } else {
                insert_rows.as_ref().map(|r| r.len() as u64).unwrap_or(0)
            };
            return Ok(QueryResult::affected(affected));
        }
        let mut result = QueryResult::new(columns, rows);
        result.affected = written_rows;
        Ok(result)
    }
}

