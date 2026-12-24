//! 后端错误双语基础：稳定错误码 + 中文原文 + 英文映射。
//!
//! 现有错误文案全部保持中文不变（`Display` 不动，前端契约不受影响）；
//! 本模块在其之上加一层可机读的 [`BilingualError`]：`code` 为稳定错误码
//! （前端可按码做 i18n），`message_zh` 为现有中文，`message_en` 为英文映射。
//! 各错误枚举实现 [`Bilingual`] 给出自己的码与英文；散落在命令层的
//! `String` 错误可用 [`translate_message`] 按中文前缀查表兜底，未命中的
//! 原样放进 `message_en`（多为底层英文错误，本身可读），码为 `unknown`。

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// 双语错误载荷（可直接序列化给前端，字段名即契约）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BilingualError {
    /// 稳定错误码，如 `db.connection_failed`（点分命名空间.蛇形名）。
    pub code: String,
    /// 现有中文文案（与 `Display` 输出一致，不破坏现有展示）。
    pub message_zh: String,
    /// 英文映射（详情部分如主机/表名原样保留）。
    pub message_en: String,
}

/// 错误双语接口：实现者只提供码与英文，中文取 `Display`。
pub trait Bilingual: std::fmt::Display {
    /// 稳定错误码。
    fn code(&self) -> &'static str;
    /// 英文文案（详情原样带上）。
    fn message_en(&self) -> String;
    /// 组装双语载荷。
    fn bilingual(&self) -> BilingualError {
        BilingualError {
            code: self.code().to_string(),
            message_zh: self.to_string(),
            message_en: self.message_en(),
        }
    }
}

impl Bilingual for CoreError {
    fn code(&self) -> &'static str {
        match self {
            CoreError::Sqlite(_) => "core.database",
            CoreError::Json(_) => "core.json",
            CoreError::Io(_) => "core.io",
            CoreError::WrongPassword => "core.wrong_master_password",
            CoreError::DecryptionFailed => "core.decryption_failed",
            CoreError::Encryption(_) => "core.encryption_failed",
            CoreError::NotFound(_) => "core.not_found",
            CoreError::ExportPasswordRequired => "core.export_password_required",
            CoreError::WrongExportPassword => "core.wrong_export_password",
            CoreError::Invalid(_) => "core.invalid_params",
            CoreError::Conflict(_) => "core.conflict",
        }
    }

    fn message_en(&self) -> String {
        match self {
            CoreError::Sqlite(e) => format!("Database error: {e}"),
            CoreError::Json(e) => format!("JSON error: {e}"),
            CoreError::Io(e) => format!("IO error: {e}"),
            CoreError::WrongPassword => "Incorrect master password".into(),
            CoreError::DecryptionFailed => {
                "Decryption failed (incorrect master password or corrupted data)".into()
            }
            CoreError::Encryption(e) => format!("Encryption failed: {e}"),
            CoreError::NotFound(e) => format!("Connection not found: {e}"),
            CoreError::ExportPasswordRequired => {
                "This export file is encrypted; an export password is required".into()
            }
            CoreError::WrongExportPassword => {
                "Incorrect export password or corrupted encrypted export file".into()
            }
            CoreError::Invalid(e) => format!("Invalid parameters: {e}"),
            CoreError::Conflict(e) => format!("Conflict: {e}"),
        }
    }
}

