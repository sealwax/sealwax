//! Saving with the encryption the document came with: its passwords and what its issuer allows
//! stay, and it says why when they cannot.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashMap;

use sealwax_core::{
    Cipher, Document, Encrypt, Error, ObjId, Object, OpenOptions, SaveOptions, Stream, XrefFormat,
};

const FORMATS: [XrefFormat; 2] = [XrefFormat::Stream, XrefFormat::Table];
const CIPHERS: [Cipher; 3] = [Cipher::Rc4, Cipher::Aes128, Cipher::Aes256];

/// Documents that open without a password, encrypted by PyMuPDF and, with their metadata in the
/// clear, by qpdf.
const ENCRYPTED: [(&str, &[u8]); 6] = [
    ("RC4 40", include_bytes!("data/encrypted-rc4-40.pdf")),
    ("RC4 128", include_bytes!("data/encrypted-rc4-128.pdf")),
    ("AES-128", include_bytes!("data/owner-protected.pdf")),
    ("AES-256", include_bytes!("data/encrypted-aes-256.pdf")),
    ("AES-128, clear metadata", CLEAR_AES_128),
    ("AES-256, clear metadata", CLEAR_AES_256),
];
/// Documents of one page, title and metadata that open without a password, encrypted in ways the
/// ones above are not. Written by hand, each object encrypted as ISO 32000 says.
const UNUSUAL: [(&str, &[u8]); 9] = [
    (
        "revision 5",
        include_bytes!("data/encryption/revision-5.pdf"),
    ),
    (
        "version 4, a key of 40 bits",
        include_bytes!("data/encryption/version-4-key-of-40-bits.pdf"),
    ),
    (
        "version 1, /Length 128",
        include_bytes!("data/encryption/version-1-length-128.pdf"),
    ),
    (
        "/Length a real number",
        include_bytes!("data/encryption/length-real.pdf"),
    ),
    (
        "/P unsigned",
        include_bytes!("data/encryption/permissions-unsigned.pdf"),
    ),
    (
        "no /ID",
        include_bytes!("data/encryption/no-identifier.pdf"),
    ),
    (
        "/ID of one string",
        include_bytes!("data/encryption/one-identifier.pdf"),
    ),
    (
        "/ID in an object",
        include_bytes!("data/encryption/identifiers-in-an-object.pdf"),
    ),
    (
        "a filter Crypt in an object",
        include_bytes!("data/encryption/crypt-filter-in-an-object.pdf"),
    ),
];
/// As these, its metadata left in the clear.
const FILTER_IN_AN_OBJECT: &[u8] =
    include_bytes!("data/encryption/metadata-filter-in-an-object.pdf");
const CLEAR_AES_128: &[u8] = include_bytes!("data/clear-metadata-aes-128.pdf");
const CLEAR_AES_256: &[u8] = include_bytes!("data/clear-metadata-aes-256.pdf");

fn open(data: &[u8]) -> Document {
    Document::open(data.to_vec(), &OpenOptions::default()).unwrap()
}

fn keeping(xref: XrefFormat) -> SaveOptions {
    SaveOptions::default().xref(xref).keep_encryption([9; 32])
}

/// A document of one page, with a title, encrypted by sealwax.
fn encrypted(cipher: Cipher, user: &str, xref: XrefFormat) -> Vec<u8> {
    let mut doc = Document::empty().unwrap();
    doc.add_page(600.0, 800.0).unwrap();
    doc.set_info(&[("Title".to_owned(), "Été".to_owned())].into())
        .unwrap();
    let encrypt = Encrypt {
        cipher,
        owner_password: "owner".to_owned(),
        user_password: user.to_owned(),
        permissions: 4 | 256,
        seed: [7; 32],
    };
    doc.save(&SaveOptions::default().xref(xref).encrypt(encrypt))
        .unwrap()
}

/// `file` with `to` in the place of `from`, in its encryption dictionary: written last, only the
/// cross-reference moves.
fn with(file: &[u8], from: &str, to: &str) -> Vec<u8> {
    let find = |data: &[u8], what: &[u8]| data.windows(what.len()).rposition(|it| it == what);
    let at = find(file, from.as_bytes()).unwrap();
    let mut out = [&file[..at], to.as_bytes(), &file[at + from.len()..]].concat();
    out.truncate(find(&out, b"startxref").unwrap());
    let xref = find(&out, b"\nxref\n").unwrap() + 1;
    out.extend(format!("startxref\n{xref}\n%%EOF\n").as_bytes());
    out
}

