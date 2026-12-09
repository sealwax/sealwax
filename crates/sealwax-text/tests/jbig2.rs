//! A JBIG2 image may draw as many regions as its data say: decoding it is bounded too.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use sealwax_core::{Document, Error, Limits, OpenOptions};
use sealwax_text::extract_image;

const SIDE: u32 = 1000;

/// A segment of type `kind` with data `data`, of page 1.
fn segment(number: u32, kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = number.to_be_bytes().to_vec();
    out.extend([kind, 0, 1]);
    out.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
    out.extend(data);
    out
}

/// The page of an image, then its segments.
fn page() -> Vec<u8> {
    let side = SIDE.to_be_bytes();
    segment(0, 48, &[&side[..], &side, &[0; 11]].concat())
}

/// An image with `regions`, each as large as it, of segment type `kind`.
fn image(kind: u8, regions: u32) -> Vec<u8> {
    let side = SIDE.to_be_bytes();
    let mut data = page();
    // At 0, 0; arithmetic coding with the usual neighbours, then nothing to decode.
    let usual = [0, 3, 0xff, 0xfd, 0xff, 2, 0xfe, 0xfe, 0xfe];
    let region = [&side[..], &side, &[0; 9], &usual, &[0; 8]].concat();
    for number in 1..=regions {
        data.extend(segment(number, kind, &region));
    }
    data
}

/// What extracting the one image of a page takes, `data` being its data.
fn extracted(data: &[u8], limits: Limits) -> Result<u32, String> {
    let hex: String = data.iter().map(|byte| format!("{byte:02x}")).collect();
    let dict = format!(
        "/Type /XObject /Subtype /Image /Width {SIDE} /Height {SIDE} /BitsPerComponent 1 \
         /ColorSpace /DeviceGray /Filter [/ASCIIHexDecode /JBIG2Decode]"
    );
    let pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 4 0 R \
         /Resources << /XObject << /I 5 0 R >> >> >> endobj\n\
         4 0 obj << /Length 5 >> stream\n/I Do\nendstream endobj\n\
         5 0 obj << {dict} /Length {} >> stream\n{hex}>\nendstream endobj\n\
         trailer << /Root 1 0 R >>\n",
        hex.len() + 1
    );
    let options = OpenOptions::default().limits(limits);
    let doc = Document::open(pdf.into_bytes(), &options).unwrap();
    match extract_image(&doc, 0, 0) {
        Ok(image) => Ok(image.width),
        Err(Error::LimitExceeded { what }) => Err(what.to_owned()),
        Err(other) => Err(format!("{other:?}")),
    }
}

/// 38 and 39 are regions drawn at once, 36 one kept for another: read by their headers or not.
#[test]
fn regions_drawn_again_and_again_are_refused() {
    let mut limits = Limits::default();
    limits.max_image_pixels = 4_000_000;
    for kind in [36, 38, 39] {
        for few in [1, 2, 3] {
            assert_eq!(
                extracted(&image(kind, few), limits),
                Ok(SIDE),
                "{kind} {few}"
            );
        }
        let refused = extracted(&image(kind, 20), limits);
        assert_eq!(refused, Err("max_image_pixels".to_owned()), "{kind}");
    }
}

#[test]
fn decoding_stops_at_the_deadline() {
    let limits = Limits::default().timeout(Duration::from_millis(100));
    let start = Instant::now();
    let stopped = extracted(&image(38, 200), limits);
    assert_eq!(stopped, Err("Timeout".to_owned()));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

/// hayro looks at the cancel handle at each row of a region coded with MMR: a tall scan, with
/// symbols beside it, was refused. Its rows still count.
#[test]
fn rows_coded_with_mmr_count_as_rows() {
    let side = SIDE.to_be_bytes();
    // Each row as the one above, blank: a bit.
    let rows = vec![0xff; usize::try_from(SIDE / 8).unwrap()];
    let region = [&side[..], &side, &[0; 9], &[1], &rows].concat();
    // No symbol, coded with Huffman tables.
    let symbols = [0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut limits = Limits::default();
    limits.max_image_pixels = 2_000_000;
    for (regions, expected) in [(1, Ok(SIDE)), (4, Err("max_image_pixels".to_owned()))] {
        let mut data = page();
        for number in 1..=regions {
            data.extend(segment(number, 38, &region));
        }
        data.extend(segment(regions + 1, 0, &symbols));
        assert_eq!(extracted(&data, limits), expected, "{regions}");
    }
}