/// 中文前缀 -> (错误码, 英文前缀)。按最长前缀优先匹配，详情（冒号后）
/// 原样拼到英文后。覆盖各 crate 错误枚举的固定文案头与命令层常用句。
const PREFIX_TABLE: &[(&str, &str, &str)] = &[
    ("连接库未解锁，请先输入主密码", "core.store_locked", "Connection store is locked; enter the master password first"),
    ("解密失败（主密码不正确或数据已损坏）", "core.decryption_failed", "Decryption failed (incorrect master password or corrupted data)"),
    ("该导出文件已加密，需要提供导出密码", "core.export_password_required", "This export file is encrypted; an export password is required"),
    ("导出密码不正确或加密导出文件已损坏", "core.wrong_export_password", "Incorrect export password or corrupted encrypted export file"),
    ("请求超时（模型服务响应太慢或网络不通，可稍后重试）", "ai.timeout", "Request timed out (model service is slow or unreachable; retry later)"),
    ("解析模型响应失败", "ai.parse_failed", "Failed to parse model response"),
    ("主密码不正确", "core.wrong_master_password", "Incorrect master password"),
    ("主机密钥校验失败", "ssh.host_key_mismatch", "Host key verification failed"),
    ("SSH 认证失败", "ssh.auth_failed", "SSH authentication failed"),
    ("SSH 连接失败", "ssh.connection_failed", "SSH connection failed"),
    ("SSH 通道错误", "ssh.channel", "SSH channel error"),
    ("SSH 跳板错误", "ssh.jump", "SSH jump host error"),
    ("SFTP 错误", "ssh.sftp", "SFTP error"),
    ("SSH 错误", "ssh.error", "SSH error"),
    ("Docker 连接失败", "docker.connection_failed", "Docker connection failed"),
    ("Docker API 错误", "docker.api", "Docker API error"),
    ("Compose 执行失败", "docker.compose_failed", "Compose execution failed"),
    ("不支持的操作", "db.unsupported", "Unsupported operation"),
    ("参数校验失败", "invalid_params", "Invalid parameters"),
    ("参数无效", "invalid_params", "Invalid parameters"),
    ("连接不存在", "core.not_found", "Connection not found"),
    ("连接被拒绝", "connection_refused", "Connection refused"),
    ("连接或请求超时", "timeout", "Connection or request timed out"),
    ("连接超时", "timeout", "Connection timed out"),
    ("认证失败", "auth_failed", "Authentication failed"),
    ("加密失败", "core.encryption_failed", "Encryption failed"),
    ("数据库错误", "core.database", "Database error"),
    ("JSON 错误", "core.json", "JSON error"),
    ("IO 错误", "core.io", "IO error"),
    ("串口错误", "remote.serial", "Serial port error"),
    ("队列状态错误", "transfer.queue", "Transfer queue state error"),
    ("传输已取消", "transfer.cancelled", "Transfer cancelled"),
    ("已取消", "cancelled", "Cancelled"),
    ("未接通", "unsupported", "Not implemented"),
    ("FTP 错误", "transfer.ftp", "FTP error"),
    ("SCP 错误", "transfer.scp", "SCP error"),
    ("连接失败", "connection_failed", "Connection failed"),
    ("查询失败", "db.query_failed", "Query failed"),
];

/// 把一条现有中文错误文案映射为双语载荷：命中前缀表则翻译表头、
/// 详情原样保留；未命中则码 `unknown`、英文原样（底层英文错误可读）。
pub fn translate_message(message_zh: &str) -> BilingualError {
    let mut best: Option<&(&str, &str, &str)> = None;
    for entry in PREFIX_TABLE {
        if message_zh.starts_with(entry.0)
            && best.map(|b| entry.0.len() > b.0.len()).unwrap_or(true)
        {
            best = Some(entry);
        }
    }
    match best {
        Some((zh_prefix, code, en_prefix)) => {
            let rest = &message_zh[zh_prefix.len()..];
            // 详情分隔符统一为英文冒号；纯括号详情保留括号
            let rest_en = rest
                .strip_prefix(": ")
                .map(|d| format!(": {d}"))
                .or_else(|| rest.strip_prefix('：').map(|d| format!(": {}", d.trim_start())))
                .unwrap_or_else(|| rest.to_string());
            BilingualError {
                code: code.to_string(),
                message_zh: message_zh.to_string(),
                message_en: format!("{en_prefix}{rest_en}"),
            }
        }
        None => BilingualError {
            code: "unknown".to_string(),
            message_zh: message_zh.to_string(),
            message_en: message_zh.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_error_bilingual_keeps_chinese() {
        let e = CoreError::WrongPassword;
        assert_eq!(e.to_string(), "主密码不正确");
        let b = e.bilingual();
        assert_eq!(b.code, "core.wrong_master_password");
        assert_eq!(b.message_zh, "主密码不正确");
        assert_eq!(b.message_en, "Incorrect master password");
        let b = CoreError::NotFound("abc".into()).bilingual();
        assert_eq!(b.message_zh, "连接不存在: abc");
        assert_eq!(b.message_en, "Connection not found: abc");
    }

    #[test]
    fn translate_message_prefix_and_fallback() {
        let b = translate_message("连接失败: Doris 连接失败: refused");
        assert_eq!(b.code, "connection_failed");
        assert_eq!(b.message_en, "Connection failed: Doris 连接失败: refused");
        // 最长前缀优先：SSH 连接失败不被「连接失败」抢
        assert_eq!(translate_message("SSH 连接失败: x").code, "ssh.connection_failed");
        assert_eq!(translate_message("连接库未解锁，请先输入主密码").code, "core.store_locked");
        let b = translate_message("some raw english error");
        assert_eq!(b.code, "unknown");
        assert_eq!(b.message_en, "some raw english error");
        // 序列化字段名即契约
        let v = serde_json::to_value(translate_message("查询失败: syntax")).unwrap();
        assert_eq!(v["code"], "db.query_failed");
        assert_eq!(v["message_en"], "Query failed: syntax");
        assert_eq!(v["message_zh"], "查询失败: syntax");
    }
}
