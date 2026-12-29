//! Pure-Rust OOXML Standard & Agile Encryption decryptor (`MS-OFFCRYPTO`).
//!
//! Supports:
//! - **Agile Encryption** (version `4.4`, `flags == 0x40`): AES-128/192/256-CBC with
//!   SHA-1/SHA-256/SHA-384/SHA-512 spin-count key derivation and per-4096-byte-segment IVs.
//! - **Standard Encryption** (version `2.2`/`3.2`/`4.2`): AES-128/192/256-ECB with
//!   50,000-round SHA-1 + `X1`/`X2` key derivation.

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use aes::{Aes128, Aes192, Aes256};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use ecb::cipher::KeyInit;
use oxpage_model::{LimitError, SecurityLimits};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::{Sha256, Sha384, Sha512};

const AGILE_BLOCK_KEY_VERIFIER_HASH_INPUT: [u8; 8] =
    [0xFE, 0xA7, 0xD2, 0x76, 0x3B, 0x4B, 0x9E, 0x79];
const AGILE_BLOCK_KEY_VERIFIER_HASH_VALUE: [u8; 8] =
    [0xD7, 0xAA, 0x0F, 0x6D, 0x30, 0x61, 0x34, 0x4E];
const AGILE_BLOCK_KEY_ENCRYPTED_KEY_VALUE: [u8; 8] =
    [0x14, 0x6E, 0x0B, 0xE7, 0xAB, 0xAC, 0xD0, 0xD6];

const AGILE_SEGMENT_SIZE: usize = 4096;
const STANDARD_SPIN_COUNT: u32 = 50_000;
const MAX_AGILE_SPIN_COUNT: u32 = 10_000_000;

/// Returns `true` if `bytes` is an OLE2/CFBF container holding both `EncryptionInfo`
/// and `EncryptedPackage` streams (i.e. an MS-OFFCRYPTO encrypted OOXML package).
pub fn is_encrypted_ooxml(bytes: &[u8]) -> bool {
    if !CfbfArchive::is_cfbf(bytes) {
        return false;
    }
    let Ok(archive) = CfbfArchive::parse(bytes) else {
        return false;
    };
    archive.has_stream_ignore_case("EncryptionInfo")
        && archive.has_stream_ignore_case("EncryptedPackage")
}

/// Decrypt an MS-OFFCRYPTO encrypted OOXML container (`EncryptionInfo` + `EncryptedPackage`)
/// into its original ZIP bytes.
pub fn decrypt_ooxml(bytes: &[u8], password: &str) -> Result<Vec<u8>, LegacyError> {
    decrypt_ooxml_with_limits(bytes, password, &SecurityLimits::default())
}

/// Decrypt an MS-OFFCRYPTO encrypted OOXML container enforcing explicit `SecurityLimits`.
pub fn decrypt_ooxml_with_limits(
    bytes: &[u8],
    password: &str,
    limits: &SecurityLimits,
) -> Result<Vec<u8>, LegacyError> {
    let archive = CfbfArchive::parse_with_limits(bytes, limits)?;
    let enc_info = archive.read_stream_ignore_case("EncryptionInfo")?;
    let enc_pkg = archive.read_stream_ignore_case("EncryptedPackage")?;

    if enc_info.len() < 8 {
        return Err(LegacyError::Decryption(
            "EncryptionInfo stream too short".into(),
        ));
    }
    if enc_pkg.len() < 8 {
        return Err(LegacyError::Decryption(
            "EncryptedPackage stream too short".into(),
        ));
    }

    let ver_major = u16::from_le_bytes([enc_info[0], enc_info[1]]);
    let ver_minor = u16::from_le_bytes([enc_info[2], enc_info[3]]);
    let flags = u32::from_le_bytes([enc_info[4], enc_info[5], enc_info[6], enc_info[7]]);

    if ver_major == 4 && ver_minor == 4 && flags == 0x0000_0040 {
        decrypt_agile(&enc_info[8..], &enc_pkg, password, limits)
    } else if matches!(ver_major, 2..=4) && ver_minor == 2 {
        decrypt_standard(&enc_info[8..], &enc_pkg, password, limits)
    } else {
        Err(LegacyError::Unsupported(format!(
            "unsupported OOXML encryption version {ver_major}.{ver_minor} (flags=0x{flags:08X})"
        )))
    }
}

