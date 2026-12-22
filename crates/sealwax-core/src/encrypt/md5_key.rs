//! The file key of revisions 2 to 4, and the user entry that tells a password is right (ISO
//! 32000-2, 7.6.4.3 and 7.6.4.4).

use md5::{Digest, Md5};

use super::ciphers::{PADDING, rc4};

/// What the file key comes from besides the user password.
pub(super) struct Md5Key<'a> {
    pub(super) revision: i64,
    /// The length of the key in bytes, from 1 to 16.
    pub(super) length: usize,
    /// The owner entry, `/O`.
    pub(super) owner: &'a [u8],
    /// The permissions, `/P`.
    pub(super) permissions: u32,
    /// The first identifier of the document.
    pub(super) id: &'a [u8],
    pub(super) encrypts_metadata: bool,
}

impl Md5Key<'_> {
    /// Algorithm 2: the file key `password`, padded to 32 bytes, gives.
    pub(super) fn file_key(&self, password: &[u8; 32]) -> Vec<u8> {
        let mut hasher = Md5::new()
            .chain_update(password)
            .chain_update(self.owner)
            .chain_update(self.permissions.to_le_bytes())
            .chain_update(self.id);
        if self.revision >= 4 && !self.encrypts_metadata {
            hasher.update([0xFF; 4]);
        }
        let mut key = hasher.finalize().to_vec();
        key.truncate(self.length);
        if self.revision >= 3 {
            for _ in 0..50 {
                key = Md5::digest(&key).to_vec();
                key.truncate(self.length);
            }
        }
        key
    }

    /// Algorithms 4 and 5: what the user entry, `/U`, of a document of that file key is; from
    /// revision 3, its first 16 bytes.
    pub(super) fn user_entry(&self, file_key: &[u8]) -> Vec<u8> {
        if self.revision == 2 {
            return rc4(file_key, &PADDING);
        }
        let hash = Md5::new()
            .chain_update(PADDING)
            .chain_update(self.id)
            .finalize()
            .to_vec();
        (0..=19u8).fold(hash, |entry, round| {
            let key: Vec<u8> = file_key.iter().map(|byte| byte ^ round).collect();
            rc4(&key, &entry)
        })
    }
}
