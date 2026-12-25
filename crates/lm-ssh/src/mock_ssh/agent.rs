use super::*;

// ---------- mock SSH Agent（Unix socket，真签名） ----------

/// 起一个 mock ssh-agent：持有给定私钥，答 REQUEST_IDENTITIES 与 SIGN_REQUEST。
/// 返回 socket 路径。`fail_sign` 时签名回 FAILURE。
#[cfg(unix)]
pub async fn start_mock_agent(
    dir: &Path,
    keys: Vec<PrivateKey>,
    fail_sign: bool,
) -> PathBuf {
    let _ = dir;
    // macOS unix socket 路径上限 104 字节，临时目录太长，用 /tmp 短路径
    let sock = PathBuf::from(format!("/tmp/lma-{}-{}.sock", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() % 1_000_000).unwrap_or(0)));
    let _ = std::fs::remove_file(&sock);
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let keys = keys.clone();
            tokio::spawn(async move {
                loop {
                    let mut len_buf = [0u8; 4];
                    if stream.read_exact(&mut len_buf).await.is_err() {
                        break;
                    }
                    let len = u32::from_be_bytes(len_buf) as usize;
                    let mut body = vec![0u8; len];
                    if stream.read_exact(&mut body).await.is_err() {
                        break;
                    }
                    let resp = agent_reply(&body, &keys, fail_sign);
                    let mut frame = (resp.len() as u32).to_be_bytes().to_vec();
                    frame.extend_from_slice(&resp);
                    if stream.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    sock
}

pub(super) fn ssh_string(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
}

pub(super) fn read_ssh_string(buf: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    if buf.len() < *pos + 4 {
        return None;
    }
    let len = u32::from_be_bytes(buf[*pos..*pos + 4].try_into().unwrap()) as usize;
    *pos += 4;
    if buf.len() < *pos + len {
        return None;
    }
    let out = buf[*pos..*pos + len].to_vec();
    *pos += len;
    Some(out)
}

pub(super) fn agent_reply(body: &[u8], keys: &[PrivateKey], fail_sign: bool) -> Vec<u8> {
    match body.first() {
        Some(11) => {
            // REQUEST_IDENTITIES -> IDENTITIES_ANSWER(12)
            let mut resp = vec![12u8];
            resp.extend_from_slice(&(keys.len() as u32).to_be_bytes());
            for key in keys {
                let blob = key.public_key().to_bytes().unwrap_or_default();
                ssh_string(&mut resp, &blob);
                ssh_string(&mut resp, b"mock-agent-key");
            }
            resp
        }
        Some(13) => {
            // SIGN_REQUEST: string keyblob, string data, u32 flags
            if fail_sign {
                return vec![5]; // FAILURE
            }
            let mut pos = 1usize;
            let Some(_keyblob) = read_ssh_string(body, &mut pos) else {
                return vec![5];
            };
            let Some(data) = read_ssh_string(body, &mut pos) else {
                return vec![5];
            };
            let Some(key) = keys.first() else {
                return vec![5];
            };
            use russh::keys::signature::Signer;
            let Ok(sig) = key.try_sign(&data) else {
                return vec![5];
            };
            let mut blob = Vec::new();
            ssh_string(&mut blob, sig.algorithm().as_str().as_bytes());
            ssh_string(&mut blob, sig.as_bytes());
            let mut resp = vec![14u8]; // SIGN_RESPONSE
            ssh_string(&mut resp, &blob);
            resp
        }
        _ => vec![5],
    }
}

/// 生成一把 ed25519 私钥（测试用）。
pub fn gen_key() -> PrivateKey {
    PrivateKey::random(&mut OsRng, Algorithm::Ed25519).unwrap()
}

pub fn key_fingerprint(key: &PrivateKey) -> String {
    key.public_key().fingerprint(HashAlg::Sha256).to_string()
}

pub fn key_pem(key: &PrivateKey) -> String {
    key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .unwrap()
        .to_string()
}
