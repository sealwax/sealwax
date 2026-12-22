//! The encryption of a full save: its key, and where its dictionary goes.

use sha2::{Digest, Sha256};

use super::options::{Protection, Seed};
use super::xref::Entry;
use super::{Renumbered, SaveOptions, Source};
use crate::encrypt::{Clear, Encrypt, Security};
use crate::error::{Error, Result};
use crate::object::{Dict, Name, ObjId, Object, Stream, drop_crypt_filter};
use crate::serialize::{self, Refs as _, SameRefs};

/// How a file is written encrypted.
pub(super) struct Encrypted {
    pub(super) security: Security,
    /// The first identifier of the file: the key of revisions 2 to 4 comes from it.
    pub(super) id: Vec<u8>,
    /// The number of the `/Encrypt` dictionary.
    pub(super) number: u32,
}

impl Encrypted {
    /// What `options` ask for, if they ask for an encryption, for the objects of `source` numbered
    /// by `refs`: `known_id` is the first identifier of the document, `number` one no object has.
    pub(super) fn of(
        options: &SaveOptions,
        source: &Source<'_>,
        refs: &Renumbered,
        known_id: Option<&[u8]>,
        number: u32,
    ) -> Result<Option<Self>> {
        let (security, id) = match &options.protection {
            Protection::New(encrypt) => {
                let id = known_id.map_or_else(|| new_id(encrypt), <[u8]>::to_vec);
                (Security::new(encrypt, &id)?, id)
            }
            Protection::Kept(seed) if source.doc.is_encrypted() => {
                let id = source.doc.base_trailer().key_id(source.doc.pdf());
                (kept(source, refs, &id, *seed)?, id)
            }
            Protection::Kept(_) | Protection::None => return Ok(None),
        };
        Ok(Some(Self {
            security,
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

/// The first identifier of a document that has none.
fn new_id(encrypt: &Encrypt) -> Vec<u8> {
    Sha256::new()
        .chain_update(encrypt.seed)
        .chain_update(b"ID")
        .finalize()[..16]
        .to_vec()
}

/// The encryption the document came with.
fn kept(source: &Source<'_>, refs: &Renumbered, id: &[u8], seed: Seed) -> Result<Security> {
    let doc = source.doc;
    let refused = |what| Error::EncryptionNotKept { what };
    let dict = doc.base_trailer().encrypt_as_written(doc.pdf());
    let dict = dict.ok_or(refused("its encryption dictionary cannot be read"))?;
    // They would lead to other objects once renumbered.
    let mut refers = false;
    super::visit_refs(&Object::Dict(dict.clone()), &mut |_| refers = true);
    if refers {
        return Err(refused("its encryption dictionary is in several objects"));
    }
    let owner = dict.get(b"O").cloned();
    let security = Security::kept(dict, id, metadata(source, refs)?, seed.0)?;
    // Where the document is read decrypted, so are the strings of this dictionary.
    if let Some(Object::Ref(id)) = doc.base_trailer().encrypt()
        && let Some(Object::Dict(read)) = source.load(*id)?
        && read.get(b"O") == owner.as_ref()
    {
        return Err(refused("its contents are not read decrypted"));
    }
    Ok(security)
}

/// The metadata of the document, as it is written when it is left in the clear: it first goes
/// through the filter `Crypt`, which changes nothing. Some readers know it by that alone, not by
/// `/EncryptMetadata`.
fn metadata(source: &Source<'_>, refs: &Renumbered) -> Result<Option<Clear>> {
    let catalog = source.load(source.doc.catalog_id())?;
    let catalog = catalog.as_ref().and_then(Object::as_dict);
    let id = catalog.and_then(|catalog| catalog.get(b"Metadata")?.as_ref_id());
    let Some((id, number)) = id.and_then(|id| Some((id, refs.map(id)?.number))) else {
        return Ok(None);
    };
    let Some(Object::Stream(Stream { mut dict, .. })) = source.load(id)? else {
        return Ok(None);
    };
    drop_crypt_filter(&mut dict);
    let several = |value: Option<&Object>| -> Result<Vec<Object>> {
        let value = match value {
            Some(Object::Ref(id)) => source.load(*id)?,
            other => other.cloned(),
        };
        Ok(match value {
            None | Some(Object::Null) => Vec::new(),
            Some(Object::Array(items)) => items,
            Some(other) => vec![other],
        })
    };
    let mut filters = several(dict.get(b"Filter"))?;
    let mut parameters = several(dict.get(b"DecodeParms"))?;
    parameters.resize(filters.len(), Object::Null);
    let mut identity = Dict::new();
    identity.insert("Type", Name::from("CryptFilterDecodeParms"));
    identity.insert("Name", Name::from("Identity"));
    filters.insert(0, Object::Name(Name::from("Crypt")));
    parameters.insert(0, Object::Dict(identity));
    let mut entries = Dict::new();
    entries.insert("Filter", filters);
    entries.insert("DecodeParms", parameters);
    Ok(Some(Clear { number, entries }))
}
