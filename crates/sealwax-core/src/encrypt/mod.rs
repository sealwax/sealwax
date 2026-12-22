//! Saving encrypted with the standard security handler (ISO 32000-2, 7.6.4): RC4 with a 128-bit
//! key (revision 3), AES-128 (revision 4) or AES-256 (revision 6), an owner password and a user
//! password (empty: the document opens without one), and the permissions granted.
//!
//! The randomness the AES-256 file key, the salts and the initialization vectors take is drawn
//! from 32 bytes the caller gives ([`Encrypt::seed`]): this crate reads no source of its own.

mod ciphers;

use std::fmt;

use md5::{Digest, Md5};

use self::ciphers::{Draw, PADDING, aes_cbc, hash_r6, padded, rc4, utf8_password};
use crate::error::{Error, Result};
use crate::object::{Dict, Name, Object, Stream};

/// The permission bits a document may grant (ISO 32000-2, table 22): print, modify, copy,
/// annotate, fill forms, extract for accessibility, assemble, print in high quality.
pub const PERMISSIONS: u32 = 0xF3C;

/// How a document is encrypted when saved. PDF 2.0 deprecates RC4 and AES-128 (ISO 32000-2,
/// 7.6.2): they are kept for readers that know nothing else. Prefer AES-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cipher {
    /// RC4, a 128-bit key (`/V 2 /R 3`).
    Rc4,
    /// AES-128 (`/V 4 /R 4`, `AESV2`).
    Aes128,
    /// AES-256 (`/V 5 /R 6`, `AESV3`).
    Aes256,
}

/// Encryption for a full save ([`crate::SaveOptions::encrypt`]).
#[derive(Clone)]
pub struct Encrypt {
    pub cipher: Cipher,
    /// The password that grants every permission. Not empty.
    pub owner_password: String,
    /// The password a reader asks to open the document; empty, it opens without one.
    pub user_password: String,
    /// The permissions granted to who opens it with the user password, as their bits
    /// ([`PERMISSIONS`]: 4 print, 8 modify, 16 copy, 32 annotate, 256 fill forms, 512 extract
    /// for accessibility, 1024 assemble, 2048 print in high quality).
    pub permissions: u32,
    /// Random bytes from a secure source: the file key, salts and initialization vectors are
    /// drawn from them.
    pub seed: [u8; 32],
}

impl fmt::Debug for Encrypt {
    // Neither the passwords nor the seed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Encrypt")
            .field("cipher", &self.cipher)
            .field("permissions", &self.permissions)
            .finish_non_exhaustive()
    }
}

/// What encrypting a save needs: its file key, and how it encrypts each object.
pub(crate) struct Security {
    cipher: Cipher,
    key: Vec<u8>,
    draw: Draw,
    /// The `/Encrypt` dictionary.
    pub(crate) dict: Dict,
}

impl Security {
    /// The file key and `/Encrypt` dictionary of `encrypt`, for a document whose first
    /// identifier is `id`.
    pub(crate) fn new(encrypt: &Encrypt, id: &[u8]) -> Result<Self> {
        if encrypt.owner_password.is_empty() {
            return Err(Error::InvalidArgument {
                what: "owner password",
            });
        }
        if encrypt.permissions & !PERMISSIONS != 0 {
            return Err(Error::InvalidArgument {
                what: "permissions",
            });
        }
        // Reserved bits 7, 8 and 13 to 32 set.
        let p = 0xFFFF_F0C0_u32 | encrypt.permissions;
        let p_signed = i64::from(i32::from_le_bytes(p.to_le_bytes()));
        let mut draw = Draw::new(encrypt.seed);
        let mut dict = Dict::new();
        dict.insert("Filter", Name::from("Standard"));
        dict.insert("P", p_signed);
        let key = match encrypt.cipher {
            Cipher::Rc4 | Cipher::Aes128 => revision_3_or_4(encrypt, p, id, &mut draw, &mut dict),
            Cipher::Aes256 => revision_6(encrypt, p, &mut draw, &mut dict),
        };
        Ok(Self {
            cipher: encrypt.cipher,
            key,
            draw,
            dict,
        })
    }

    /// `data` encrypted for the object numbered `number` (generation 0).
    fn bytes(&mut self, number: u32, data: &[u8]) -> Vec<u8> {
        let object_key = |aes: bool| -> Vec<u8> {
            let mut hasher = Md5::new()
                .chain_update(&self.key)
                .chain_update(&number.to_le_bytes()[..3])
                .chain_update([0u8, 0]);
            if aes {
                hasher.update(b"sAlT");
            }
            hasher.finalize()[..16].to_vec()
        };
        match self.cipher {
            Cipher::Rc4 => rc4(&object_key(false), data),
            Cipher::Aes128 => {
                let key = object_key(true);
                let iv = self.draw.bytes::<16>();
                let mut out = iv.to_vec();
                out.extend(aes_cbc(&key, iv, data, true));
                out
            }
            Cipher::Aes256 => {
                let iv = self.draw.bytes::<16>();
                let mut out = iv.to_vec();
                out.extend(aes_cbc(&self.key, iv, data, true));
                out
            }
        }
    }

    /// `object`, the object numbered `number`, its strings and stream data encrypted.
    pub(crate) fn object(&mut self, number: u32, object: &Object) -> Object {
        match object {
            Object::String(bytes) => Object::String(self.bytes(number, bytes)),
            Object::Array(items) => {
                Object::Array(items.iter().map(|item| self.object(number, item)).collect())
            }
            Object::Dict(dict) => Object::Dict(self.dict_of(number, dict)),
            Object::Stream(stream) => Object::Stream(Stream {
                dict: self.dict_of(number, &stream.dict),
                data: self.bytes(number, &stream.data),
            }),
            other => other.clone(),
        }
    }

