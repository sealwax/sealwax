//! Saving encrypted: RC4 128-bit, AES-128 and AES-256, with or without a user password, read
//! back with each password, and described as PyMuPDF describes it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::Read as _;

use flate2::read::ZlibDecoder;
use sealwax_core::{
    Cipher, Document, Encrypt, Error, Object, OpenOptions, PERMISSIONS, SaveOptions, XrefFormat,
};

fn document() -> Document {
    let mut doc = Document::empty().unwrap();
    doc.add_page(600.0, 800.0).unwrap();
    doc.add_page(300.0, 400.0).unwrap();
    let info = BTreeMap::from([("Title".to_owned(), "Chiffré".to_owned())]);
    doc.set_info(&info).unwrap();
    // A string in the catalog, which an encrypted save does not write as the other objects.
    let Some(Object::Dict(mut catalog)) = doc.object(doc.catalog_id()).unwrap() else {
        panic!("the catalog is a dictionary");
    };
    catalog.insert("Lang", Object::String(b"fr-CA".to_vec()));
    doc.set_object(doc.catalog_id(), Object::Dict(catalog));
    doc
}

fn encrypt(cipher: Cipher, user: &str) -> Encrypt {
    Encrypt {
        cipher,
        owner_password: "owner".to_owned(),
        user_password: user.to_owned(),
        permissions: 4 | 256,
        seed: [7; 32],
    }
}

fn open(data: &[u8], password: Option<&str>) -> Result<Document, Error> {
    let mut options = OpenOptions::default();
    if let Some(password) = password {
        options = options.password(password.to_owned());
    }
    Document::open(data.to_vec(), &options)
}

/// The types of cross-reference entry (ISO 32000-1, table 18): the object is in the file itself,
/// or in an object stream.
const IN_FILE: u8 = 1;
const IN_OBJECT_STREAM: u8 = 2;

/// The integer written after `key` in `text`.
fn integer_after(text: &str, key: &str) -> usize {
    let rest = text[text.find(key).unwrap() + key.len()..].trim_start();
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next().unwrap();
    digits.parse().unwrap()
}

/// Where a file saved with a cross-reference stream keeps its objects: the type of the entry of
/// each, by object number, and the number of the catalog.
fn entry_types(data: &[u8]) -> (Vec<u8>, usize) {
    let end = String::from_utf8_lossy(&data[data.len() - 40..]);
    let offset = integer_after(&end, "startxref");
    let marker = b"stream\n";
    let start = data[offset..]
        .windows(marker.len())
        .position(|window| window == marker)
        .map(|at| offset + at + marker.len())
        .unwrap();
    let dict = String::from_utf8_lossy(&data[offset..start]);
    // One byte of type, the offset or the object stream, two bytes of generation or index.
    let width = 1 + integer_after(&dict, "/W [1") + 2;
    let mut rows = Vec::new();
    ZlibDecoder::new(&data[start..start + integer_after(&dict, "/Length")])
        .read_to_end(&mut rows)
        .unwrap();
    let types: Vec<u8> = rows.chunks(width).map(|row| row[0]).collect();
    // A full save numbers its objects from 0 without a gap: the rows are in that order.
    assert_eq!(types.len(), integer_after(&dict, "/Size"));
    (types, integer_after(&dict, "/Root"))
}

