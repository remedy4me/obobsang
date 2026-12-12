//! Native SiYuan notebook envelopes. The authenticated JSON bytes use Go
//! struct order, not the lexicographic order of serde_json::Value.
use super::{AUTH, INVALID, parse};
use crate::{Error, Result};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, Payload, rand_core::RngCore},
};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2_10::{Digest, Sha256};
use zeroize::Zeroizing;

const HEADER: &[u8; 7] = b"SENC\x01\x01\x0c";
const VERIFY: &str = "siyuan:kek-verifier";
const MAGIC: &[u8] = b"siyuan-encrypted-notebook";
pub(super) type Key = Zeroizing<[u8; 32]>;

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| Error::Invalid("随机数生成失败"))?;
    Ok(bytes)
}

pub(super) fn decode(value: &str) -> Result<Vec<u8>> {
    STANDARD.decode(value).map_err(|_| INVALID)
}

pub(super) fn encode(data: &[u8]) -> String {
    STANDARD.encode(data)
}

pub(super) fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(data.len() * 2);
    for b in data {
        write!(text, "{b:02x}").expect("string");
    }
    text
}

fn nonce(envelope: &[u8]) -> Result<&[u8]> {
    if !envelope.starts_with(HEADER) || envelope.len() < 35 {
        return Err(INVALID);
    }
    Ok(&envelope[7..19])
}

pub(super) fn seal(key: &Key, purpose: &str, msg: &[u8]) -> Result<Vec<u8>> {
    let iv = random::<12>()?;
    let aad = [HEADER.as_slice(), purpose.as_bytes()].concat();
    let cipher = Aes256Gcm::new((&**key).into());
    let data = cipher
        .encrypt(Nonce::from_slice(&iv), Payload { msg, aad: &aad })
        .map_err(|_| AUTH)?;
    Ok([HEADER.as_slice(), &iv, &data].concat())
}

