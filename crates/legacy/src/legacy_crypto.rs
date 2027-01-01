//! Pure-Rust `[MS-OFFCRYPTO]` legacy binary Office decryption for encrypted `.doc` (WW8)
//! and `.xls` (BIFF8 `FILEPASS`) containers: Standard RC4 (MD5) and CryptoAPI RC4 (SHA-1).
//!
//! Strictly `#![forbid(unsafe_code)]` with zero external MD5/RC4 dependencies.

use crate::LegacyError;
use sha1::{Digest as _, Sha1};

/// Pure-Rust RFC 1321 MD5 digest (16 bytes), used by MS-OFFCRYPTO Standard RC4 (§2.3.6).
pub(crate) fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xD76A_A478,
        0xE8C7_B756,
        0x2420_70DB,
        0xC1BD_CEEE,
        0xF57C_0FAF,
        0x4787_C62A,
        0xA830_4613,
        0xFD46_9501,
        0x6980_98D8,
        0x8B44_F7AF,
        0xFFFF_5BB1,
        0x895C_D7BE,
        0x6B90_1122,
        0xFD98_7193,
        0xA679_438E,
        0x49B4_0821,
        0xF61E_2562,
        0xC040_B340,
        0x265E_5A51,
        0xE9B6_C7AA,
        0xD62F_105D,
        0x0244_1453,
        0xD8A1_E681,
        0xE7D3_FBC8,
        0x21E1_CDE6,
        0xC337_07D6,
        0xF4D5_0D87,
        0x455A_14ED,
        0xA9E3_E905,
        0xFCEF_A3F8,
        0x676F_02D9,
        0x8D2A_4C8A,
        0xFFFA_3942,
        0x8771_F681,
        0x6D9D_6122,
        0xFDE5_380C,
        0xA4BE_EA44,
        0x4BDE_CFA9,
        0xF6BB_4B60,
        0xBEBF_BC70,
        0x289B_7EC6,
        0xEAA1_27FA,
        0xD4EF_3085,
        0x0488_1D05,
        0xD9D4_D039,
        0xE6DB_99E5,
        0x1FA2_7CF8,
        0xC4AC_5665,
        0xF429_2244,
        0x432A_FF97,
        0xAB94_23A7,
        0xFC93_A039,
        0x655B_59C3,
        0x8F0C_CC92,
        0xFFEF_F47D,
        0x8584_5DD1,
        0x6FA8_7E4F,
        0xFE2C_E6E0,
        0xA301_4314,
        0x4E08_11A1,
        0xF753_7E82,
        0xBD3A_F235,
        0x2AD7_D2BB,
        0xEB86_D391,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(input.len() + 72);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) = (
        0x6745_2301u32,
        0xEFCD_AB89u32,
        0x98BA_DCFEu32,
        0x1032_5476u32,
    );

    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, w) in m.iter_mut().enumerate() {
            let off = i * 4;
            *w = u32::from_le_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64usize {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(K[i])
                .wrapping_add(m[g])
                .rotate_left(S[i]);
            b = b.wrapping_add(sum);
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// Pure-Rust RC4 stream cipher (KSA + PRGA).
#[derive(Clone)]
pub(crate) struct Rc4 {
    s: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    pub(crate) fn new(key: &[u8]) -> Self {
        let mut s = [0u8; 256];
        for (idx, slot) in s.iter_mut().enumerate() {
            *slot = idx as u8;
        }
        if !key.is_empty() {
            let mut j = 0u8;
            for i in 0..256usize {
                j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
                s.swap(i, usize::from(j));
            }
        }
        Self { s, i: 0, j: 0 }
    }

    pub(crate) fn apply_keystream(&mut self, data: &mut [u8]) {
        for b in data.iter_mut() {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
            self.s.swap(usize::from(self.i), usize::from(self.j));
            let idx = self.s[usize::from(self.i)].wrapping_add(self.s[usize::from(self.j)]);
            *b ^= self.s[usize::from(idx)];
        }
    }

    pub(crate) fn skip(&mut self, count: usize) {
        for _ in 0..count {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
            self.s.swap(usize::from(self.i), usize::from(self.j));
        }
    }
}

/// Active legacy RC4 block cipher (Standard MD5 RC4 or CryptoAPI SHA-1 RC4).
pub(crate) enum LegacyRc4Cipher {
    StandardMd5 { base_key5: [u8; 5] },
    CryptoApiSha1 { base_hash: [u8; 20], key_bits: u32 },
}

impl LegacyRc4Cipher {
    /// Parse an `[MS-OFFCRYPTO]` Binary RC4 header (starts at `vMajor: u16, vMinor: u16`).
    /// Returns `(cipher, header_consumed_bytes)` after verifying `password`.
    pub(crate) fn from_rc4_header(
        header: &[u8],
        password: &str,
    ) -> Result<(Self, usize), LegacyError> {
        if header.len() < 4 {
            return Err(LegacyError::InvalidFormat(
                "truncated binary RC4 encryption header".into(),
            ));
        }
        let v_major = u16::from_le_bytes([header[0], header[1]]);
        let v_minor = u16::from_le_bytes([header[2], header[3]]);

        if v_major == 1 && v_minor == 1 {
            // Standard RC4 (§2.3.6): 4B version + 16B salt + 16B encVerifier + 16B encVerifierHash = 52B
            if header.len() < 52 {
                return Err(LegacyError::InvalidFormat(
                    "truncated Standard RC4 header".into(),
                ));
            }
            let salt = &header[4..20];
            let enc_verifier = &header[20..36];
            let enc_verifier_hash = &header[36..52];

            let pwd_utf16 = encode_utf16le_trunc(password, 16);
            let h0 = md5_digest(&pwd_utf16);
            let mut buf = Vec::with_capacity(16 * (5 + 16));
            for _ in 0..16 {
                buf.extend_from_slice(&h0[0..5]);
                buf.extend_from_slice(salt);
            }
            let h1 = md5_digest(&buf);
            let mut base_key5 = [0u8; 5];
            base_key5.copy_from_slice(&h1[0..5]);

            let cipher = Self::StandardMd5 { base_key5 };
            let mut rc4 = cipher.cipher_for_block(0);
            let mut verifier = [0u8; 16];
            verifier.copy_from_slice(enc_verifier);
            let mut verifier_hash = [0u8; 16];
            verifier_hash.copy_from_slice(enc_verifier_hash);
            rc4.apply_keystream(&mut verifier);
            rc4.apply_keystream(&mut verifier_hash);

            let computed = md5_digest(&verifier);
            if !ct_eq(&computed, &verifier_hash) {
                return Err(LegacyError::InvalidPassword);
            }
            Ok((cipher, 52))
        } else if (2..=4).contains(&v_major) && v_minor == 2 {
            // CryptoAPI RC4 (§2.3.5):
            // 4B version + 4B flags + 4B headerSize + EncryptionHeader(headerSize) + EncryptionVerifier
            if header.len() < 12 {
                return Err(LegacyError::InvalidFormat(
                    "truncated CryptoAPI RC4 header".into(),
                ));
            }
            let header_size =
                u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
            let verifier_off = 12usize.saturating_add(header_size);
            if header_size < 20 || verifier_off + 40 > header.len() {
                return Err(LegacyError::InvalidFormat(
                    "invalid CryptoAPI RC4 EncryptionHeader size".into(),
                ));
            }
            let key_bits_raw = u32::from_le_bytes([header[28], header[29], header[30], header[31]]);
            let key_bits = if key_bits_raw == 0 { 40 } else { key_bits_raw };

            // EncryptionVerifier: saltSize(4) + salt(16) + encryptedVerifier(16) + verifierHashSize(4) + encryptedVerifierHash(20)
            let salt_size = u32::from_le_bytes([
                header[verifier_off],
                header[verifier_off + 1],
                header[verifier_off + 2],
                header[verifier_off + 3],
            ]) as usize;
            if salt_size != 16 || verifier_off + 60 > header.len() {
                return Err(LegacyError::InvalidFormat(
                    "unsupported CryptoAPI RC4 salt/verifier layout".into(),
                ));
            }
            let salt = &header[verifier_off + 4..verifier_off + 20];
            let enc_verifier = &header[verifier_off + 20..verifier_off + 36];
            let hash_size = u32::from_le_bytes([
                header[verifier_off + 36],
                header[verifier_off + 37],
                header[verifier_off + 38],
                header[verifier_off + 39],
            ]) as usize;
            if hash_size != 20 {
                return Err(LegacyError::Unsupported(format!(
                    "unsupported CryptoAPI RC4 hash size: {hash_size}"
                )));
            }
            let enc_verifier_hash = &header[verifier_off + 40..verifier_off + 60];

            let pwd_utf16 = encode_utf16le_trunc(password, 255);
            let mut sha = Sha1::new();
            sha.update(salt);
            sha.update(&pwd_utf16);
            let digest = sha.finalize();
            let mut base_hash = [0u8; 20];
            base_hash.copy_from_slice(&digest);

            let cipher = Self::CryptoApiSha1 {
                base_hash,
                key_bits,
            };
            let mut rc4 = cipher.cipher_for_block(0);
            let mut verifier = [0u8; 16];
            verifier.copy_from_slice(enc_verifier);
            let mut verifier_hash = [0u8; 20];
            verifier_hash.copy_from_slice(enc_verifier_hash);
            rc4.apply_keystream(&mut verifier);
            rc4.apply_keystream(&mut verifier_hash);

            let computed = Sha1::digest(verifier);
            if !ct_eq(&computed, &verifier_hash) {
                return Err(LegacyError::InvalidPassword);
            }
            Ok((cipher, verifier_off + 60))
        } else {
            Err(LegacyError::Unsupported(format!(
                "unsupported binary Office RC4 version {v_major}.{v_minor}"
            )))
        }
    }

    pub(crate) fn cipher_for_block(&self, block_idx: u32) -> Rc4 {
        match self {
            Self::StandardMd5 { base_key5 } => {
                let mut input = [0u8; 9];
                input[0..5].copy_from_slice(base_key5);
                input[5..9].copy_from_slice(&block_idx.to_le_bytes());
                let key = md5_digest(&input);
                Rc4::new(&key)
            }
            Self::CryptoApiSha1 {
                base_hash,
                key_bits,
            } => {
                let mut sha = Sha1::new();
                sha.update(base_hash);
                sha.update(block_idx.to_le_bytes());
                let digest = sha.finalize();
                if *key_bits == 40 {
                    // Per [MS-OFFCRYPTO] §2.3.5.2, 40-bit CryptoAPI RC4 pads key to 16 bytes with zeros.
                    let mut key16 = [0u8; 16];
                    key16[0..5].copy_from_slice(&digest[0..5]);
                    Rc4::new(&key16)
                } else {
                    let klen = ((*key_bits as usize) / 8).clamp(5, 16);
                    Rc4::new(&digest[..klen])
                }
            }
        }
    }

    /// Decrypt `data[start_offset..]` in fixed-size blocks (512B for WW8 `.doc`, 1024B for BIFF8 `.xls`).
    pub(crate) fn decrypt_blocked_in_place(
        &self,
        data: &mut [u8],
        start_offset: usize,
        block_size: usize,
    ) {
        if start_offset >= data.len() || block_size == 0 {
            return;
        }
        let mut pos = start_offset;
        while pos < data.len() {
            let block_idx = (pos / block_size) as u32;
            let in_block = pos % block_size;
            let end = ((pos / block_size + 1) * block_size).min(data.len());
            let mut rc4 = self.cipher_for_block(block_idx);
            if in_block > 0 {
                rc4.skip(in_block);
            }
            rc4.apply_keystream(&mut data[pos..end]);
            pos = end;
        }
    }
}

/// Decrypt an encrypted BIFF8 `Workbook` stream (in-place clone) if it contains a `FILEPASS` (`0x002F`) record.
/// Returns `Ok(None)` if the stream is not encrypted.
pub(crate) fn maybe_decrypt_biff8_stream(
    stream: &[u8],
    password: Option<&str>,
) -> Result<Option<Vec<u8>>, LegacyError> {
    const REC_BOF: u16 = 0x0809;
    const REC_EOF: u16 = 0x000A;
    const REC_FILEPASS: u16 = 0x002F;
    const REC_BOUNDSHEET: u16 = 0x0085;
    const REC_INTERFACEHDR: u16 = 0x00E1;

    // Scan Workbook Globals for FILEPASS (0x002F)
    let mut pos = 0usize;
    let mut filepass_info: Option<(usize, usize)> = None;
    while pos + 4 <= stream.len() {
        let rec_id = u16::from_le_bytes([stream[pos], stream[pos + 1]]);
        let rec_len = u16::from_le_bytes([stream[pos + 2], stream[pos + 3]]) as usize;
        let pay_start = pos + 4;
        let Some(pay_end) = pay_start.checked_add(rec_len) else {
            break;
        };
        if pay_end > stream.len() {
            break;
        }
        if rec_id == REC_FILEPASS {
            filepass_info = Some((pay_start, pay_end));
            break;
        }
        if rec_id == REC_EOF {
            break;
        }
        pos = pay_end;
    }

    let Some((fp_start, fp_end)) = filepass_info else {
        return Ok(None);
    };
    let fp_payload = &stream[fp_start..fp_end];
    if fp_payload.len() < 6 {
        return Err(LegacyError::InvalidFormat(
            "truncated BIFF8 FILEPASS record".into(),
        ));
    }
    let w_enc_type = u16::from_le_bytes([fp_payload[0], fp_payload[1]]);
    if w_enc_type != 1 {
        return Err(LegacyError::Unsupported(format!(
            "unsupported BIFF8 FILEPASS encryption type: {w_enc_type}"
        )));
    }
    let pwd = password.ok_or(LegacyError::PasswordRequired)?;
    let (cipher, _) = LegacyRc4Cipher::from_rc4_header(&fp_payload[2..], pwd)?;

    // Decrypt every subsequent BIFF8 record payload using 1024-byte stream-offset RC4 blocks
    // per [MS-XLS] §2.2.10 (skipping BOF, FILEPASS, INTERFACEHDR, and BOUNDSHEET's 4-byte lbPlyPos).
    let mut out = stream.to_vec();
    let mut rec_pos = fp_end;
    while rec_pos + 4 <= out.len() {
        let rec_id = u16::from_le_bytes([out[rec_pos], out[rec_pos + 1]]);
        let rec_len = u16::from_le_bytes([out[rec_pos + 2], out[rec_pos + 3]]) as usize;
        let pay_start = rec_pos + 4;
        let Some(pay_end) = pay_start.checked_add(rec_len) else {
            break;
        };
        if pay_end > out.len() {
            break;
        }
        if !matches!(rec_id, REC_BOF | REC_FILEPASS | REC_INTERFACEHDR) && rec_len > 0 {
            let decrypt_start = if rec_id == REC_BOUNDSHEET {
                pay_start.saturating_add(4).min(pay_end)
            } else {
                pay_start
            };
            decrypt_slice_with_stream_offsets(
                &cipher,
                &mut out[decrypt_start..pay_end],
                decrypt_start,
                1024,
            );
        }
        rec_pos = pay_end;
    }

    Ok(Some(out))
}

/// Detect and decrypt an RC4-encrypted PowerPoint 97-2003 (`PowerPoint Document`) stream.
///
/// Per `[MS-PPT]` §2.3.1–§2.3.5:
/// - `CurrentUserAtom` (`0x0FF6`) in the `Current User` stream flags encryption with
///   `headerToken == 0xF3D1C4DF`.
/// - `CryptSession10Container` (`0x2F14`) inside `PowerPoint Document` carries the Standard RC4
///   or CryptoAPI SHA-1 RC4 encryption header (`LegacyRc4Cipher::from_rc4_header`).
///
/// Returns `Ok(None)` if the presentation is not encrypted.
pub fn decrypt_ppt_stream(
    ppt_stream: &[u8],
    current_user: Option<&[u8]>,
    password: Option<&str>,
) -> Result<Option<Vec<u8>>, LegacyError> {
    const RT_CURRENT_USER_ATOM: u16 = 0x0FF6;
    const RT_CRYPT_SESSION_10_CONTAINER: u16 = 0x2F14;
    const HEADER_TOKEN_ENCRYPTED: u32 = 0xF3D1_C4DF;

    let mut flagged_encrypted = false;
    if let Some(cu) = current_user
        && cu.len() >= 16
    {
        let rec_type = u16::from_le_bytes([cu[2], cu[3]]);
        if rec_type == RT_CURRENT_USER_ATOM {
            let header_token = u32::from_le_bytes([cu[12], cu[13], cu[14], cu[15]]);
            if header_token == HEADER_TOKEN_ENCRYPTED {
                flagged_encrypted = true;
            }
        }
    }

    // Locate `CryptSession10Container` (0x2F14) inside top-level PowerPoint Document records.
    let mut crypt_range: Option<(usize, usize)> = None;
    let mut pos = 0usize;
    while pos + 8 <= ppt_stream.len() {
        let rec_type = u16::from_le_bytes([ppt_stream[pos + 2], ppt_stream[pos + 3]]);
        let rec_len = u32::from_le_bytes([
            ppt_stream[pos + 4],
            ppt_stream[pos + 5],
            ppt_stream[pos + 6],
            ppt_stream[pos + 7],
        ]) as usize;
        let pay_start = pos + 8;
        let Some(pay_end) = pay_start.checked_add(rec_len) else {
            break;
        };
        if pay_end > ppt_stream.len() {
            break;
        }
        if rec_type == RT_CRYPT_SESSION_10_CONTAINER {
            crypt_range = Some((pos, pay_end));
            flagged_encrypted = true;
            break;
        }
        pos = pay_end;
    }

    if !flagged_encrypted {
        return Ok(None);
    }

    let pwd = password.ok_or(LegacyError::PasswordRequired)?;
    let (crypt_rec_start, crypt_rec_end) = crypt_range.ok_or_else(|| {
        LegacyError::Unsupported(
            "encrypted .ppt stream missing CryptSession10Container (0x2F14)".into(),
        )
    })?;
    let hdr_payload = &ppt_stream[crypt_rec_start + 8..crypt_rec_end];
    let (cipher, _) = LegacyRc4Cipher::from_rc4_header(hdr_payload, pwd)?;

    // Decrypt all top-level record payloads outside `CryptSession10Container` (using RC4 block 0
    // per persist record, matching [MS-PPT] §2.3.5, and also falling back to whole-prefix decryption
    // when top-level headers themselves were encrypted before CryptSession10Container).
    let mut out = ppt_stream.to_vec();
    let mut cur = 0usize;
    let mut decrypted_any = false;
    while cur + 8 <= out.len() {
        let rec_type = u16::from_le_bytes([out[cur + 2], out[cur + 3]]);
        let rec_len =
            u32::from_le_bytes([out[cur + 4], out[cur + 5], out[cur + 6], out[cur + 7]]) as usize;
        let pay_start = cur + 8;
        let Some(pay_end) = pay_start.checked_add(rec_len) else {
            break;
        };
        if pay_end > out.len() {
            break;
        }
        if rec_type != RT_CRYPT_SESSION_10_CONTAINER && rec_len > 0 {
            let mut rc4 = cipher.cipher_for_block(0);
            rc4.apply_keystream(&mut out[pay_start..pay_end]);
            decrypted_any = true;
        }
        cur = pay_end;
    }

    if !decrypted_any && crypt_rec_start > 0 {
        // Fallback: encrypted byte slice precedes the CryptSession10Container
        cipher.decrypt_blocked_in_place(&mut out[..crypt_rec_start], 0, 512);
    }

    Ok(Some(out))
}

fn decrypt_slice_with_stream_offsets(
    cipher: &LegacyRc4Cipher,
    slice: &mut [u8],
    stream_start: usize,
    block_size: usize,
) {
    let mut rel = 0usize;
    while rel < slice.len() {
        let abs = stream_start + rel;
        let block_idx = (abs / block_size) as u32;
        let in_block = abs % block_size;
        let take = (block_size - in_block).min(slice.len() - rel);
        let mut rc4 = cipher.cipher_for_block(block_idx);
        if in_block > 0 {
            rc4.skip(in_block);
        }
        rc4.apply_keystream(&mut slice[rel..rel + take]);
        rel += take;
    }
}

fn encode_utf16le_trunc(s: &str, max_units: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for u in s.encode_utf16().take(max_units) {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod tests {
    use super::*;

    /// Build a Standard RC4 (MD5, v1.1) encryption header + cipher for unit tests.
    pub(crate) fn make_standard_rc4_header(
        password: &str,
        salt: [u8; 16],
    ) -> (Vec<u8>, LegacyRc4Cipher) {
        let pwd_utf16 = encode_utf16le_trunc(password, 16);
        let h0 = md5_digest(&pwd_utf16);
        let mut buf = Vec::with_capacity(16 * 21);
        for _ in 0..16 {
            buf.extend_from_slice(&h0[0..5]);
            buf.extend_from_slice(&salt);
        }
        let h1 = md5_digest(&buf);
        let mut base_key5 = [0u8; 5];
        base_key5.copy_from_slice(&h1[0..5]);
        let cipher = LegacyRc4Cipher::StandardMd5 { base_key5 };

        let verifier = *b"0123456789ABCDEF";
        let mut v_enc = verifier;
        let mut vh_enc = md5_digest(&verifier);
        let mut rc4 = cipher.cipher_for_block(0);
        rc4.apply_keystream(&mut v_enc);
        rc4.apply_keystream(&mut vh_enc);

        let mut hdr = Vec::with_capacity(52);
        hdr.extend_from_slice(&1u16.to_le_bytes()); // vMajor = 1
        hdr.extend_from_slice(&1u16.to_le_bytes()); // vMinor = 1
        hdr.extend_from_slice(&salt);
        hdr.extend_from_slice(&v_enc);
        hdr.extend_from_slice(&vh_enc);
        (hdr, cipher)
    }

    #[test]
    fn md5_matches_rfc1321_test_vectors() {
        let hex = |d: [u8; 16]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(md5_digest(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5_digest(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(md5_digest(b"message digest")),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn standard_rc4_header_verifies_password_and_decrypts_blocks() {
        let (hdr, cipher) = make_standard_rc4_header("secret123", [0x42; 16]);
        assert!(matches!(
            LegacyRc4Cipher::from_rc4_header(&hdr, "wrong"),
            Err(LegacyError::InvalidPassword)
        ));
        let (parsed, consumed) =
            LegacyRc4Cipher::from_rc4_header(&hdr, "secret123").expect("valid password");
        assert_eq!(consumed, 52);

        let mut buf = vec![0u8; 1200];
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let orig = buf.clone();
        // Encrypt with 512B blocks starting at 0x44
        cipher.decrypt_blocked_in_place(&mut buf, 0x44, 512);
        assert_ne!(&buf[0x44..], &orig[0x44..]);
        // Decrypt back
        parsed.decrypt_blocked_in_place(&mut buf, 0x44, 512);
        assert_eq!(buf, orig);
    }
}
