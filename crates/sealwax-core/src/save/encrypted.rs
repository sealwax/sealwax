//! The encryption of a full save: its key, and where its dictionary goes.

use sha2::{Digest, Sha256};

use super::SaveOptions;
use super::xref::Entry;
use crate::encrypt::Security;
use crate::error::Result;
use crate::object::{ObjId, Object};
use crate::serialize::{self, SameRefs};

/// How a file is written encrypted.
pub(super) struct Encrypted {
    pub(super) security: Security,
    /// The first identifier of the file: the key of revisions 3 and 4 comes from it.
    pub(super) id: Vec<u8>,
    /// The number of the `/Encrypt` dictionary.
    pub(super) number: u32,
}

impl Encrypted {
    /// What `options` ask for, if they ask for an encryption: `known_id` is the first identifier of
    /// the document, `number` one no object has.
    pub(super) fn of(
        options: &SaveOptions,
        known_id: Option<&[u8]>,
        number: u32,
    ) -> Result<Option<Self>> {
        let Some(encrypt) = &options.encrypt else {
            return Ok(None);
        };
        let id = known_id.map_or_else(
            || {
                Sha256::new()
                    .chain_update(encrypt.seed)
                    .chain_update(b"ID")
                    .finalize()[..16]
                    .to_vec()
            },
            <[u8]>::to_vec,
        );
        Ok(Some(Self {
            security: Security::new(encrypt, &id)?,
            id,
            number,
        }))
    }

    /// Write the `/Encrypt` dictionary, itself never encrypted.
    pub(super) fn write_dictionary(&self, out: &mut Vec<u8>, entries: &mut Vec<(u32, Entry)>) {
        entries.push((self.number, Entry::InFile(out.len(), 0)));
        let dict = Object::Dict(self.security.dict.clone());
        serialize::indirect(out, ObjId::new(self.number), &dict, &SameRefs);
    }
}