pub(super) fn open(key: &Key, purpose: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let iv = nonce(sealed)?;
    let aad = [HEADER.as_slice(), purpose.as_bytes()].concat();
    let cipher = Aes256Gcm::new((&**key).into());
    cipher
        .decrypt(
            Nonce::from_slice(iv),
            Payload {
                msg: &sealed[19..],
                aad: &aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| AUTH)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Costs {
    memory: u32,
    iterations: u32,
    parallelism: u8,
    key_length: u32,
}

impl Costs {
    fn derive(&self, password: &str, salt: &[u8]) -> Result<Key> {
        if !(65536..=262144).contains(&self.memory)
            || !(3..=10).contains(&self.iterations)
            || !(1..=16).contains(&self.parallelism)
            || self.key_length != 32
            || salt.len() != 16
            || password.is_empty()
            || password.len() > 8192
        {
            return Err(INVALID);
        }
        let params = Params::new(
            self.memory,
            self.iterations,
            self.parallelism.into(),
            Some(32),
        )
        .map_err(|_| INVALID)?;
        let mut out = Zeroizing::new([0; 32]);
        let mut blocks = Zeroizing::new(Vec::<Block>::new());
        let n = params.block_count();
        blocks
            .try_reserve_exact(n)
            .map_err(|_| Error::Invalid("派生主密钥所需的内存不足"))?;
        blocks.resize(n, Block::default());
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(password.as_bytes(), salt, out.as_mut(), &mut *blocks)
            .map_err(|_| INVALID)?;
        Ok(out)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Backup {
    enabled: bool,
    master_salt: String,
    kdf_params: Costs,
    kek_verifier: String,
    verifier_nonce: String,
    auto_lock_minutes: i64,
    spec: u32,
    #[serde(rename = "backupID")]
    backup_id: String,
    created_at: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    checksum: String,
    #[serde(rename = "kekMAC", skip_serializing_if = "String::is_empty")]
    kek_mac: String,
    #[serde(rename = "historyKEKs", default, skip_serializing_if = "Vec::is_empty")]
    history: Vec<String>,
}

impl Backup {
    fn mac(&self, kek: &Key) -> Result<Hmac<Sha256>> {
        let mut h = <Hmac<Sha256> as Mac>::new_from_slice(kek.as_ref()).map_err(|_| INVALID)?;
        h.update(&serde_json::to_vec(self).map_err(|_| INVALID)?);
        Ok(h)
    }

    fn checksum(&self) -> Result<String> {
        Ok(hex(&Sha256::digest(
            serde_json::to_vec(self).map_err(|_| INVALID)?,
        )))
    }

    fn authenticate(mut self, password: &str) -> Result<(Key, Vec<String>)> {
        if !self.enabled
            || self.spec != 1
            || self.created_at <= 0
            || self.history.len() > 256
            || self.backup_id.is_empty()
            || self.backup_id.len() > 64
            || !self
                .backup_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(INVALID);
        }
        // The original kernel deliberately excludes device-local idle time.
        self.auto_lock_minutes = 0;
        let mac = decode(&std::mem::take(&mut self.kek_mac))?;
        let checksum = std::mem::take(&mut self.checksum);
        if checksum != self.checksum()? || mac.len() != 32 {
            return Err(AUTH);
        }
        self.checksum = checksum;
        let verifier = decode(&self.kek_verifier)?;
        if decode(&self.verifier_nonce)? != nonce(&verifier)? {
            return Err(AUTH);
        }
        let kek = self
            .kdf_params
            .derive(password, &decode(&self.master_salt)?)?;
        self.mac(&kek)?.verify_slice(&mac).map_err(|_| AUTH)?;
        if open(&kek, VERIFY, &verifier)?.as_slice() != MAGIC {
            return Err(AUTH);
        }
        Ok((kek, self.history))
    }

    fn new(password: &str) -> Result<(Self, Key)> {
        let salt = random::<16>()?;
        let costs = Costs {
            memory: 65536,
            iterations: 3,
            parallelism: 4,
            key_length: 32,
        };
        let kek = costs.derive(password, &salt)?;
        let verifier = seal(&kek, VERIFY, MAGIC)?;
        let mut data = Backup {
            enabled: true,
            master_salt: encode(&salt),
            kdf_params: costs,
            kek_verifier: encode(&verifier),
            verifier_nonce: encode(nonce(&verifier)?),
            auto_lock_minutes: 0,
            spec: 1,
            backup_id: hex(&random::<8>()?),
            created_at: chrono::Utc::now().timestamp(),
            checksum: String::new(),
            kek_mac: String::new(),
            history: vec![],
        };
        data.checksum = data.checksum()?;
        data.kek_mac = encode(&data.mac(&kek)?.finalize().into_bytes());
        data.auto_lock_minutes = 5;
        Ok((data, kek))
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct BoxCrypt {
    spec: u32,
    #[serde(rename = "wrappedDEK")]
    wrapped_dek: String,
    wrap_nonce: String,
    metadata: String,
    created_at: i64,
}

pub(super) struct Keys {
    pub file: Key,
    pub av: Key,
    pub asset: Key,
    metadata: Key,
}

fn array(bytes: Zeroizing<Vec<u8>>) -> Result<Key> {
    Ok(Zeroizing::new(
        bytes.as_slice().try_into().map_err(|_| AUTH)?,
    ))
}

impl Keys {
    fn derive(dek: Key) -> Result<Self> {
        let hk = Hkdf::<Sha256>::new(None, dek.as_ref());
        let subkey = |info: &[u8]| -> Result<Key> {
            let mut key = Zeroizing::new([0; 32]);
            hk.expand(info, key.as_mut()).map_err(|_| INVALID)?;
            Ok(key)
        };
        Ok(Self {
            file: subkey(b"siyuan/file")?,
            asset: subkey(b"siyuan/asset")?,
            av: subkey(b"siyuan/av")?,
            metadata: subkey(b"siyuan/box-metadata")?,
        })
    }

    pub(super) fn create(
        id: &str,
        password: &str,
        metadata: &[u8],
    ) -> Result<(Self, Backup, BoxCrypt)> {
        let (backup, kek) = Backup::new(password)?;
        let dek = Zeroizing::new(random::<32>()?);
        let wrapped = seal(&kek, &format!("siyuan:wrapped-dek:{id}"), dek.as_ref())?;
        let keys = Self::derive(dek)?;
        let hidden = seal(
            &keys.metadata,
            &format!("siyuan:box-metadata:{id}"),
            metadata,
        )?;
        let crypt = BoxCrypt {
            spec: 1,
            wrapped_dek: encode(&wrapped),
            wrap_nonce: encode(nonce(&wrapped)?),
            metadata: encode(&hidden),
            created_at: chrono::Utc::now().timestamp_millis(),
        };
        Ok((keys, backup, crypt))
    }

    pub(super) fn load(
        id: &str,
        password: &str,
        raw: &[u8],
        crypt: BoxCrypt,
    ) -> Result<(Self, Zeroizing<Vec<u8>>)> {
        let wrapped = decode(&crypt.wrapped_dek)?;
        if crypt.spec != 1
            || crypt.created_at <= 0
            || nonce(&wrapped)? != decode(&crypt.wrap_nonce)?
        {
            return Err(INVALID);
        }
        let (kek, history) = parse::<Backup>(raw)?.authenticate(password)?;
        let aad = format!("siyuan:wrapped-dek:{id}");
        let mut key = open(&kek, &aad, &wrapped).ok();
        // A password rotation can leave a valid older DEK envelope in a snapshot.
        // Only authenticated historical KEKs from this exact backup are accepted.
        for item in history {
            let previous = array(open(&kek, "siyuan:history-kek:v1", &decode(&item)?)?)?;
            if key.is_none() {
                key = open(&previous, &aad, &wrapped).ok();
            }
        }
        let keys = Self::derive(array(key.ok_or(AUTH)?)?)?;
        let metadata = open(
            &keys.metadata,
            &format!("siyuan:box-metadata:{id}"),
            &decode(&crypt.metadata)?,
        )?;
        Ok((keys, metadata))
    }
}
