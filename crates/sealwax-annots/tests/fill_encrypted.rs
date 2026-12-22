//! A form filled in a document that keeps the encryption its issuer gave it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use sealwax_annots::{FillValue, NewField, NewFieldKind, add_field, field_values, fill_fields};
use sealwax_core::{Document, OpenOptions, SaveOptions, XrefFormat};

/// Documents that open without a password, by how their issuer encrypted them.
const ENCRYPTED: [(&str, &[u8]); 4] = [
    (
        "Standard V1 R2 40-bit RC4",
        include_bytes!("../../sealwax-core/tests/data/encrypted-rc4-40.pdf"),
    ),
    (
        "Standard V2 R3 128-bit RC4",
        include_bytes!("../../sealwax-core/tests/data/encrypted-rc4-128.pdf"),
    ),
    (
        "Standard V4 R4 128-bit AES",
        include_bytes!("../../sealwax-core/tests/data/owner-protected.pdf"),
    ),
    (
        "Standard V5 R6 256-bit AES",
        include_bytes!("../../sealwax-core/tests/data/encrypted-aes-256.pdf"),
    ),
];

#[test]
fn a_form_filled_keeps_its_encryption() {
    for (description, data) in ENCRYPTED {
        for format in [XrefFormat::Stream, XrefFormat::Table] {
            let kept = |doc: &Document, seed| {
                let options = SaveOptions::default().xref(format);
                let saved = doc.save(&options.keep_encryption([seed; 32])).unwrap();
                Document::open(saved, &OpenOptions::default()).unwrap()
            };
            let issued = Document::open(data, &OpenOptions::default()).unwrap();
            let encryption = issued.metadata().encryption.unwrap();
            assert_eq!(encryption.description(), description);

            let mut form = kept(&issued, 1);
            let rect = [100.0, 100.0, 280.0, 120.0];
            let field = NewField::new("name", NewFieldKind::Text, 0, rect);
            add_field(&mut form, &field).unwrap();
            let mut form = kept(&form, 2);
            let value = HashMap::from([("name".to_owned(), FillValue::Text("Été".into()))]);
            assert_eq!(fill_fields(&mut form, &value).unwrap().occurrences, 1);
            let filled = kept(&form, 3);

            let values: HashMap<_, _> = field_values(&filled).unwrap().into_iter().collect();
            assert_eq!(values["name"], ["Été"], "{description} {format:?}");
            // Its permissions are part of it.
            let after = filled.metadata().encryption;
            assert_eq!(after, Some(encryption), "{description} {format:?}");
        }
    }
}