    fn dict_of(&mut self, number: u32, dict: &Dict) -> Dict {
        let mut out = Dict::new();
        for (key, value) in dict.iter() {
            out.insert(key.clone(), self.object(number, value));
        }
        out
    }

    /// Stream data, the object stream numbered `number`'s.
    pub(crate) fn stream_data(&mut self, number: u32, data: &[u8]) -> Vec<u8> {
        self.bytes(number, data)
    }
}

/// The file key of `encrypt`, `p` being its permissions, for a document whose first identifier is
/// `id`, and the entries of `dict` that go with it: RC4 (revision 3) or AES-128 (revision 4).
fn revision_3_or_4(
    encrypt: &Encrypt,
    p: u32,
    id: &[u8],
    draw: &mut Draw,
    dict: &mut Dict,
) -> Vec<u8> {
    let (version, revision) = if encrypt.cipher == Cipher::Rc4 {
        (2, 3)
    } else {
        (4, 4)
    };
    // Algorithm 3: the owner entry.
    let mut owner_key = Md5::digest(padded(&encrypt.owner_password)).to_vec();
    for _ in 0..50 {
        owner_key = Md5::digest(&owner_key[..16]).to_vec();
    }
    let mut o = rc4(&owner_key[..16], &padded(&encrypt.user_password));
    for i in 1..=19u8 {
        let key: Vec<u8> = owner_key[..16].iter().map(|b| b ^ i).collect();
        o = rc4(&key, &o);
    }
    // Algorithm 2: the file key.
    let mut file_key = Md5::new()
        .chain_update(padded(&encrypt.user_password))
        .chain_update(&o)
        .chain_update(p.to_le_bytes())
        .chain_update(id)
        .finalize()
        .to_vec();
    for _ in 0..50 {
        file_key = Md5::digest(&file_key[..16]).to_vec();
    }
    file_key.truncate(16);
    // Algorithm 5: the user entry, 16 bytes completed with any 16.
    let mut u = rc4(
        &file_key,
        &Md5::new().chain_update(PADDING).chain_update(id).finalize(),
    );
    for i in 1..=19u8 {
        let key: Vec<u8> = file_key.iter().map(|b| b ^ i).collect();
        u = rc4(&key, &u);
    }
    u.extend_from_slice(&draw.bytes::<16>());
    dict.insert("V", version);
    dict.insert("R", revision);
    dict.insert("Length", 128);
    dict.insert("O", Object::String(o));
    dict.insert("U", Object::String(u));
    if encrypt.cipher == Cipher::Aes128 {
        dict.insert("CF", crypt_filters("AESV2", 16));
        dict.insert("StmF", Name::from("StdCF"));
        dict.insert("StrF", Name::from("StdCF"));
        dict.insert("EncryptMetadata", Object::Bool(true));
    }
    file_key
}

/// As [`revision_3_or_4`], for AES-256.
fn revision_6(encrypt: &Encrypt, p: u32, draw: &mut Draw, dict: &mut Dict) -> Vec<u8> {
    let file_key = draw.bytes::<32>();
    let user = utf8_password(&encrypt.user_password);
    let owner = utf8_password(&encrypt.owner_password);
    // Algorithm 8: the user entries.
    let (validation, salt): ([u8; 8], [u8; 8]) = (draw.bytes(), draw.bytes());
    let mut u = hash_r6(user, &validation, &[]).to_vec();
    u.extend_from_slice(&validation);
    u.extend_from_slice(&salt);
    let ue = aes_cbc(&hash_r6(user, &salt, &[]), [0; 16], &file_key, false);
    // Algorithm 9: the owner entries, over the whole user entry.
    let (validation, salt): ([u8; 8], [u8; 8]) = (draw.bytes(), draw.bytes());
    let mut o = hash_r6(owner, &validation, &u).to_vec();
    o.extend_from_slice(&validation);
    o.extend_from_slice(&salt);
    let oe = aes_cbc(&hash_r6(owner, &salt, &u), [0; 16], &file_key, false);
    // Algorithm 10: the permissions, encrypted (one block, ECB).
    let mut perms = [0u8; 16];
    perms[..4].copy_from_slice(&p.to_le_bytes());
    perms[4..8].copy_from_slice(&[0xFF; 4]);
    perms[8..12].copy_from_slice(b"Tadb");
    perms[12..].copy_from_slice(&draw.bytes::<4>());
    let perms = aes_cbc(&file_key, [0; 16], &perms, false);
    dict.insert("V", 5);
    dict.insert("R", 6);
    dict.insert("Length", 256);
    dict.insert("CF", crypt_filters("AESV3", 32));
    dict.insert("StmF", Name::from("StdCF"));
    dict.insert("StrF", Name::from("StdCF"));
    dict.insert("O", Object::String(o));
    dict.insert("U", Object::String(u));
    dict.insert("OE", Object::String(oe));
    dict.insert("UE", Object::String(ue));
    dict.insert("Perms", Object::String(perms));
    dict.insert("EncryptMetadata", Object::Bool(true));
    file_key.to_vec()
}

/// The crypt filter `StdCF`, with the method `method` and a key of `length` bytes.
fn crypt_filters(method: &str, length: i64) -> Dict {
    let mut filter = Dict::new();
    filter.insert("CFM", Name::from(method));
    filter.insert("AuthEvent", Name::from("DocOpen"));
    filter.insert("Length", length);
    let mut filters = Dict::new();
    filters.insert("StdCF", filter);
    filters
}
