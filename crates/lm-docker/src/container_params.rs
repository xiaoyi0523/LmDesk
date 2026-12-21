use super::*;

/// 仓库认证（push 用；字段为空按未提供处理，密码不落日志）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RegistryAuth {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub server_address: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub identity_token: Option<String>,
}

impl RegistryAuth {
    pub(crate) fn to_credentials(&self) -> Option<bollard::auth::DockerCredentials> {
        let clean = |v: &Option<String>| v.clone().filter(|x| !x.trim().is_empty());
        let cred = bollard::auth::DockerCredentials {
            username: clean(&self.username),
            password: clean(&self.password),
            email: clean(&self.email),
            serveraddress: clean(&self.server_address),
            identitytoken: clean(&self.identity_token),
            ..Default::default()
        };
        if cred.username.is_none() && cred.identitytoken.is_none() {
            None
        } else {
            Some(cred)
        }
    }
}

/// 以镜像创建并启动容器的参数（前端弹窗：名称/端口映射/环境变量/卷挂载/命令）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateContainerParams {
    pub image: String,
    #[serde(default)]
    pub name: Option<String>,
    /// 端口映射，每项 `宿主端口:容器端口[/tcp|udp]` 或 `宿主IP:宿主端口:容器端口[/proto]`。
    #[serde(default)]
    pub ports: Vec<String>,
    /// 环境变量，每项 `KEY=value`。
    #[serde(default)]
    pub env: Vec<String>,
    /// 卷挂载，每项 `卷名或宿主路径:容器路径[:ro|rw]`。
    #[serde(default)]
    pub volumes: Vec<String>,
    /// 启动命令（已拆分的 argv；空则用镜像默认 CMD）。
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub restart_policy: Option<String>,
}

/// 解析端口映射为 (exposed, host_bindings)，纯函数便于单测。
pub fn parse_port_mapping(
    spec: &str,
) -> Result<(String, bollard::models::PortBinding)> {
    let spec = spec.trim();
    let (addr, proto) = match spec.rsplit_once('/') {
        Some((a, p)) if matches!(p, "tcp" | "udp" | "sctp") => (a, p),
        _ => (spec, "tcp"),
    };
    let parts: Vec<&str> = addr.split(':').collect();
    let (host_ip, host_port, container_port) = match parts.as_slice() {
        [h, c] => (None, *h, *c),
        [ip, h, c] => (Some(ip.to_string()), *h, *c),
        _ => {
            return Err(DockerError::InvalidParams(format!(
                "端口映射无效: {spec}（应为 宿主端口:容器端口 或 IP:宿主端口:容器端口）"
            )))
        }
    };
    let valid_port = |v: &str| v.parse::<u16>().is_ok_and(|n| n > 0);
    if !valid_port(host_port) || !valid_port(container_port) {
        return Err(DockerError::InvalidParams(format!(
            "端口映射端口无效: {spec}（1-65535）"
        )));
    }
    Ok((
        format!("{container_port}/{proto}"),
        bollard::models::PortBinding {
            host_ip,
            host_port: Some(host_port.to_string()),
        },
    ))
}

pub(crate) fn check_image_ref(image: &str) -> Result<()> {
    if image.trim().is_empty() || image.contains(char::is_whitespace) {
        return Err(DockerError::InvalidParams(format!("镜像引用无效: {image:?}")));
    }
    Ok(())
}

/// 拆分 `repo:tag`（registry 带端口时冒号在最后一个 / 之后才算 tag 分隔）。
pub fn split_image_ref(image: &str) -> (String, String) {
    let name = image.trim();
    let slash = name.rfind('/').map(|i| i as i64).unwrap_or(-1);
    match name.rfind(':') {
        Some(i) if (i as i64) > slash => (name[..i].to_string(), name[i + 1..].to_string()),
        _ => (name.to_string(), "latest".to_string()),
    }
}

