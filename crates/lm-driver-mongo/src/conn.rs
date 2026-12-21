use super::*;

pub(crate) fn timeout_of(p: &ConnectionParams) -> Duration {
p.connect_timeout(DEFAULT_TIMEOUT_MS / 1000)
}

pub(crate) fn cfg_str(p: &ConnectionParams, key: &str) -> Option<String> {
p.config()
.get(key)
.and_then(Value::as_str)
.map(str::trim)
.filter(|v| !v.is_empty())
.map(str::to_string)
}

pub(crate) fn cfg_bool(p: &ConnectionParams, key: &str) -> bool {
p.config().get(key).and_then(Value::as_bool) == Some(true)
}

/// 参数表支持的连接串选项（真下发为 URI query）。
pub(crate) const URI_PARAMS: &[&str] = &[
"authSource", "replicaSet", "readPreference", "directConnection",
"maxPoolSize", "minPoolSize", "maxIdleTimeMS", "waitQueueTimeoutMS",
"socketTimeoutMS", "connectTimeoutMS", "serverSelectionTimeoutMS",
"heartbeatFrequencyMS", "retryWrites", "retryReads", "w", "journal",
"appName", "compressors", "zlibCompressionLevel", "loadBalanced",
"srvMaxHosts", "authMechanism",
];

/// 连接串 userinfo 的百分号编码（只保留 unreserved 字符）。
pub(crate) fn percent_encode(s: &str) -> String {
let mut out = String::with_capacity(s.len());
for b in s.bytes() {
match b {
b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
out.push(b as char)
}
_ => out.push_str(&format!("%{b:02X}")),
}
}
out
}

/// 由连接参数拼 MongoDB 连接串（纯函数，可单测）。
/// `extra.uri` 存在时原样返回；密码默认打码，`include_password=true` 才带明文。
pub fn build_connection_string(p: &ConnectionParams, include_password: bool) -> Result<String> {
p.ensure_transport_resolved("MongoDB")?;
if let Some(uri) = p.extra_str("uri").or_else(|| p.extra_str("connection_string")) {
if p.transport_needed()? {
return Err(DbError::Unsupported(
"MongoDB extra.uri 完整连接串与 SSH 隧道/代理不能组合（串内主机无法经转发改写），请改用主机/端口字段".into(),
));
}
return Ok(uri.to_string());
}
let host = p.require_host()?;
let srv = cfg_bool(p, "srvMode");
// 集群节点表（高级页）：多主机种子列表
let cluster_nodes: Vec<String> = match p.config().get("clusterNodes").and_then(Value::as_array) {
Some(rows) => rows
.iter()
.filter_map(|row| {
let h = row.get("host").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty())?;
let port = row
.get("port")
.and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok())))
.filter(|port| (1..=65535).contains(port))
.unwrap_or(u64::from(DEFAULT_PORT));
Some(format!("{h}:{port}"))
})
.collect(),
None => Vec::new(),
};
if srv && p.transport_needed()? {
return Err(DbError::Unsupported(
"MongoDB SRV 模式与 SSH 隧道/代理不能组合（SRV 解析会绕过转发），请关闭 SRV 或隧道/代理".into(),
));
}
if !cluster_nodes.is_empty() && p.transport_needed()? {
return Err(DbError::Unsupported(
"MongoDB 集群节点表与 SSH 隧道/代理不能组合（多节点会绕过单条转发），请只用主机/端口单节点经转发".into(),
));
}
if srv && !cluster_nodes.is_empty() {
return Err(DbError::Connection(
"MongoDB SRV 模式与集群节点表不能同时使用".into(),
));
}
let mut uri = String::from(if srv { "mongodb+srv://" } else { "mongodb://" });
if let Some(user) = p.username.as_deref().filter(|u| !u.is_empty()) {
uri.push_str(&percent_encode(user));
if p.password.is_some() {
uri.push(':');
if include_password {
uri.push_str(&percent_encode(p.password.as_deref().unwrap_or("")));
} else {
uri.push_str("******");
}
}
uri.push('@');
}
if !cluster_nodes.is_empty() {
uri.push_str(&cluster_nodes.join(","));
} else {
if host.contains(':') && !host.starts_with('[') {
uri.push_str(&format!("[{host}]"));
} else {
uri.push_str(host);
}
if !srv {
uri.push_str(&format!(":{}", p.port_or(DEFAULT_PORT)));
}
}
uri.push('/');
if let Some(db) = p.database.as_deref().filter(|d| !d.is_empty()) {
uri.push_str(&percent_encode(db));
}
// 参数表优先，生成项不覆盖同名参数
let params = p.validated_params("MongoDB", URI_PARAMS)?;
let has_param = |name: &str| params.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
let mut query: Vec<String> = params
.iter()
.map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value)))
.collect();
if !has_param("authSource") {
if let Some(auth_source) = p.extra_str("auth_source") {
query.push(format!("authSource={}", percent_encode(auth_source)));
} else if p.username.as_deref().is_some_and(|u| !u.is_empty())
&& p.database.as_deref().is_none_or(|d| d.is_empty())
{
query.push("authSource=admin".to_string());
}
}
if !has_param("replicaSet") {
if let Some(rs) = cfg_str(p, "replicaSet").or_else(|| p.extra_str("replica_set").map(str::to_string)) {
query.push(format!("replicaSet={}", percent_encode(&rs)));
}
}
if !has_param("readPreference") {
if let Some(rp) = cfg_str(p, "readPreference") {
query.push(format!("readPreference={}", percent_encode(&rp)));
}
}
if !has_param("directConnection") && cfg_bool(p, "directConnection") {
query.push("directConnection=true".to_string());
}
let ssl = p.ssl_config(true);
if ssl.enabled {
query.push("tls=true".to_string());
}
if !query.is_empty() {
uri.push('?');
uri.push_str(&query.join("&"));
}
Ok(uri)
}