/// What the encryption dictionary of a file sealwax wrote holds, as it is written, in any order: it
/// is never encrypted.
fn dictionary(file: &[u8]) -> Vec<String> {
    let find = |data: &[u8], what: &[u8]| data.windows(what.len()).position(|it| it == what);
    let start = file.windows(9).rposition(|it| it == b"/Standard").unwrap();
    let start = file[..start].windows(4).rposition(|it| it == b" obj");
    let dictionary = &file[start.unwrap()..];
    let dictionary = &dictionary[..find(dictionary, b"endobj").unwrap()];
    let written = String::from_utf8(dictionary.to_vec()).unwrap();
    let mut words: Vec<String> = written.split_whitespace().map(str::to_owned).collect();
    words.sort();
    words
}

/// The objects of `doc` in the order a save writes them, each reference that of its place there.
fn contents(doc: &Document) -> Vec<Object> {
    let order = doc.reachable_objects().unwrap();
    let places = (1..).map(ObjId::new);
    let places: HashMap<ObjId, ObjId> = order.iter().copied().zip(places).collect();
    let object = |id: &ObjId| placed(&doc.object(*id).unwrap().unwrap(), &places);
    order.iter().map(object).collect()
}

fn placed(object: &Object, places: &HashMap<ObjId, ObjId>) -> Object {
    let entries = |dict: &sealwax_core::Dict| {
        let mut out = sealwax_core::Dict::new();
        for (key, value) in dict.iter() {
            out.insert(key.clone(), placed(value, places));
        }
        out
    };
    match object {
        Object::Ref(id) => places.get(id).map_or(Object::Null, |id| Object::Ref(*id)),
        Object::Array(items) => {
            Object::Array(items.iter().map(|item| placed(item, places)).collect())
        }
        Object::Dict(dict) => Object::Dict(entries(dict)),
        Object::Stream(stream) => Object::Stream(Stream {
            dict: entries(&stream.dict),
            data: stream.data.clone(),
        }),
        other => other.clone(),
    }
}

/// The data of the streams of `doc`.
fn contents_of(doc: &Document) -> Vec<Vec<u8>> {
    let data = |object| match object {
        Object::Stream(stream) => Some(stream.data),
        _ => None,
    };
    contents(doc).into_iter().filter_map(data).collect()
}

fn refusal(doc: &Document) -> &'static str {
    match doc.save(&keeping(XrefFormat::Stream)) {
        Err(Error::EncryptionNotKept { what }) => what,
        other => panic!("{:?}", other.map(|data| data.len())),
    }
}

/// The version, the revision, the permissions and the title of an encrypted document.
fn said(doc: &Document) -> (i64, i64, Option<i32>, Option<String>) {
    let metadata = doc.metadata();
    let encryption = metadata.encryption.unwrap();
    let title = metadata.info.get("Title").cloned();
    let (version, revision) = (encryption.version, encryption.revision);
    (version, revision, encryption.permissions, title)
}

#[test]
fn a_document_keeps_its_encryption_and_its_contents() {
    for (name, data) in ENCRYPTED.into_iter().chain(UNUSUAL) {
        let doc = open(data);
        for format in FORMATS {
            let case = format!("{name} {format:?}");
            let saved = doc.save(&keeping(format)).unwrap();
            let read = open(&saved);
            assert_eq!(said(&read), said(&doc), "{case}");
            assert_eq!(contents(&read), contents(&doc), "{case}");
            // Again, from what sealwax wrote.
            let again = read.save(&keeping(format)).unwrap();
            assert_eq!(dictionary(&again), dictionary(&saved), "{case}");
            assert_eq!(contents(&open(&again)), contents(&doc), "{case}");
        }
    }
}

/// The entries the passwords are checked with are those of the issuer, to the byte.
#[test]
fn the_passwords_stay() {
    for cipher in CIPHERS {
        for format in FORMATS {
            let data = encrypted(cipher, "", format);
            let mut doc = open(&data);
            doc.add_page(100.0, 100.0).unwrap();
            let saved = doc.save(&keeping(format)).unwrap();
            assert_eq!(dictionary(&saved), dictionary(&data), "{cipher:?}");
            assert_eq!(open(&saved).page_count(), 2);
        }
    }
}

#[test]
fn a_document_to_repair_keeps_its_encryption() {
    for cipher in CIPHERS {
        for format in FORMATS {
            let data = encrypted(cipher, "", format);
            let saved = open(&common::damaged(&data)).save(&keeping(format));
            let saved = saved.unwrap();
            assert_eq!(dictionary(&saved), dictionary(&data), "{cipher:?}");
            assert_eq!(contents(&open(&saved)), contents(&open(&data)));
        }
    }
}

