//! What the standard security handler is made of (ISO 32000-2, 7.6.4): its ciphers, its hash, the
//! passwords as it takes them, and the random bytes it is given.

use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes256};
use sha2::{Digest, Sha256, Sha384, Sha512};

/// The padding a password of revisions 2 to 4 is completed with (ISO 32000-2, 7.6.4.3.2).
pub(super) const PADDING: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// Bytes drawn from a seed: SHA-256 of the seed and a counter, block after block.
pub(super) struct Draw {
    seed: [u8; 32],
    counter: u64,
}

impl Draw {
    pub(super) fn new(seed: [u8; 32]) -> Self {
        Self { seed, counter: 0 }
    }

    pub(super) fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        for chunk in out.chunks_mut(32) {
            let block = Sha256::new()
                .chain_update(self.seed)
                .chain_update(self.counter.to_le_bytes())
                .finalize();
            self.counter += 1;
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        out
    }
}

pub(super) fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut state: [u8; 256] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
        state.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(state[usize::from(i)]);
            state.swap(usize::from(i), usize::from(j));
            let k = state[usize::from(state[usize::from(i)].wrapping_add(state[usize::from(j)]))];
            byte ^ k
        })
        .collect()
}

/// `data` encrypted with AES in CBC mode after `iv`, padded (PKCS #7) or not (whole blocks).
pub(super) fn aes_cbc(key: &[u8], iv: [u8; 16], data: &[u8], padded: bool) -> Vec<u8> {
    let mut input = data.to_vec();
    if padded {
        let pad = 16 - input.len() % 16;
        input.extend(std::iter::repeat_n(u8::try_from(pad).unwrap_or(16), pad));
    }
    let encrypt: Box<dyn Fn(&mut aes::Block)> = match key.len() {
        32 => match Aes256::new_from_slice(key) {
            Ok(cipher) => Box::new(move |block| cipher.encrypt_block(block)),
            Err(_) => return Vec::new(),
        },
        _ => match Aes128::new_from_slice(&key[..16.min(key.len())]) {
            Ok(cipher) => Box::new(move |block| cipher.encrypt_block(block)),
            Err(_) => return Vec::new(),
        },
    };
    let mut out = Vec::with_capacity(input.len());
    let mut previous = iv;
    for chunk in input.chunks(16) {
        let mut block = aes::Block::default();
        for (index, byte) in block.iter_mut().enumerate() {
            *byte = chunk.get(index).copied().unwrap_or(0) ^ previous[index];
        }
        encrypt(&mut block);
        previous.copy_from_slice(block.as_slice());
        out.extend_from_slice(block.as_slice());
    }
    out
}

/// `data`, whole blocks, decrypted with AES-256 in CBC mode, with neither vector nor padding.
pub(super) fn aes256_cbc_open(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let cipher = Aes256::new_from_slice(key).ok()?;
    let mut out = Vec::with_capacity(data.len());
    let mut previous = [0u8; 16];
    for chunk in data.as_chunks::<16>().0 {
        let mut block = aes::Block::default();
        block.copy_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        out.extend(
            block
                .iter()
                .zip(previous)
                .map(|(byte, before)| byte ^ before),
        );
        previous = *chunk;
    }
    Some(out)
}

/// A password of revisions 3 and 4: its characters as bytes (`?` past Latin-1), cut or padded
/// to 32 bytes.
pub(super) fn padded(password: &str) -> [u8; 32] {
    let bytes: Vec<u8> = password
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .take(32)
        .collect();
    let mut out = PADDING;
    out[..bytes.len()].copy_from_slice(&bytes);
    out[bytes.len()..].copy_from_slice(&PADDING[..32 - bytes.len()]);
    out
}

/// The hash of revision 6 (ISO 32000-2, algorithm 2.B).
pub(super) fn hash_r6(password: &[u8], salt: &[u8], user: &[u8]) -> [u8; 32] {
    let mut k: Vec<u8> = Sha256::new()
        .chain_update(password)
        .chain_update(salt)
        .chain_update(user)
        .finalize()
        .to_vec();
    let mut round: usize = 0;
    loop {
        let mut k1 = Vec::with_capacity(64 * (password.len() + k.len() + user.len()));
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(user);
        }
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&k[16..32]);
        let e = aes_cbc(&k[..16], iv, &k1, false);
        let sum: u32 = e[..16].iter().map(|b| u32::from(*b)).sum();
        k = match sum % 3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        round += 1;
        let last = usize::from(e.last().copied().unwrap_or(0));
        if round >= 64 && last + 32 <= round {
            break;
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&k[..32]);
    out
}

/// A password of revision 6: its UTF-8 bytes, 127 at most (ISO 32000-2, 7.6.4.3.3, the
/// SASLprep profile not applied).
pub(super) fn utf8_password(password: &str) -> &[u8] {
    let bytes = password.as_bytes();
    let mut end = bytes.len().min(127);
    while !password.is_char_boundary(end) {
        end -= 1;
    }
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::{aes_cbc, rc4};

    #[test]
    fn rc4_and_aes_give_the_known_vectors() {
        // RFC 6229, key 0x0102030405, the first bytes of the key stream.
        assert_eq!(
            rc4(&[1, 2, 3, 4, 5], &[0; 8]),
            [0xB2, 0x39, 0x63, 0x05, 0xF0, 0x3D, 0xC0, 0x27]
        );
        // NIST SP 800-38A, F.2.1: CBC-AES128, the first block.
        let key = [
            0x2B, 0x7E, 0x15, 0x16, 0x28, 0xAE, 0xD2, 0xA6, 0xAB, 0xF7, 0x15, 0x88, 0x09, 0xCF,
            0x4F, 0x3C,
        ];
        let iv: [u8; 16] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        let plain = [
            0x6B, 0xC1, 0xBE, 0xE2, 0x2E, 0x40, 0x9F, 0x96, 0xE9, 0x3D, 0x7E, 0x11, 0x73, 0x93,
            0x17, 0x2A,
        ];
        assert_eq!(
            aes_cbc(&key, iv, &plain, false),
            [
                0x76, 0x49, 0xAB, 0xAC, 0x81, 0x19, 0xB2, 0x46, 0xCE, 0xE9, 0x8E, 0x9B, 0x12, 0xE9,
                0x19, 0x7D
            ]
        );
    }
}
