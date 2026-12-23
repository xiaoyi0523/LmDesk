use super::*;

// ---------------------------------------------------------------------------
// 加密小工具
// ---------------------------------------------------------------------------

pub(crate) const VERIFIER_PLAINTEXT: &str = "lm-core:master-password-verifier:v1";
pub(crate) const META_SALT: &str = "kdf_salt";
pub(crate) const META_VERIFIER: &str = "verifier";

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Argon2id（默认参数）由主密码 + 盐派生 32 字节密钥。
pub(crate) fn derive_key(master_password: &str, salt: &[u8]) -> Result<[u8; 32]> {
    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(master_password.as_bytes(), salt, &mut key)
        .map_err(|e| CoreError::Encryption(format!("密钥派生失败: {e}")))?;
    Ok(key)
}

/// AES-256-GCM 加密，返回 base64(nonce ‖ 密文)。
pub(crate) fn encrypt_str(key: &[u8; 32], plaintext: &str) -> Result<String> {
    encrypt_with(&Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key)), plaintext)
}

/// 用已构造的 cipher 加密（列表解密/加密上千条时避免逐条重做密钥扩展）。
pub(crate) fn encrypt_with(cipher: &Aes256Gcm, plaintext: &str) -> Result<String> {
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes())
        .map_err(|e| CoreError::Encryption(e.to_string()))?;
    let mut blob = Vec::with_capacity(nonce_bytes.len() + ciphertext.len());
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&ciphertext);
    Ok(BASE64.encode(blob))
}

/// 解密 [`encrypt_str`] 的产物；主密码不对或数据损坏时返回
/// [`CoreError::DecryptionFailed`]。
pub(crate) fn decrypt_str(key: &[u8; 32], encoded: &str) -> Result<String> {
    decrypt_with(&Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key)), encoded)
}

pub(crate) fn decrypt_with(cipher: &Aes256Gcm, encoded: &str) -> Result<String> {
    let blob = BASE64
        .decode(encoded.trim())
        .map_err(|_| CoreError::DecryptionFailed)?;
    if blob.len() <= 12 {
        return Err(CoreError::DecryptionFailed);
    }
    let (nonce_bytes, ciphertext) = blob.split_at(12);
    let plaintext = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| CoreError::DecryptionFailed)?;
    String::from_utf8(plaintext).map_err(|_| CoreError::DecryptionFailed)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_and_roundtrip_and_tamper() {
        assert!(now_secs() > 0 && now_millis() >= now_secs() * 1000);
        // 盐太短派生失败
        assert!(derive_key("pw", b"short").is_err());
        let key = derive_key("pw", &[7u8; 16]).unwrap();
        let key2 = derive_key("pw", &[7u8; 16]).unwrap();
        assert_eq!(key, key2);
        let enc = encrypt_str(&key, "秘密内容").unwrap();
        assert_eq!(decrypt_str(&key, &enc).unwrap(), "秘密内容");
        assert_eq!(decrypt_str(&key, &format!(" {enc} ")).unwrap(), "秘密内容");
        // 坏 base64 / 太短 / 篡改 / 错钥
        assert!(decrypt_str(&key, "!!!").is_err());
        assert!(decrypt_str(&key, &BASE64.encode([0u8; 12])).is_err());
        let mut blob = BASE64.decode(&enc).unwrap();
        let last = blob.len() - 1;
        blob[last] ^= 1;
        assert!(decrypt_str(&key, &BASE64.encode(&blob)).is_err());
        let other = derive_key("other", &[7u8; 16]).unwrap();
        assert!(decrypt_str(&other, &enc).is_err());
        // 空明文往返
        let enc = encrypt_str(&key, "").unwrap();
        assert_eq!(decrypt_str(&key, &enc).unwrap(), "");
    }
}