#[test]
fn metadata_in_the_clear_stays_so_and_says_it() {
    for data in [CLEAR_AES_128, CLEAR_AES_256] {
        for format in FORMATS {
            let saved = open(data).save(&keeping(format)).unwrap();
            let text = String::from_utf8_lossy(&saved);
            assert!(text.contains("<x:xmpmeta"), "{format:?}");
            // Readers exist that decrypt it unless it says so itself.
            assert!(text.contains("/Filter [/Crypt]"), "{format:?}");
            assert!(text.contains("/Name /Identity"), "{format:?}");
        }
    }
    let saved = open(FILTER_IN_AN_OBJECT).save(&keeping(XrefFormat::Table));
    let saved = saved.unwrap();
    assert!(String::from_utf8_lossy(&saved).contains("/Filter [/Crypt /FlateDecode]"));
    assert_eq!(
        contents_of(&open(&saved)),
        contents_of(&open(FILTER_IN_AN_OBJECT))
    );
    // Compressed, it still is.
    let mut doc = open(CLEAR_AES_256);
    let Some(Object::Dict(catalog)) = doc.object(doc.catalog_id()).unwrap() else {
        panic!("the catalog is a dictionary");
    };
    let id = catalog.get(b"Metadata").and_then(Object::as_ref_id);
    let mut dict = sealwax_core::Dict::new();
    dict.insert("Filter", sealwax_core::Name::from("ASCIIHexDecode"));
    let data = b"3c3e>".to_vec();
    let compressed = Object::Stream(Stream { dict, data });
    doc.set_object(id.unwrap(), compressed);
    let saved = doc.save(&keeping(XrefFormat::Table)).unwrap();
    let text = String::from_utf8_lossy(&saved);
    assert!(text.contains("/Filter [/Crypt /ASCIIHexDecode]"));
    assert!(text.contains("stream\n3c3e>\nendstream"));
}

/// Before version 4, nothing is left in the clear, whatever the dictionary says.
#[test]
fn metadata_is_encrypted_when_the_version_leaves_none_in_the_clear() {
    let mut doc = open(&encrypted(Cipher::Rc4, "", XrefFormat::Table));
    let data = b"<x:xmpmeta/>".to_vec();
    let dict = sealwax_core::Dict::new();
    let metadata = doc
        .add_object(Object::Stream(Stream { dict, data }))
        .unwrap();
    let Some(Object::Dict(mut catalog)) = doc.object(doc.catalog_id()).unwrap() else {
        panic!("the catalog is a dictionary");
    };
    catalog.insert("Metadata", Object::Ref(metadata));
    doc.set_object(doc.catalog_id(), Object::Dict(catalog));
    let saved = doc.save(&keeping(XrefFormat::Table)).unwrap();
    let doc = open(&with(&saved, "/V 2", "/EncryptMetadata false /V 2"));
    let saved = doc.save(&keeping(XrefFormat::Table)).unwrap();
    assert!(!String::from_utf8_lossy(&saved).contains("xmpmeta"));
    assert_eq!(contents(&open(&saved)), contents(&doc));
}

#[test]
fn a_document_that_asks_for_a_password_is_refused() {
    for cipher in CIPHERS {
        let data = encrypted(cipher, "user", XrefFormat::Stream);
        for password in ["user", "owner"] {
            let options = OpenOptions::default().password(password);
            let doc = Document::open(data.clone(), &options).unwrap();
            assert_eq!(refusal(&doc), "its user password is not empty");
            // Without the option, it is still saved in the clear.
            let saved = doc.save(&SaveOptions::default()).unwrap();
            assert!(!open(&saved).is_encrypted());
        }
    }
}

#[test]
fn a_document_not_encrypted_all_alike_is_refused() {
    let what = "its strings and streams are not all encrypted with RC4, AES-128 or AES-256";
    let data = encrypted(Cipher::Aes128, "", XrefFormat::Table);
    for (from, to) in [
        ("/StrF /StdCF", "/StrF /Identity"),
        ("/StmF /StdCF", "/StmF /Identity"),
        ("/StmF /StdCF", "/EFF /Identity /StmF /StdCF"),
    ] {
        assert_eq!(refusal(&open(&with(&data, from, to))), what, "{to}");
    }
    // No crypt filter goes by that name.
    let named = with(&data, "/CF <<", "/CF << /Identity << /CFM /AESV2 >>");
    let named = with(&named, "/StmF /StdCF", "/StmF /Identity");
    let named = with(&named, "/StrF /StdCF", "/StrF /Identity");
    assert_eq!(refusal(&open(&named)), what);
    // Two names of one method are alike.
    let two = "/CF << /Other << /CFM /AESV2 >>";
    let two = with(&with(&data, "/CF <<", two), "/StrF /StdCF", "/StrF /Other");
    let saved = open(&two).save(&keeping(XrefFormat::Stream)).unwrap();
    assert_eq!(contents(&open(&saved)), contents(&open(&data)));
}

