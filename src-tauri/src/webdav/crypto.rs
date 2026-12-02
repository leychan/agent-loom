//! 同步包 v1 信封。每次加密使用独立随机 salt 与 nonce。

use std::num::NonZeroU32;

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};

use crate::error::{LoomError, LoomResult};

pub(super) const ENCRYPTED: &str = "agent-loom-encrypted-v1";
const ITERATIONS: u32 = 600_000;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Envelope {
    pub format: String,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn invalid(message: &str) -> LoomError {
    LoomError::Invalid(message.into())
}

fn key(passphrase: Option<&str>, salt: &[u8; 16]) -> LoomResult<aead::LessSafeKey> {
    let passphrase = passphrase
        .filter(|p| !p.is_empty())
        .ok_or_else(|| invalid("请输入 WebDAV 加密主密码"))?;
    let mut bytes = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(ITERATIONS).expect("迭代次数为固定正数"),
        salt,
        passphrase.as_bytes(),
        &mut bytes,
    );
    aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
        .map(aead::LessSafeKey::new)
        .map_err(|_| invalid("无法初始化 WebDAV AES-256 密钥"))
}

pub(super) fn seal(mut bytes: Vec<u8>, passphrase: Option<&str>) -> LoomResult<Vec<u8>> {
    let random = SystemRandom::new();
    let mut salt = [0; 16];
    let mut nonce = [0; 12];
    random
        .fill(&mut salt)
        .and_then(|()| random.fill(&mut nonce))
        .map_err(|_| invalid("无法生成 WebDAV 加密随机数"))?;
    key(passphrase, &salt)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(ENCRYPTED),
            &mut bytes,
        )
        .map_err(|_| invalid("无法加密 WebDAV 同步包"))?;
    serde_json::to_vec(&Envelope {
        format: ENCRYPTED.into(),
        salt: STANDARD.encode(salt),
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(bytes),
    })
    .map_err(|_| invalid("无法编码 WebDAV 加密信封"))
}

pub(super) fn open(envelope: Envelope, passphrase: Option<&str>) -> LoomResult<Vec<u8>> {
    let invalid_envelope = || invalid("WebDAV 加密信封格式无效");
    let salt: [u8; 16] = STANDARD
        .decode(envelope.salt)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(invalid_envelope)?;
    let nonce: [u8; 12] = STANDARD
        .decode(envelope.nonce)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(invalid_envelope)?;
    let mut bytes = STANDARD
        .decode(envelope.ciphertext)
        .map_err(|_| invalid_envelope())?;
    let length = key(passphrase, &salt)?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(ENCRYPTED),
            &mut bytes,
        )
        .map_err(|_| invalid("WebDAV 主密码错误，或加密同步包已损坏"))?
        .len();
    bytes.truncate(length);
    Ok(bytes)
}
