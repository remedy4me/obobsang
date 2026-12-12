use crate::{Error, Result};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::io::{Read, Write};
use zeroize::Zeroizing;

pub(super) fn hash(data: &[u8]) -> String {
    hex(&Sha1::digest(data))
}
pub(super) fn random_id() -> Result<String> {
    let mut bytes = [0u8; 32];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| Error::Invalid("生成快照 ID 失败"))?;
    Ok(hash(&bytes))
}

pub(super) fn key(secret: &str) -> Result<Aes256Gcm> {
    // Equivalent to gulu.Str.RemoveInvisible followed by strings.TrimSpace.
    let invisible = Regex::new(r"[\p{C}\p{Z}&&[^　 ]]").expect("Unicode categories");
    let mut normalized = Zeroizing::new(secret.replace('\u{a0}', " "));
    normalized.retain(|c| !invisible.is_match(c.encode_utf8(&mut [0; 4])));
    let password = normalized.trim();
    if password.is_empty() {
        return Err(Error::Invalid("请输入非空口令或原版仓库密钥"));
    }
    if let Ok(raw) = STANDARD.decode(password) {
        let raw = Zeroizing::new(raw);
        if raw.len() == 32 {
            return Ok(Aes256Gcm::new_from_slice(&raw).expect("AES-256 key"));
        }
    }
    let salt = Zeroizing::new(hex(&Sha256::digest(password.as_bytes())));
    let mut data = Zeroizing::new([0u8; 32]);
    let params = scrypt::Params::new(15, 8, 1, 32).expect("SiYuan scrypt parameters");
    scrypt::scrypt(
        password.as_bytes(),
        &salt.as_bytes()[..16],
        &params,
        &mut *data,
    )
    .map_err(|_| Error::Invalid("生成仓库密钥失败"))?;
    Ok(Aes256Gcm::new((&*data).into()))
}

pub(super) fn seal(cipher: &Aes256Gcm, data: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 12];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| Error::Invalid("生成随机数失败"))?;
    let encrypted = cipher
        .encrypt(Nonce::from_slice(&nonce), data)
        .map_err(|_| Error::Invalid("对象加密失败"))?;
    let mut out = Vec::with_capacity(12 + encrypted.len());
    out.extend_from_slice(&nonce);
    out.extend(encrypted);
    Ok(out)
}

pub(super) fn open(cipher: &Aes256Gcm, data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 28 {
        return Err(Error::Invalid("加密对象长度无效"));
    }
    cipher
        .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
        .map_err(|_| Error::Invalid("仓库密钥错误或数据被修改"))
}

pub(super) fn compress(data: &[u8]) -> Result<Vec<u8>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 3)?;
    encoder.window_log(19)?;
    encoder.include_checksum(false)?;
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

pub(super) fn decompress(data: &[u8], limit: u64) -> Result<Vec<u8>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut decoder = zstd::stream::Decoder::new(data)?;
    decoder.window_log_max(24)?;
    let mut plain = Vec::new();
    decoder.take(limit + 1).read_to_end(&mut plain)?;
    if plain.len() as u64 > limit {
        return Err(Error::Invalid("仓库对象解压后超出限制"));
    }
    Ok(plain)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(
        String::with_capacity(bytes.len() * 2),
        |mut result, value| {
            write!(result, "{value:02x}").expect("String write");
            result
        },
    )
}