#[test]
fn documents_saved_encrypted_open_with_each_password() {
    let doc = document();
    for (cipher, description) in [
        (Cipher::Rc4, "Standard V2 R3 128-bit RC4"),
        (Cipher::Aes128, "Standard V4 R4 128-bit AES"),
        (Cipher::Aes256, "Standard V5 R6 256-bit AES"),
    ] {
        for user in ["", "user"] {
            for xref in [XrefFormat::Stream, XrefFormat::Table] {
                let saved = doc
                    .save(
                        &SaveOptions::default()
                            .xref(xref)
                            .encrypt(encrypt(cipher, user)),
                    )
                    .unwrap();
                // hayro opens a document of revision 2 to 4 with its user password only (it
                // does not recover it from the owner's); qpdf and PyMuPDF take both.
                let owner: &[&str] = if cipher == Cipher::Aes256 {
                    &["owner"]
                } else {
                    &[]
                };
                let passwords: Vec<&str> = if user.is_empty() {
                    [&[""][..], owner].concat()
                } else {
                    // Without its password, it does not open.
                    assert!(
                        matches!(open(&saved, None), Err(Error::PasswordRequired)),
                        "{description} {xref:?}"
                    );
                    [&["user"][..], owner].concat()
                };
                for password in passwords {
                    let read = open(&saved, Some(password)).unwrap();
                    assert_eq!(read.page_count(), 2);
                    let metadata = read.metadata();
                    assert_eq!(
                        metadata.encryption.map(|e| e.description()).as_deref(),
                        Some(description)
                    );
                    // Strings are decrypted: the title reads back.
                    assert_eq!(
                        metadata.info.get("Title").map(String::as_str),
                        Some("Chiffré")
                    );
                    // The catalog's too, encrypted on its own when the others are packed.
                    let catalog = read.object(read.catalog_id()).unwrap().unwrap();
                    assert_eq!(
                        catalog.as_dict().and_then(|dict| dict.get(b"Lang")),
                        Some(&Object::String(b"fr-CA".to_vec())),
                        "{description} {xref:?}"
                    );
                }
                assert!(matches!(
                    open(&saved, Some("wrong")),
                    Err(Error::PasswordRequired)
                ));
            }
        }
    }
}

#[test]
fn an_encrypted_save_keeps_the_catalog_out_of_the_object_streams() {
    let doc = document();
    let in_file = |types: &[u8]| types.iter().filter(|kind| **kind == IN_FILE).count();
    // Not encrypted, the catalog is packed with the other objects.
    let (plain, catalog) = entry_types(&doc.save(&SaveOptions::default()).unwrap());
    assert_eq!(plain[catalog], IN_OBJECT_STREAM);
    for cipher in [Cipher::Rc4, Cipher::Aes128, Cipher::Aes256] {
        let saved = doc
            .save(&SaveOptions::default().encrypt(encrypt(cipher, "")))
            .unwrap();
        let (types, catalog) = entry_types(&saved);
        assert_eq!(types[catalog], IN_FILE, "{cipher:?}");
        // Two more objects in the file itself, the catalog and the encryption dictionary: the
        // others stay packed.
        assert_eq!(in_file(&types), in_file(&plain) + 2, "{cipher:?}");
    }
}

#[test]
fn an_owner_password_and_known_permissions_are_required() {
    let doc = document();
    let mut no_owner = encrypt(Cipher::Aes256, "");
    no_owner.owner_password.clear();
    assert!(matches!(
        doc.save(&SaveOptions::default().encrypt(no_owner)),
        Err(Error::InvalidArgument {
            what: "owner password"
        })
    ));
    let mut unknown = encrypt(Cipher::Aes128, "");
    unknown.permissions = PERMISSIONS | 1;
    assert!(matches!(
        doc.save(&SaveOptions::default().encrypt(unknown)),
        Err(Error::InvalidArgument {
            what: "permissions"
        })
    ));
}

#[test]
fn encryption_options_never_show_the_passwords() {
    let shown = format!("{:?}", encrypt(Cipher::Aes256, "user"));
    assert!(
        !shown.contains("owner") && !shown.contains("user"),
        "{shown}"
    );
}

#[test]
fn what_the_issuer_allows_reads_back_as_the_signed_integer_it_is() {
    for cipher in [Cipher::Rc4, Cipher::Aes256] {
        // Printing and filling forms, then printing alone.
        for (granted, flags) in [(4 | 256, -3644), (4, -3900)] {
            let encrypt = Encrypt {
                permissions: granted,
                ..encrypt(cipher, "")
            };
            let options = SaveOptions::default().encrypt(encrypt);
            let saved = document().save(&options).unwrap();
            let read = open(&saved, Some("")).unwrap();
            let encryption = read.metadata().encryption.unwrap();
            assert_eq!(encryption.permissions, Some(flags), "{cipher:?}");
            assert_eq!(
                encryption.allows_filling_forms(),
                Some(granted & 256 != 0),
                "{cipher:?}"
            );
        }
    }
    assert_eq!(document().metadata().encryption, None);
}