// ---------------------------------------------------------------------------
// Agile Encryption (MS-OFFCRYPTO §2.3.4.10 - §2.3.4.15)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HashAlg {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl HashAlg {
    fn from_name(name: &str) -> Result<Self, LegacyError> {
        match name.trim().to_ascii_uppercase().as_str() {
            "SHA1" | "SHA-1" => Ok(Self::Sha1),
            "SHA256" | "SHA-256" => Ok(Self::Sha256),
            "SHA384" | "SHA-384" => Ok(Self::Sha384),
            "SHA512" | "SHA-512" => Ok(Self::Sha512),
            other => Err(LegacyError::Unsupported(format!(
                "unsupported Agile hashAlgorithm: {other}"
            ))),
        }
    }

    fn digest_len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    fn hash(self, chunks: &[&[u8]]) -> Vec<u8> {
        match self {
            Self::Sha1 => {
                let mut h = Sha1::new();
                for c in chunks {
                    h.update(c);
                }
                h.finalize().to_vec()
            }
            Self::Sha256 => {
                let mut h = Sha256::new();
                for c in chunks {
                    h.update(c);
                }
                h.finalize().to_vec()
            }
            Self::Sha384 => {
                let mut h = Sha384::new();
                for c in chunks {
                    h.update(c);
                }
                h.finalize().to_vec()
            }
            Self::Sha512 => {
                let mut h = Sha512::new();
                for c in chunks {
                    h.update(c);
                }
                h.finalize().to_vec()
            }
        }
    }
}

#[derive(Debug)]
struct AgileKeyData {
    block_size: usize,
    key_bits: usize,
    hash_alg: HashAlg,
    salt_value: Vec<u8>,
}

#[derive(Debug)]
struct AgilePasswordKeyEncryptor {
    spin_count: u32,
    salt_size: usize,
    block_size: usize,
    key_bits: usize,
    hash_size: usize,
    hash_alg: HashAlg,
    salt_value: Vec<u8>,
    encrypted_verifier_hash_input: Vec<u8>,
    encrypted_verifier_hash_value: Vec<u8>,
    encrypted_key_value: Vec<u8>,
}