/// Client 缓存（内部连接池；按连接 id/参数指纹复用）。
pub(crate) static CLIENT_CACHE: std::sync::LazyLock<ConnCache<Client>> =
std::sync::LazyLock::new(|| ConnCache::new(16));

/// 失效该连接/参数的缓存 Client（连接被删改时由命令层调用）。
pub fn evict_cached_connection(p: &ConnectionParams) -> bool {
CLIENT_CACHE.evict(p)
}

/// 清空全部缓存 Client（切换连接库时调用）。
pub fn clear_connection_cache() {
CLIENT_CACHE.clear()
}

pub(crate) async fn connect(p: &ConnectionParams) -> Result<Client> {
p.ensure_transport_resolved("MongoDB")?;
if let Some(encoding) = p.config_encoding() {
if encoding != "UTF-8" {
return Err(DbError::Unsupported(format!(
"MongoDB 只支持 UTF-8 编码，不支持 {encoding}"
)));
}
}
if let Some(client) = CLIENT_CACHE.get(p) {
return Ok(client);
}
let uri = build_connection_string(p, true)?;
let mut options = ClientOptions::parse(&uri)
.await
.map_err(|e| DbError::Connection(format!("解析 MongoDB 连接串失败: {e}")))?;
let timeout = timeout_of(p);
options.server_selection_timeout = Some(timeout);
options.connect_timeout = Some(timeout);
options.app_name = Some("LmDesk".to_string());
// TLS 证书路径真下发（CA / 合并 PEM 客户端证书 / 口令）
let ssl = p.ssl_config(true);
ssl.check_cert_files("MongoDB")?;
if ssl.enabled {
if ssl.verify == lm_db::SslVerify::VerifyFull && p.transport_resolved() {
return Err(DbError::Unsupported(
"MongoDB TLS 校验（证书主机名）与 SSH 隧道/代理转发不能组合：转发后目标地址为 127.0.0.1；请改用不校验或直连".into(),
));
}
if ssl.cert.is_some() && ssl.key.is_some() && ssl.cert != ssl.key {
return Err(DbError::Unsupported(
"MongoDB Client Cert 需为证书+私钥合并 PEM 文件：请把 Client Cert 与 Client Key 合并为一个文件填在 Client Cert（Client Key 留空或填同一文件）".into(),
));
}
let tls = TlsOptions::builder()
.allow_invalid_certificates(ssl.verify == lm_db::SslVerify::RequiredNoVerify)
.ca_file_path(ssl.ca.as_ref().map(std::path::PathBuf::from))
.cert_key_file_path(ssl.cert.as_ref().or(ssl.key.as_ref()).map(std::path::PathBuf::from))
.tls_certificate_key_file_password(ssl.key_password.as_ref().map(|pw| pw.clone().into_bytes()))
.build();
options.tls = Some(Tls::Enabled(tls));
}
let client = Client::with_options(options)
.map_err(|e| DbError::Connection(format!("创建 MongoDB 客户端失败: {e}")))?;
Ok(CLIENT_CACHE.insert(p, client))
}

