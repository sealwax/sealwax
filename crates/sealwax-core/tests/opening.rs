//! What opening a document may take is bounded before hayro opens it: its page tree, and the object
//! streams of an encrypted one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use sealwax_core::{
    Cipher, Document, Encrypt, Error, Limits, OpenOptions, PERMISSIONS, SaveOptions,
};

/// What opening `data` is refused for, or the pages it has.
fn opened(data: &[u8], options: &OpenOptions) -> Result<usize, String> {
    match Document::open(data.to_vec(), options) {
        Ok(document) => Ok(document.page_count()),
        Err(Error::LimitExceeded { what }) => Err(what.to_owned()),
        Err(other) => Err(format!("{other:?}")),
    }
}

/// A document whose page tree has `tree`, object 3 and on being `more`.
fn with_tree(tree: &str, more: &[&str]) -> Vec<u8> {
    let tree = format!("<< /Type /Pages {tree} >>");
    let mut objects = vec![(1, "<< /Type /Catalog /Pages 2 0 R >>"), (2, tree.as_str())];
    objects.extend((3..).zip(more.iter().copied()));
    common::pdf(&objects, false)
}

/// A page may be written with four bytes, and hayro keeps some hundreds for each.
#[test]
fn a_page_tree_that_takes_too_much_is_refused() {
    let data = with_tree(&format!("/Kids [{}]", "<<>>".repeat(600_000)), &[]);
    let refused = opened(&data, &OpenOptions::default());
    assert_eq!(refused, Err("page tree".to_owned()));
}

#[test]
fn a_page_tree_is_read_within_the_deadline() {
    let boxes = format!("[0 0 9 9 {}]", "1 ".repeat(500_000));
    let kids = "<< /MediaBox 3 0 R >>".repeat(400);
    let data = with_tree(&format!("/Kids [{kids}]"), &[&boxes]);
    let limits = Limits::default().timeout(Duration::from_millis(50));
    let start = Instant::now();
    let refused = opened(&data, &OpenOptions::default().limits(limits));
    assert_eq!(refused, Err("Timeout".to_owned()));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn many_pages_and_those_of_a_damaged_document_are_read() {
    let kids = "<< /Type /Page >>".repeat(50_000);
    let tree = format!("/Count 50000 /Resources << /Font << /F 3 0 R >> >> /Kids [{kids}]");
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let whole = with_tree(&tree, &[font]);
    assert_eq!(opened(&whole, &OpenOptions::default()), Ok(50_000));
    let objects = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, "<< /Type /Pages /Count 1 /Kids [3 0 R] >>"),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>"),
    ];
    let damaged = common::pdf(&objects, true);
    assert_eq!(opened(&damaged, &OpenOptions::default()), Ok(1));
}

/// A document with an object of 1 MB in an object stream, encrypted with `cipher`.
fn encrypted(cipher: Cipher, user: &str) -> Vec<u8> {
    let long = format!("[{}]", "0 ".repeat(1 << 19));
    let objects = [
        (1, "<< /Type /Catalog /Pages 2 0 R /Long 4 0 R >>"),
        (2, "<< /Type /Pages /Count 1 /Kids [3 0 R] >>"),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>"),
        (4, long.as_str()),
    ];
    let plain = Document::open(common::pdf(&objects, false), &OpenOptions::default()).unwrap();
    let encrypt = Encrypt {
        cipher,
        owner_password: "owner".to_owned(),
        user_password: user.to_owned(),
        permissions: PERMISSIONS,
        seed: [7; 32],
    };
    let saved = plain
        .save(&SaveOptions::default().encrypt(encrypt))
        .unwrap();
    assert!(saved.len() < 1 << 18, "in an object stream");
    saved
}

/// `data` with its last `startxref` leading nowhere.
fn damaged(data: &[u8]) -> Vec<u8> {
    let mut data = data.to_vec();
    let at = data.windows(9).rposition(|it| it == b"startxref").unwrap();
    data.truncate(at);
    data.extend(b"startxref\n7\n%%EOF\n");
    data
}

#[test]
fn the_object_streams_of_an_encrypted_document_are_bounded() {
    let mut small = Limits::default();
    small.max_stream_bytes = 1 << 18;
    for cipher in [Cipher::Rc4, Cipher::Aes128, Cipher::Aes256] {
        for user in ["", "user"] {
            let whole = encrypted(cipher, user);
            for (state, data) in [("whole", whole.clone()), ("damaged", damaged(&whole))] {
                let case = format!("{cipher:?} {user:?} {state}");
                let with = OpenOptions::default().password(user);
                assert_eq!(opened(&data, &with), Ok(1), "{case}");
                let refused = opened(&data, &with.limits(small));
                assert_eq!(refused, Err("max_stream_bytes".to_owned()), "{case}");
                let wrong = OpenOptions::default().password("wrong");
                if !user.is_empty() && state == "whole" {
                    let refused = opened(&data, &wrong);
                    assert_eq!(refused, Err("PasswordRequired".to_owned()), "{case}");
                }
            }
        }
    }
}