fn parse_agile_xml(
    xml_bytes: &[u8],
) -> Result<(AgileKeyData, AgilePasswordKeyEncryptor), LegacyError> {
    // Trim any trailing NUL bytes sometimes present after XML
    let trimmed = xml_bytes
        .iter()
        .rposition(|&b| b != 0)
        .map_or(&[][..], |end| &xml_bytes[..=end]);
    let xml_str = std::str::from_utf8(trimmed)
        .map_err(|e| LegacyError::Decryption(format!("invalid UTF-8 in Agile XML: {e}")))?;

    let mut reader = Reader::from_str(xml_str);
    let mut buf = Vec::new();
    let mut key_data: Option<AgileKeyData> = None;
    let mut pke: Option<AgilePasswordKeyEncryptor> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let qname = e.name();
                let lname = local_name(qname.as_ref());
                if lname == b"keyData" {
                    let cipher = attr_str(e, b"cipherAlgorithm").unwrap_or_default();
                    if !cipher.eq_ignore_ascii_case("AES") {
                        return Err(LegacyError::Unsupported(format!(
                            "unsupported Agile cipherAlgorithm: {cipher}"
                        )));
                    }
                    let chaining = attr_str(e, b"cipherChaining").unwrap_or_default();
                    if !chaining.is_empty() && chaining != "ChainingModeCBC" {
                        return Err(LegacyError::Unsupported(format!(
                            "unsupported Agile cipherChaining: {chaining}"
                        )));
                    }
                    let block_size = attr_usize(e, b"blockSize").unwrap_or(16);
                    let key_bits = attr_usize(e, b"keyBits").unwrap_or(256);
                    let hash_alg =
                        HashAlg::from_name(&attr_str(e, b"hashAlgorithm").unwrap_or_default())?;
                    let salt_value = attr_b64(e, b"saltValue")?;
                    key_data = Some(AgileKeyData {
                        block_size,
                        key_bits,
                        hash_alg,
                        salt_value,
                    });
                } else if lname == b"encryptedKey" {
                    let cipher = attr_str(e, b"cipherAlgorithm").unwrap_or_default();
                    if !cipher.is_empty() && !cipher.eq_ignore_ascii_case("AES") {
                        return Err(LegacyError::Unsupported(format!(
                            "unsupported Agile keyEncryptor cipherAlgorithm: {cipher}"
                        )));
                    }
                    let spin_count = attr_u32(e, b"spinCount").unwrap_or(100_000);
                    if spin_count > MAX_AGILE_SPIN_COUNT {
                        return Err(LegacyError::Decryption(format!(
                            "Agile spinCount {spin_count} exceeds safety cap"
                        )));
                    }
                    let salt_size = attr_usize(e, b"saltSize").unwrap_or(16);
                    let block_size = attr_usize(e, b"blockSize").unwrap_or(16);
                    let key_bits = attr_usize(e, b"keyBits").unwrap_or(256);
                    let hash_alg =
                        HashAlg::from_name(&attr_str(e, b"hashAlgorithm").unwrap_or_default())?;
                    let hash_size = attr_usize(e, b"hashSize").unwrap_or(hash_alg.digest_len());
                    let salt_value = attr_b64(e, b"saltValue")?;
                    let encrypted_verifier_hash_input = attr_b64(e, b"encryptedVerifierHashInput")?;
                    let encrypted_verifier_hash_value = attr_b64(e, b"encryptedVerifierHashValue")?;
                    let encrypted_key_value = attr_b64(e, b"encryptedKeyValue")?;
                    pke = Some(AgilePasswordKeyEncryptor {
                        spin_count,
                        salt_size,
                        block_size,
                        key_bits,
                        hash_size,
                        hash_alg,
                        salt_value,
                        encrypted_verifier_hash_input,
                        encrypted_verifier_hash_value,
                        encrypted_key_value,
                    });
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(LegacyError::Decryption(format!(
                    "Agile EncryptionInfo XML parse error: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    let kd =
        key_data.ok_or_else(|| LegacyError::Decryption("missing <keyData> in Agile XML".into()))?;
    let pe =
        pke.ok_or_else(|| LegacyError::Decryption("missing <p:encryptedKey> in Agile XML".into()))?;
    Ok((kd, pe))
}

fn decrypt_agile(
    xml_bytes: &[u8],
    enc_pkg: &[u8],
    password: &str,
    limits: &SecurityLimits,
) -> Result<Vec<u8>, LegacyError> {
    let (key_data, pke) = parse_agile_xml(xml_bytes)?;
    if key_data.block_size != 16 || pke.block_size != 16 {
        return Err(LegacyError::Unsupported(
            "only 16-byte AES block size is supported".into(),
        ));
    }

    let pw_utf16 = encode_password_utf16le(password);
    let mut h = pke.hash_alg.hash(&[&pke.salt_value, &pw_utf16]);
    for i in 0..pke.spin_count {
        h = pke.hash_alg.hash(&[&i.to_le_bytes(), &h]);
    }

    let pke_key_len = pke.key_bits / 8;
    let iv = pad_or_truncate(&pke.salt_value, pke.block_size, 0x36);

    // 1. Decrypt verifierHashInput and hash it
    let key_vhi = derive_agile_key(
        &h,
        &AGILE_BLOCK_KEY_VERIFIER_HASH_INPUT,
        pke_key_len,
        pke.hash_alg,
    );
    let mut vhi_plain = aes_cbc_decrypt(&key_vhi, &iv, &pke.encrypted_verifier_hash_input)?;
    if vhi_plain.len() < pke.salt_size {
        return Err(LegacyError::Decryption(
            "decrypted verifierHashInput shorter than saltSize".into(),
        ));
    }
    vhi_plain.truncate(pke.salt_size);
    let expected_hash = pke.hash_alg.hash(&[&vhi_plain]);

    // 2. Decrypt verifierHashValue and verify password
    let key_vhv = derive_agile_key(
        &h,
        &AGILE_BLOCK_KEY_VERIFIER_HASH_VALUE,
        pke_key_len,
        pke.hash_alg,
    );
    let vhv_plain = aes_cbc_decrypt(&key_vhv, &iv, &pke.encrypted_verifier_hash_value)?;
    let cmp_len = pke.hash_size.min(expected_hash.len());
    if vhv_plain.len() < cmp_len
        || !constant_time_eq(&expected_hash[..cmp_len], &vhv_plain[..cmp_len])
    {
        return if password.is_empty() {
            Err(LegacyError::PasswordRequired)
        } else {
            Err(LegacyError::InvalidPassword)
        };
    }

    // 3. Unwrap package secret key
    let key_ekv = derive_agile_key(
        &h,
        &AGILE_BLOCK_KEY_ENCRYPTED_KEY_VALUE,
        pke_key_len,
        pke.hash_alg,
    );
    let secret_key_raw = aes_cbc_decrypt(&key_ekv, &iv, &pke.encrypted_key_value)?;
    let pkg_key_len = key_data.key_bits / 8;
    if secret_key_raw.len() < pkg_key_len {
        return Err(LegacyError::Decryption(
            "unwrapped secret key shorter than keyData.keyBits".into(),
        ));
    }
    let secret_key = &secret_key_raw[..pkg_key_len];

    // 4. Decrypt EncryptedPackage in 4096-byte segments
    let orig_size = u64::from_le_bytes([
        enc_pkg[0], enc_pkg[1], enc_pkg[2], enc_pkg[3], enc_pkg[4], enc_pkg[5], enc_pkg[6],
        enc_pkg[7],
    ]);
    if orig_size > limits.max_total_uncompressed_bytes {
        return Err(LegacyError::Limit(LimitError::ArchiveTooLarge {
            total: orig_size,
            limit: limits.max_total_uncompressed_bytes,
        }));
    }
    let ciphertext = &enc_pkg[8..];
    if orig_size > ciphertext.len() as u64 {
        return Err(LegacyError::Decryption(
            "EncryptedPackage original size exceeds ciphertext length".into(),
        ));
    }

    let mut out = Vec::with_capacity(ciphertext.len());
    for (seg_idx, seg) in ciphertext.chunks(AGILE_SEGMENT_SIZE).enumerate() {
        let seg_idx_u32 = u32::try_from(seg_idx).map_err(|_| {
            LegacyError::Decryption("EncryptedPackage segment index overflow".into())
        })?;
        let seg_iv_hash = key_data
            .hash_alg
            .hash(&[&key_data.salt_value, &seg_idx_u32.to_le_bytes()]);
        let seg_iv = pad_or_truncate(&seg_iv_hash, key_data.block_size, 0x36);
        let plain_seg = aes_cbc_decrypt(secret_key, &seg_iv, seg)?;
        out.extend_from_slice(&plain_seg);
    }

    out.truncate(orig_size as usize);
    Ok(out)
}

fn derive_agile_key(h_spin: &[u8], block_key: &[u8], key_len: usize, alg: HashAlg) -> Vec<u8> {
    let h_final = alg.hash(&[h_spin, block_key]);
    pad_or_truncate(&h_final, key_len, 0x36)
}

// ---------------------------------------------------------------------------
// Standard Encryption (MS-OFFCRYPTO §2.3.4.5 - §2.3.4.9)
// ---------------------------------------------------------------------------

fn decrypt_standard(
    info_body: &[u8],
    enc_pkg: &[u8],
    password: &str,
    limits: &SecurityLimits,
) -> Result<Vec<u8>, LegacyError> {
    if info_body.len() < 4 {
        return Err(LegacyError::Decryption(
            "truncated Standard EncryptionHeader size".into(),
        ));
    }
    let header_size =
        u32::from_le_bytes([info_body[0], info_body[1], info_body[2], info_body[3]]) as usize;
    let header_end = 4usize
        .checked_add(header_size)
        .ok_or_else(|| LegacyError::Decryption("Standard EncryptionHeader overflow".into()))?;
    if header_end > info_body.len() || header_size < 32 {
        return Err(LegacyError::Decryption(
            "truncated Standard EncryptionHeader".into(),
        ));
    }

    let header = &info_body[4..header_end];
    let alg_id = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let alg_id_hash = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let key_size_bits = u32::from_le_bytes([header[16], header[17], header[18], header[19]]);

    if alg_id_hash != 0 && alg_id_hash != 0x0000_8004 {
        return Err(LegacyError::Unsupported(format!(
            "unsupported Standard hash algorithm ID: 0x{alg_id_hash:08X}"
        )));
    }
    if alg_id != 0 && !matches!(alg_id, 0x0000_660E..=0x0000_6610) {
        return Err(LegacyError::Unsupported(format!(
            "unsupported Standard cipher algorithm ID: 0x{alg_id:08X}"
        )));
    }

    let key_len = match key_size_bits {
        0 | 128 => 16usize,
        192 => 24usize,
        256 => 32usize,
        other => {
            return Err(LegacyError::Unsupported(format!(
                "unsupported Standard AES key size: {other} bits"
            )));
        }
    };

    let verifier = &info_body[header_end..];
    // saltSize (4) + salt (16) + encryptedVerifier (16) + verifierHashSize (4) + encryptedVerifierHash (32) = 72
    if verifier.len() < 72 {
        return Err(LegacyError::Decryption(
            "truncated Standard EncryptionVerifier".into(),
        ));
    }
    let salt_size = u32::from_le_bytes([verifier[0], verifier[1], verifier[2], verifier[3]]);
    if salt_size != 16 {
        return Err(LegacyError::Decryption(format!(
            "unexpected Standard saltSize: {salt_size}"
        )));
    }
    let salt = &verifier[4..20];
    let enc_verifier = &verifier[20..36];
    let verifier_hash_size =
        u32::from_le_bytes([verifier[36], verifier[37], verifier[38], verifier[39]]) as usize;
    let enc_verifier_hash = &verifier[40..72];

    let key = derive_standard_key(salt, password, key_len);

    // Verify password via AES-ECB
    let verifier_plain = aes_ecb_decrypt(&key, enc_verifier)?;
    let verifier_hash_plain = aes_ecb_decrypt(&key, enc_verifier_hash)?;
    let expected_hash = Sha1::digest(&verifier_plain);
    let cmp_len = verifier_hash_size
        .min(expected_hash.len())
        .min(verifier_hash_plain.len());
    if cmp_len == 0 || !constant_time_eq(&expected_hash[..cmp_len], &verifier_hash_plain[..cmp_len])
    {
        return if password.is_empty() {
            Err(LegacyError::PasswordRequired)
        } else {
            Err(LegacyError::InvalidPassword)
        };
    }

    // Decrypt EncryptedPackage via AES-ECB
    let orig_size = u64::from_le_bytes([
        enc_pkg[0], enc_pkg[1], enc_pkg[2], enc_pkg[3], enc_pkg[4], enc_pkg[5], enc_pkg[6],
        enc_pkg[7],
    ]);
    if orig_size > limits.max_total_uncompressed_bytes {
        return Err(LegacyError::Limit(LimitError::ArchiveTooLarge {
            total: orig_size,
            limit: limits.max_total_uncompressed_bytes,
        }));
    }
    let ciphertext = &enc_pkg[8..];
    if orig_size > ciphertext.len() as u64 {
        return Err(LegacyError::Decryption(
            "EncryptedPackage original size exceeds ciphertext length".into(),
        ));
    }

    let mut plain = aes_ecb_decrypt(&key, ciphertext)?;
    plain.truncate(orig_size as usize);
    Ok(plain)
}

/// Derive AES key for MS-OFFCRYPTO Standard Encryption (§2.3.4.7).
fn derive_standard_key(salt: &[u8], password: &str, key_len: usize) -> Vec<u8> {
    let pw_utf16 = encode_password_utf16le(password);
    let mut hasher = Sha1::new();
    hasher.update(salt);
    hasher.update(&pw_utf16);
    let mut h: [u8; 20] = hasher.finalize().into();

    for i in 0..STANDARD_SPIN_COUNT {
        let mut iter_h = Sha1::new();
        iter_h.update(i.to_le_bytes());
        iter_h.update(h);
        h = iter_h.finalize().into();
    }

    let mut block_h = Sha1::new();
    block_h.update(h);
    block_h.update(0u32.to_le_bytes());
    let h_final: [u8; 20] = block_h.finalize().into();

    // X1 / X2 key derivation padding
    let mut buf1 = [0x36u8; 64];
    let mut buf2 = [0x5Cu8; 64];
    for i in 0..20 {
        buf1[i] ^= h_final[i];
        buf2[i] ^= h_final[i];
    }
    let x1: [u8; 20] = Sha1::digest(buf1).into();
    let x2: [u8; 20] = Sha1::digest(buf2).into();

    let mut x3 = Vec::with_capacity(40);
    x3.extend_from_slice(&x1);
    x3.extend_from_slice(&x2);
    x3.truncate(key_len);
    x3
}

// ---------------------------------------------------------------------------
// AES-CBC & AES-ECB Primitives & Helpers
// ---------------------------------------------------------------------------

fn aes_cbc_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, LegacyError> {
    if ciphertext.is_empty() {
        return Ok(Vec::new());
    }
    if !ciphertext.len().is_multiple_of(16) {
        return Err(LegacyError::Decryption(format!(
            "AES-CBC ciphertext length {} is not a multiple of 16",
            ciphertext.len()
        )));
    }
    let mut buf = ciphertext.to_vec();
    match key.len() {
        16 => {
            let dec = cbc::Decryptor::<Aes128>::new_from_slices(key, iv)
                .map_err(|e| LegacyError::Decryption(format!("AES-128-CBC init error: {e}")))?;
            dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                .map_err(|e| LegacyError::Decryption(format!("AES-128-CBC decrypt error: {e}")))?;
        }
        24 => {
            let dec = cbc::Decryptor::<Aes192>::new_from_slices(key, iv)
                .map_err(|e| LegacyError::Decryption(format!("AES-192-CBC init error: {e}")))?;
            dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                .map_err(|e| LegacyError::Decryption(format!("AES-192-CBC decrypt error: {e}")))?;
        }
        32 => {
            let dec = cbc::Decryptor::<Aes256>::new_from_slices(key, iv)
                .map_err(|e| LegacyError::Decryption(format!("AES-256-CBC init error: {e}")))?;
            dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                .map_err(|e| LegacyError::Decryption(format!("AES-256-CBC decrypt error: {e}")))?;
        }
        other => {
            return Err(LegacyError::Unsupported(format!(
                "unsupported AES key length: {other} bytes"
            )));
        }
    }
    Ok(buf)
}

fn aes_ecb_decrypt(key: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, LegacyError> {
    if ciphertext.is_empty() {
        return Ok(Vec::new());
    }
    if !ciphertext.len().is_multiple_of(16) {
        return Err(LegacyError::Decryption(format!(
            "AES-ECB ciphertext length {} is not a multiple of 16",
            ciphertext.len()
        )));
    }
    let mut buf = ciphertext.to_vec();
    match key.len() {
        16 => {
            let dec = ecb::Decryptor::<Aes128>::new_from_slice(key)
                .map_err(|e| LegacyError::Decryption(format!("AES-128-ECB init error: {e}")))?;
            dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                .map_err(|e| LegacyError::Decryption(format!("AES-128-ECB decrypt error: {e}")))?;
        }
        24 => {
            let dec = ecb::Decryptor::<Aes192>::new_from_slice(key)
                .map_err(|e| LegacyError::Decryption(format!("AES-192-ECB init error: {e}")))?;
            dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                .map_err(|e| LegacyError::Decryption(format!("AES-192-ECB decrypt error: {e}")))?;
        }
        32 => {
            let dec = ecb::Decryptor::<Aes256>::new_from_slice(key)
                .map_err(|e| LegacyError::Decryption(format!("AES-256-ECB init error: {e}")))?;
            dec.decrypt_padded_mut::<NoPadding>(&mut buf)
                .map_err(|e| LegacyError::Decryption(format!("AES-256-ECB decrypt error: {e}")))?;
        }
        other => {
            return Err(LegacyError::Unsupported(format!(
                "unsupported AES key length: {other} bytes"
            )));
        }
    }
    Ok(buf)
}

fn encode_password_utf16le(password: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(password.len() * 2);
    for u in password.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn pad_or_truncate(input: &[u8], target_len: usize, pad_byte: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(target_len);
    if input.len() >= target_len {
        out.extend_from_slice(&input[..target_len]);
    } else {
        out.extend_from_slice(input);
        out.resize(target_len, pad_byte);
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn local_name(bytes: &[u8]) -> &[u8] {
    match bytes.iter().rposition(|&b| b == b':') {
        Some(pos) => &bytes[pos + 1..],
        None => bytes,
    }
}

fn attr_str(e: &BytesStart<'_>, target: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == target {
            return Some(String::from_utf8_lossy(attr.value.as_ref()).into_owned());
        }
    }
    None
}

fn attr_usize(e: &BytesStart<'_>, target: &[u8]) -> Option<usize> {
    attr_str(e, target).and_then(|s| s.parse::<usize>().ok())
}

fn attr_u32(e: &BytesStart<'_>, target: &[u8]) -> Option<u32> {
    attr_str(e, target).and_then(|s| s.parse::<u32>().ok())
}

fn attr_b64(e: &BytesStart<'_>, target: &[u8]) -> Result<Vec<u8>, LegacyError> {
    let raw = attr_str(e, target).ok_or_else(|| {
        LegacyError::Decryption(format!(
            "missing base64 attribute '{}'",
            String::from_utf8_lossy(target)
        ))
    })?;
    BASE64
        .decode(raw.trim())
        .map_err(|err| LegacyError::Decryption(format!("invalid base64 attribute: {err}")))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod tests {
    use super::*;
    use crate::cfbf::test_writer::build_cfbf_v3;
    use cbc::cipher::BlockEncryptMut;

    fn aes256_cbc_encrypt(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Vec<u8> {
        let padded_len = plaintext.len().div_ceil(16) * 16;
        let mut buf = vec![0u8; padded_len.max(16)];
        buf[..plaintext.len()].copy_from_slice(plaintext);
        let enc = cbc::Encryptor::<Aes256>::new_from_slices(key, iv).unwrap();
        let len = buf.len();
        enc.encrypt_padded_mut::<NoPadding>(&mut buf, len).unwrap();
        buf
    }

    fn aes128_ecb_encrypt(key: &[u8], plaintext: &[u8]) -> Vec<u8> {
        let padded_len = plaintext.len().div_ceil(16) * 16;
        let mut buf = vec![0u8; padded_len.max(16)];
        buf[..plaintext.len()].copy_from_slice(plaintext);
        let enc = ecb::Encryptor::<Aes128>::new_from_slice(key).unwrap();
        let len = buf.len();
        enc.encrypt_padded_mut::<NoPadding>(&mut buf, len).unwrap();
        buf
    }

    /// Build a genuine MS-OFFCRYPTO Agile (AES-256-CBC + SHA-256) encrypted CFBF package.
    pub(crate) fn encrypt_ooxml_agile(plaintext_zip: &[u8], password: &str) -> Vec<u8> {
        let spin_count: u32 = 1000;
        let key_data_salt: [u8; 16] = [
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
            0xFF, 0x01,
        ];
        let pke_salt: [u8; 16] = [
            0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6, 0x07, 0x18, 0x29, 0x3A, 0x4B, 0x5C, 0x6D, 0x7E,
            0x8F, 0x90,
        ];
        let secret_key: [u8; 32] = [0x42u8; 32];
        let verifier_input: [u8; 16] = [0x5Au8; 16];

        let pw_utf16 = encode_password_utf16le(password);
        let mut h = HashAlg::Sha256.hash(&[&pke_salt, &pw_utf16]);
        for i in 0..spin_count {
            h = HashAlg::Sha256.hash(&[&i.to_le_bytes(), &h]);
        }

        let iv = pad_or_truncate(&pke_salt, 16, 0x36);
        let key_vhi = derive_agile_key(
            &h,
            &AGILE_BLOCK_KEY_VERIFIER_HASH_INPUT,
            32,
            HashAlg::Sha256,
        );
        let enc_vhi = aes256_cbc_encrypt(&key_vhi, &iv, &verifier_input);

        let vhi_hash = HashAlg::Sha256.hash(&[&verifier_input]);
        let key_vhv = derive_agile_key(
            &h,
            &AGILE_BLOCK_KEY_VERIFIER_HASH_VALUE,
            32,
            HashAlg::Sha256,
        );
        let enc_vhv = aes256_cbc_encrypt(&key_vhv, &iv, &vhi_hash);

        let key_ekv = derive_agile_key(
            &h,
            &AGILE_BLOCK_KEY_ENCRYPTED_KEY_VALUE,
            32,
            HashAlg::Sha256,
        );
        let enc_kv = aes256_cbc_encrypt(&key_ekv, &iv, &secret_key);

        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption"
            xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
  <keyData saltSize="16" blockSize="16" keyBits="256" hashSize="32"
           cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA256"
           saltValue="{kd_salt}"/>
  <keyEncryptors>
    <keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
      <p:encryptedKey spinCount="{spin_count}" saltSize="16" blockSize="16" keyBits="256" hashSize="32"
                      cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA256"
                      saltValue="{pke_salt}"
                      encryptedVerifierHashInput="{enc_vhi}"
                      encryptedVerifierHashValue="{enc_vhv}"
                      encryptedKeyValue="{enc_kv}"/>
    </keyEncryptor>
  </keyEncryptors>
</encryption>"#,
            kd_salt = BASE64.encode(key_data_salt),
            pke_salt = BASE64.encode(pke_salt),
            enc_vhi = BASE64.encode(&enc_vhi),
            enc_vhv = BASE64.encode(&enc_vhv),
            enc_kv = BASE64.encode(&enc_kv),
        );

        let mut enc_info = Vec::new();
        enc_info.extend_from_slice(&4u16.to_le_bytes()); // major 4
        enc_info.extend_from_slice(&4u16.to_le_bytes()); // minor 4
        enc_info.extend_from_slice(&0x40u32.to_le_bytes()); // Agile flag
        enc_info.extend_from_slice(xml.as_bytes());

        let mut enc_pkg = Vec::new();
        enc_pkg.extend_from_slice(&(plaintext_zip.len() as u64).to_le_bytes());
        for (seg_idx, seg) in plaintext_zip.chunks(AGILE_SEGMENT_SIZE).enumerate() {
            let seg_iv_hash =
                HashAlg::Sha256.hash(&[&key_data_salt, &(seg_idx as u32).to_le_bytes()]);
            let seg_iv = pad_or_truncate(&seg_iv_hash, 16, 0x36);
            let ct = aes256_cbc_encrypt(&secret_key, &seg_iv, seg);
            enc_pkg.extend_from_slice(&ct);
        }

        build_cfbf_v3(&[
            ("EncryptionInfo", &enc_info),
            ("EncryptedPackage", &enc_pkg),
        ])
    }

    /// Build a genuine MS-OFFCRYPTO Standard (AES-128-ECB + SHA-1) encrypted CFBF package.
    pub(crate) fn encrypt_ooxml_standard(plaintext_zip: &[u8], password: &str) -> Vec<u8> {
        let salt: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54,
            0x32, 0x10,
        ];
        let verifier_plain: [u8; 16] = [0x77u8; 16];
        let key = derive_standard_key(&salt, password, 16);

        let enc_verifier = aes128_ecb_encrypt(&key, &verifier_plain);
        let verifier_hash = Sha1::digest(verifier_plain);
        let mut padded_hash = [0u8; 32];
        padded_hash[..20].copy_from_slice(&verifier_hash);
        let enc_verifier_hash = aes128_ecb_encrypt(&key, &padded_hash);

        let mut header = vec![0u8; 32];
        header[0..4].copy_from_slice(&0x24u32.to_le_bytes()); // fCryptoAPI | fAES
        header[8..12].copy_from_slice(&0x0000_660Eu32.to_le_bytes()); // AES-128
        header[12..16].copy_from_slice(&0x0000_8004u32.to_le_bytes()); // SHA-1
        header[16..20].copy_from_slice(&128u32.to_le_bytes()); // keySize 128

        let mut enc_info = Vec::new();
        enc_info.extend_from_slice(&3u16.to_le_bytes()); // major 3
        enc_info.extend_from_slice(&2u16.to_le_bytes()); // minor 2
        enc_info.extend_from_slice(&0x24u32.to_le_bytes()); // flags
        enc_info.extend_from_slice(&(header.len() as u32).to_le_bytes());
        enc_info.extend_from_slice(&header);
        enc_info.extend_from_slice(&16u32.to_le_bytes()); // saltSize
        enc_info.extend_from_slice(&salt);
        enc_info.extend_from_slice(&enc_verifier);
        enc_info.extend_from_slice(&20u32.to_le_bytes()); // verifierHashSize
        enc_info.extend_from_slice(&enc_verifier_hash);

        let mut enc_pkg = Vec::new();
        enc_pkg.extend_from_slice(&(plaintext_zip.len() as u64).to_le_bytes());
        enc_pkg.extend_from_slice(&aes128_ecb_encrypt(&key, plaintext_zip));

        build_cfbf_v3(&[
            ("EncryptionInfo", &enc_info),
            ("EncryptedPackage", &enc_pkg),
        ])
    }

    #[test]
    fn agile_aes256_sha256_round_trip_and_wrong_password() {
        // Multi-segment payload (> 4096 bytes) to verify per-segment IV derivation
        let payload: Vec<u8> = (0..9500usize).map(|i| ((i * 37) % 256) as u8).collect();
        let encrypted = encrypt_ooxml_agile(&payload, "SecretPass#2026");

        assert!(is_encrypted_ooxml(&encrypted));
        let decrypted = decrypt_ooxml(&encrypted, "SecretPass#2026").unwrap();
        assert_eq!(decrypted, payload);

        assert!(matches!(
            decrypt_ooxml(&encrypted, "WrongPass"),
            Err(LegacyError::InvalidPassword)
        ));
        assert!(matches!(
            decrypt_ooxml(&encrypted, ""),
            Err(LegacyError::PasswordRequired)
        ));
    }

    #[test]
    fn standard_aes128_sha1_round_trip_and_wrong_password() {
        let payload: Vec<u8> = (0..5000usize).map(|i| ((i * 19 + 3) % 256) as u8).collect();
        let encrypted = encrypt_ooxml_standard(&payload, "StdPass!99");

        assert!(is_encrypted_ooxml(&encrypted));
        let decrypted = decrypt_ooxml(&encrypted, "StdPass!99").unwrap();
        assert_eq!(decrypted, payload);

        assert!(matches!(
            decrypt_ooxml(&encrypted, "Nope"),
            Err(LegacyError::InvalidPassword)
        ));
        assert!(matches!(
            decrypt_ooxml(&encrypted, ""),
            Err(LegacyError::PasswordRequired)
        ));
    }
}
