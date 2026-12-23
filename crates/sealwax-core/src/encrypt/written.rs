//! The encryption a document came with, read from its `/Encrypt` dictionary as its file writes it:
//! what writing the document with the same one takes.

use sha2::{Digest, Sha256};

use super::Cipher;
use super::ciphers::{PADDING, aes256_cbc_open, hash_r6};
use super::md5_key::Md5Key;
use crate::metadata::permission_bits as integer_of;
use crate::object::{Dict, Object};

/// What an `/Encrypt` dictionary says.
pub(super) struct Written<'a> {
    pub(super) cipher: Cipher,
    version: i64,
    revision: i64,
    /// The length of the file key, in bytes.
    length: usize,
    permissions: u32,
    encrypts_metadata: bool,
    owner: &'a [u8],
    user: &'a [u8],
    /// `/UE`, from revision 5: the file key, encrypted for the user password.
    user_key: &'a [u8],
}

impl<'a> Written<'a> {
    /// None when it is not the standard security handler, all strings and streams being encrypted
    /// with one of the ciphers of a save.
    pub(super) fn read(dict: &'a Dict) -> Option<Self> {
        let integer = |key: &[u8]| dict.get(key).cloned().and_then(integer_of).map(i64::from);
        let string = |key: &[u8]| match dict.get(key) {
            Some(Object::String(bytes)) => Some(bytes.as_slice()),
            _ => None,
        };
        if dict.get(b"Filter")?.as_name()? != b"Standard" {
            return None;
        }
        let (version, revision) = (integer(b"V")?, integer(b"R")?);
        let bytes = |default| usize::try_from(integer(b"Length").unwrap_or(default) / 8).ok();
        let (cipher, length) = match version {
            1 => (Cipher::Rc4, 5),
            2 => (Cipher::Rc4, bytes(40)?),
            4 => (crypt_filter(dict)?, bytes(128)?),
            5 => (crypt_filter(dict)?, 32),
            _ => return None,
        };
        let known = match cipher {
            Cipher::Aes256 => version == 5 && matches!(revision, 5 | 6),
            Cipher::Rc4 | Cipher::Aes128 => {
                version < 5 && (2..=4).contains(&revision) && (1..=16).contains(&length)
            }
        };
        known.then_some(Self {
            cipher,
            version,
            revision,
            length,
            permissions: integer_of(dict.get(b"P")?.clone())?.cast_unsigned(),
            encrypts_metadata: dict.get(b"EncryptMetadata") != Some(&Object::Bool(false)),
            owner: string(b"O")?,
            user: string(b"U")?,
            user_key: string(b"UE").unwrap_or_default(),
        })
    }

    /// Whether the document's metadata is left in the clear: only from version 4, whatever an
    /// earlier one says.
    pub(super) fn leaves_metadata_clear(&self) -> bool {
        self.version >= 4 && !self.encrypts_metadata
    }

    /// The file key, when the document opens without a password. `id` is its first identifier.
    pub(super) fn file_key(&self, id: &[u8]) -> Option<Vec<u8>> {
        if self.cipher == Cipher::Aes256 {
            return self.file_key_from_user_entry();
        }
        let from = Md5Key {
            revision: self.revision,
            length: self.length,
            owner: self.owner,
            permissions: self.permissions,
            id,
            encrypts_metadata: self.encrypts_metadata,
        };
        let mut key = from.file_key(&PADDING);
        let user = from.user_entry(&key);
        if self.user.get(..user.len())? != user {
            return None;
        }
        // Readers take one of 16 bytes from version 4, a shorter one completed with zeros.
        if self.version == 4 {
            key.resize(16, 0);
        }
        Some(key)
    }

    /// Algorithm 2.A: `/U` is a hash, the salt that validates it, and the salt of the key.
    fn file_key_from_user_entry(&self) -> Option<Vec<u8>> {
        let hash = |salt: &[u8]| -> [u8; 32] {
            if self.revision == 5 {
                Sha256::digest(salt).into()
            } else {
                hash_r6(b"", salt, &[])
            }
        };
        let (check, salts) = self.user.get(..48)?.split_at(32);
        let (validation, salt) = salts.split_at(8);
        if hash(validation) != *check {
            return None;
        }
        aes256_cbc_open(&hash(salt), self.user_key.get(..32)?)
    }
}

/// The cipher of the crypt filters `/StmF` and `/StrF` name, in `/CF`: None when they differ, or
/// when embedded files have another.
fn crypt_filter(dict: &Dict) -> Option<Cipher> {
    let cipher = |key: &[u8]| {
        // `Identity` encrypts nothing, even when `/CF` has one of that name.
        let name = dict
            .get(key)?
            .as_name()
            .filter(|name| *name != b"Identity")?;
        let filter = dict.get(b"CF")?.as_dict()?.get(name)?;
        match filter.as_dict()?.get(b"CFM")?.as_name()? {
            b"V2" => Some(Cipher::Rc4),
            b"AESV2" => Some(Cipher::Aes128),
            b"AESV3" => Some(Cipher::Aes256),
            _ => None,
        }
    };
    let streams = cipher(b"StmF")?;
    let alike = cipher(b"StrF") == Some(streams)
        && (dict.get(b"EFF").is_none() || cipher(b"EFF") == Some(streams));
    alike.then_some(streams)
}
