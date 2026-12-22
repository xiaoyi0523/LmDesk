use super::*;

// ---------------------------------------------------------------------------
// 会话
// ---------------------------------------------------------------------------

/// 原生协议会话（一条 TCP 连接可顺序跑多条查询）。
pub struct NativeSession {
    pub(crate) reader: Reader,
    pub(crate) writer: std::pin::Pin<Box<dyn tokio::io::AsyncWrite + Send>>,
    pub(crate) compression: Compression,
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
        let (reader, writer): (
            std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send>>,
            std::pin::Pin<Box<dyn tokio::io::AsyncWrite + Send>>,
        ) = if let Some(tls) = &params.tls {
            let connector = tls_connector(tls)?;
            let server_name = tls
                .server_name
                .clone()
                .unwrap_or_else(|| params.host.clone());
            let name = rustls::pki_types::ServerName::try_from(server_name.as_str())
                .map_err(|e| DbError::Connection(format!("TLS server name 不合法 {server_name}: {e}")))?
                .to_owned();
            let tls_stream = tokio::time::timeout(
                params.connect_timeout,
                connector.connect(name, stream),
            )
            .await
            .map_err(|_| DbError::Connection("ClickHouse 原生 TLS 握手超时".into()))?
            .map_err(|e| DbError::Connection(format!("ClickHouse 原生 TLS 握手失败: {e}")))?;
            let (read_half, write_half) = tokio::io::split(tls_stream);
            (Box::pin(read_half), Box::pin(write_half))
        } else {
            let (read_half, write_half) = stream.into_split();
            (Box::pin(read_half), Box::pin(write_half))
        };
        let mut session = NativeSession {
            reader: Reader::new(reader),
            writer,
            compression: params.compression,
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
            if self.negotiated >= REV_VERSION_PATCH {
                write_varuint(&mut out, 0); // client_version_patch
            }
            if self.negotiated >= REV_OPENTELEMETRY {
                out.push(0); // opentelemetry: 无 trace context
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
        write_varuint(&mut out, u64::from(self.compression.enabled())); // compression
        write_string(&mut out, sql);
        out
    }

    fn build_data_packet(&self, block: &Block) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        write_varuint(&mut out, CLIENT_DATA);
        write_string(&mut out, ""); // 外部表名（空 = 主数据）
        if self.compression.enabled() {
            let mut payload = Vec::new();
            write_block(&mut payload, block)?;
            out.extend_from_slice(&compress_frame(self.compression, &payload)?);
        } else {
            write_block(&mut out, block)?;
        }
        Ok(out)
    }

    async fn read_data_block(&mut self) -> Result<Block> {
        if self.compression.enabled() {
            let payload = read_compressed_frame(&mut self.reader).await?;
            let mut mem = Reader::from_bytes(payload);
            read_block(&mut mem).await
        } else {
            read_block(&mut self.reader).await
        }
    }

    /// 执行一条 SQL。INSERT ... VALUES 会拆出 VALUES 行，
    /// 等服务端 sample block 后按列类型回送数据块。
    pub async fn query(&mut self, sql: &str) -> Result<QueryResult> {
        self.query_with_id(sql, "").await
    }

    pub async fn query_with_id(&mut self, sql: &str, query_id: &str) -> Result<QueryResult> {
        let timeout = self.query_timeout;
        tokio::time::timeout(timeout, self.query_inner(sql, query_id, None))
            .await
            .map_err(|_| {
                DbError::Connection(format!(
                    "ClickHouse 原生协议查询超时（{} 秒）",
                    timeout.as_secs()
                ))
            })?
    }

    /// 限行执行：行数超过 limit 后发 Cancel 包并排空到 EndOfStream，
    /// 不物化全结果集，连接保持可用。
    pub async fn query_limited(&mut self, sql: &str, limit: usize) -> Result<QueryResult> {
        let timeout = self.query_timeout;
        tokio::time::timeout(timeout, self.query_inner(sql, "", Some(limit)))
            .await
            .map_err(|_| {
                DbError::Connection(format!(
                    "ClickHouse 原生协议查询超时（{} 秒）",
                    timeout.as_secs()
                ))
            })?
    }