/// The keyword glued to its trailer, hayro does not see it once `startxref` is wrong, and reads the
/// document as it is written: encrypted, it would be so twice.
#[test]
fn a_document_not_read_decrypted_is_refused() {
    let data = encrypted(Cipher::Aes256, "", XrefFormat::Table);
    let glued = with(&data, "trailer\n<<", "trailer<<");
    assert!(open(&glued).save(&keeping(XrefFormat::Table)).is_ok());
    let doc = open(&common::damaged(&glued));
    assert!(doc.is_encrypted());
    assert_eq!(refusal(&doc), "its contents are not read decrypted");
}

/// The filter would say that it is not encrypted.
#[test]
fn a_page_whose_contents_pass_through_the_filter_crypt_is_encrypted_as_the_others() {
    let contents = "<< /Length 7 /Filter /Crypt /DecodeParms << /Name /Identity >> >>\n\
        stream\n0 0 m S\nendstream";
    let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Contents 4 0 R >>";
    let other = open(&common::pdf(
        &[
            (1, "<< /Type /Catalog /Pages 2 0 R >>"),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            (3, page),
            (4, contents),
        ],
        false,
    ));
    let mut kept = open(&encrypted(Cipher::Aes256, "", XrefFormat::Table));
    let anew = Encrypt {
        cipher: Cipher::Aes256,
        owner_password: "owner".to_owned(),
        user_password: String::new(),
        permissions: 4,
        seed: [1; 32],
    };
    kept.append_pages(&other).unwrap();
    for (doc, options) in [
        (&kept, keeping(XrefFormat::Table)),
        (&other, SaveOptions::default().encrypt(anew)),
    ] {
        let saved = doc.save(&options).unwrap();
        assert!(!String::from_utf8_lossy(&saved).contains("/Crypt"));
        let read = contents_of(&open(&saved));
        assert!(read.contains(&b"0 0 m S".to_vec()));
    }
}

#[test]
fn a_dictionary_in_several_objects_is_refused() {
    let data = encrypted(Cipher::Aes256, "", XrefFormat::Table);
    let doc = open(&with(&data, "/V 5", "/Other 1 0 R /V 5"));
    let what = "its encryption dictionary is in several objects";
    assert_eq!(refusal(&doc), what);
}

#[test]
fn without_an_encryption_to_keep_the_save_is_the_usual_one() {
    let mut doc = Document::empty().unwrap();
    doc.add_page(600.0, 800.0).unwrap();
    for format in FORMATS {
        let usual = doc.save(&SaveOptions::default().xref(format)).unwrap();
        assert_eq!(doc.save(&keeping(format)).unwrap(), usual);
    }
    // And the default is to keep none.
    for (name, data) in ENCRYPTED {
        let saved = open(data).save(&SaveOptions::default()).unwrap();
        assert!(!open(&saved).is_encrypted(), "{name}");
    }
}

#[test]
fn the_last_encryption_asked_for_counts() {
    let doc = open(&encrypted(Cipher::Rc4, "", XrefFormat::Stream));
    let anew = Encrypt {
        cipher: Cipher::Aes256,
        owner_password: "other".to_owned(),
        user_password: String::new(),
        permissions: 4,
        seed: [1; 32],
    };
    let version = |options: &SaveOptions| {
        let saved = open(&doc.save(options).unwrap());
        saved.metadata().encryption.unwrap().version
    };
    let options = SaveOptions::default();
    let kept_last = options
        .clone()
        .encrypt(anew.clone())
        .keep_encryption([9; 32]);
    assert_eq!(version(&kept_last), 2);
    assert_eq!(version(&options.keep_encryption([9; 32]).encrypt(anew)), 5);
}

#[test]
fn the_seed_makes_the_file_and_is_never_shown() {
    let doc = open(&encrypted(Cipher::Aes256, "", XrefFormat::Stream));
    let save = |seed| doc.save(&SaveOptions::default().keep_encryption([seed; 32]));
    assert_eq!(save(201).unwrap(), save(201).unwrap());
    assert_ne!(save(201).unwrap(), save(202).unwrap());
    let shown = format!("{:?}", SaveOptions::default().keep_encryption([201; 32]));
    assert!(!shown.contains("201"), "{shown}");
}
