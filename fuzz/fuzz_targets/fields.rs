#![no_main]
//! Whatever the bytes: reading the fields of a form, its field tree and its signature fields,
//! whether a name is taken, setting the size of the text of its text and choice fields, filling
//! them and taking its signature fields out never panic, and the document saves into a file that
//! opens again with the same pages.
//!
//!     cargo +nightly fuzz run fields fuzz/corpus/fields corpus/public -- -max_len=1048576

use std::collections::HashMap;

use libfuzzer_sys::fuzz_target;
use sealwax_annots::{FieldKind, FillValue};
use sealwax_core::{Document, OpenOptions, SaveOptions};

fuzz_target!(|data: &[u8]| {
    let options = OpenOptions::default().max_file_bytes(4 << 20);
    let Ok(mut document) = Document::open(data.to_vec(), &options) else {
        return;
    };
    let pages = document.page_count();
    let _ = document.signature_fields();
    let _ = document.field_nodes();
    let _ = document.field_name_taken("f");
    let Ok(found) = sealwax_annots::fields(&document, None) else {
        return;
    };
    let mut values = HashMap::new();
    for field in &found {
        if matches!(
            field.kind,
            FieldKind::Text | FieldKind::ComboBox | FieldKind::ListBox
        ) {
            // A name shared with a button, or a widget written in place, is refused.
            let _ = sealwax_annots::set_field_font_size(&mut document, &field.name, 9.0);
            values.insert(field.name.clone(), FillValue::Text("Sample".into()));
        }
    }
    if sealwax_annots::fill_fields(&mut document, &values).is_err() {
        return;
    }
    if sealwax_annots::remove_signatures(&mut document, "").is_err() {
        return;
    }
    let Ok(saved) = document.save(&SaveOptions::default()) else {
        return;
    };
    let reopened = Document::open(saved, &OpenOptions::default())
        .unwrap_or_else(|error| panic!("filled document does not reopen: {error}"));
    assert_eq!(reopened.page_count(), pages);
});