    async fn query_inner(
        &mut self,
        sql: &str,
        query_id: &str,
        limit: Option<usize>,
    ) -> Result<QueryResult> {
        let insert = parse_insert_values(sql);
        let (effective_sql, insert_rows) = match &insert {
            Some((head, rows)) => (head.clone(), Some(rows.clone())),
            None => (sql.to_string(), None),
        };
        let query_id = if query_id.is_empty() {
            format!(
                "lmdesk-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            )
        } else {
            query_id.to_string()
        };
        let packet = self.build_query_packet(&query_id, &effective_sql);
        self.send(&packet).await?;
        // 查询包后一律紧跟空 Data 块结束外部数据；INSERT 时服务端
        // 收到后才回 sample block，漏发会与服务端互相等待到超时。
        let empty = self.build_data_packet(&Block::default())?;
        self.send(&empty).await?;

        let mut columns: Vec<String> = Vec::new();
        let mut rows: Vec<Vec<Json>> = Vec::new();
        let mut written_rows: u64 = 0;
        let mut sample_sent = insert_rows.is_none();
        let mut truncated = false;
        let mut cancel_sent = false;
        loop {
            let packet = self.reader.read_varuint().await?;
            match packet {
                SERVER_DATA => {
                    let _table_name = self.reader.read_string().await?;
                    let block = self.read_data_block().await?;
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
                    if let Some(limit) = limit {
                        if rows.len() + block.rows.len() > limit && !cancel_sent {
                            let take = (limit + 1).saturating_sub(rows.len());
                            rows.extend(block.rows.into_iter().take(take));
                            truncated = true;
                            cancel_sent = true;
                            let mut out = Vec::new();
                            write_varuint(&mut out, CLIENT_CANCEL);
                            self.send(&out).await?;
                            continue;
                        }
                    }
                    if !cancel_sent {
                        rows.extend(block.rows);
                    }
                }
                SERVER_TOTALS | SERVER_EXTREMES | SERVER_LOG | SERVER_PROFILE_EVENTS => {
                    let _table_name = self.reader.read_string().await?;
                    let _block = self.read_data_block().await?;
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
                    let err = self.read_exception().await?;
                    if cancel_sent {
                        // 主动取消的异常（QUERY_WAS_CANCELLED）视为正常结束
                        break;
                    }
                    return Err(err);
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
        if let Some(limit) = limit {
            if rows.len() > limit {
                rows.truncate(limit);
                truncated = true;
            }
        }
        let mut result = QueryResult::new(columns, rows);
        result.affected = written_rows;
        result.truncated = truncated;
        if truncated {
            result.row_limit = limit;
        }
        Ok(result)
    }
}


#[derive(Debug)]
struct NoVerify;
impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn tls_connector(tls: &NativeTls) -> Result<tokio_rustls::TlsConnector> {
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| DbError::Connection(format!("TLS 配置失败: {e}")))?;
    let builder = if tls.skip_verify {
        builder
            .dangerous()
            .with_custom_certificate_verifier(std::sync::Arc::new(NoVerify))
    } else {
        let mut roots = rustls::RootCertStore::empty();
        if let Some(ca) = &tls.ca {
            let pem = std::fs::read(ca)
                .map_err(|e| DbError::Connection(format!("读取 CA 证书失败 {ca}: {e}")))?;
            let certs: Vec<_> = rustls_pemfile::certs(&mut pem.as_slice())
                .collect::<std::result::Result<_, _>>()
                .map_err(|e| DbError::Connection(format!("CA 证书解析失败 {ca}: {e}")))?;
            if certs.is_empty() {
                return Err(DbError::Connection(format!("CA 证书为空: {ca}")));
            }
            for cert in certs {
                roots
                    .add(cert)
                    .map_err(|e| DbError::Connection(format!("CA 证书加入信任库失败: {e}")))?;
            }
        } else {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        builder.with_root_certificates(roots)
    };
    let config = match (&tls.cert, &tls.key) {
        (Some(cert_path), Some(key_path)) => {
            let cert_pem = std::fs::read(cert_path)
                .map_err(|e| DbError::Connection(format!("读取 Client Cert 失败: {e}")))?;
            let certs: Vec<_> = rustls_pemfile::certs(&mut cert_pem.as_slice())
                .collect::<std::result::Result<_, _>>()
                .map_err(|e| DbError::Connection(format!("Client Cert 解析失败: {e}")))?;
            let key_pem = std::fs::read(key_path)
                .map_err(|e| DbError::Connection(format!("读取 Client Key 失败: {e}")))?;
            let key = rustls_pemfile::private_key(&mut key_pem.as_slice())
                .map_err(|e| DbError::Connection(format!("Client Key 解析失败: {e}")))?
                .ok_or_else(|| DbError::Connection("Client Key 为空或加密私钥不支持".into()))?;
            builder
                .with_client_auth_cert(certs, key)
                .map_err(|e| DbError::Connection(format!("Client Cert/Key 不匹配: {e}")))?
        }
        (None, None) => builder.with_no_client_auth(),
        _ => {
            return Err(DbError::Connection(
                "Client Cert 与 Client Key 必须成对填写".into(),
            ))
        }
    };
    Ok(tokio_rustls::TlsConnector::from(std::sync::Arc::new(config)))
}
