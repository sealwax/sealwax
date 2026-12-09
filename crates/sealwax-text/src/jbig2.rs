//! What decoding a JBIG2 image takes: its data may draw as many regions as they like, each as large
//! as the image, and symbols no region shows.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hayro_interpret::hayro_syntax::object::Stream;
use hayro_jbig2::{CancelHandle, DecodeSettings, Globals, Page};
use sealwax_core::{Error, Limits, Result};

/// The pixels the decoder works on between two checks.
const BETWEEN_CHECKS: u64 = 1 << 16;
/// How many times over the image the regions of ordinary data draw, at most.
const ORDINARY: u64 = 2;
/// What decoding a row coded with MMR is counted as, at least, in pixels.
const ROW_AT_LEAST: u64 = 64;
/// Two ends of line: the end of the rows of a region coded with MMR.
const END_OF_ROWS: [u8; 3] = [0x00, 0x10, 0x01];

/// The size of JBIG2 image `image`, of data `data`, and the pixels decoding it works on.
///
/// # Errors
/// [`Error::LimitExceeded`] for more than [`Limits::max_image_pixels`].
pub(crate) fn read(
    image: &Stream<'_>,
    data: &[u8],
    limits: &Limits,
) -> Result<Option<(u32, u32, u64)>> {
    let Ok(page) = Page::new_embedded(data, None, &DecodeSettings::default()) else {
        return Ok(None);
    };
    let (width, height) = (page.width(), page.height());
    let pixels = u64::from(width) * u64::from(height);
    let most = limits.max_image_pixels;
    let work = match regions(data) {
        _ if pixels > most => return Err(passed()),
        Some(regions) if regions <= pixels.saturating_mul(ORDINARY) => pixels,
        // Decoded a first time, as far as the bound.
        _ => measured(image, data, limits)?.max(pixels),
    };
    Ok(Some((width, height, work)))
}

fn passed() -> Error {
    Error::LimitExceeded {
        what: "max_image_pixels",
    }
}

/// The pixels decoding `data` works on, counted as it is decoded. hayro-ccitt looks at the cancel
/// handle at each row of a region coded with MMR, not after so many pixels: those regions are
/// decoded apart, each row counted as what it is, then the rest without their rows.
fn measured(image: &Stream<'_>, data: &[u8], limits: &Limits) -> Result<u64> {
    let (rest, rows) = match without_rows(data) {
        Some((rest, regions)) => (rest, rows_work(&regions, limits)?),
        None => (data.to_vec(), 0),
    };
    let checks = Arc::new(AtomicU64::new(0));
    let (seen, bounds) = (Arc::clone(&checks), *limits);
    let counted = move |checks: u64| checks.saturating_mul(BETWEEN_CHECKS).saturating_add(rows);
    let cancel = move || {
        let seen = seen.fetch_add(1, Ordering::Relaxed);
        counted(seen) > bounds.max_image_pixels || bounds.check_time().is_err()
    };
    let settings = DecodeSettings {
        cancel: Some(CancelHandle::new(cancel)),
        ..DecodeSettings::default()
    };
    let shared = limits.jbig2_globals(image)?;
    // What the decoder cannot read, the renderer cannot either.
    let shared = shared.map(|shared| Globals::new(&shared, &settings));
    if let Ok(shared) = shared.transpose()
        && let Ok(page) = Page::new_embedded(&rest, shared.as_ref(), &settings)
    {
        let _ = page.decode();
    }
    limits.check_time()?;
    let work = counted(checks.load(Ordering::Relaxed));
    if work > limits.max_image_pixels.saturating_add(BETWEEN_CHECKS) {
        return Err(passed());
    }
    Ok(work)
}

/// The pixels of the regions of `data`, when these are all they hold: coded by themselves, each
/// pixel once. `None` for anything else.
fn regions(data: &[u8]) -> Option<u64> {
    let mut rest = data;
    let mut pixels: u64 = 0;
    while !rest.is_empty() {
        let (kind, length) = segment(&mut rest)?;
        let body = rest.split_off(..length)?;
        match kind {
            // Immediate generic regions.
            38 | 39 => {
                let mut body = body;
                let (width, height) = (number(&mut body, 4)?, number(&mut body, 4)?);
                pixels = pixels.saturating_add(width.saturating_mul(height));
            }
            // The page, its end and that of a stripe, the end of the file, profiles, comments.
            48..=52 | 62 => {}
            _ => return None,
        }
    }
    Some(pixels)
}

/// A generic region coded with MMR: its width, its height and its rows.
struct Coded<'d> {
    width: u32,
    height: u32,
    rows: &'d [u8],
}

/// `data` with the regions coded with MMR that it draws left without rows, as large and drawn as
/// they were, and those regions. None when it has none, or a segment it cannot read.
fn without_rows(data: &[u8]) -> Option<(Vec<u8>, Vec<Coded<'_>>)> {
    let (mut out, mut regions) = (Vec::with_capacity(data.len()), Vec::new());
    let mut rest = data;
    while !rest.is_empty() {
        let before = rest;
        let (kind, length) = segment(&mut rest)?;
        let header = &before[..before.len() - rest.len()];
        let body = rest.split_off(..length)?;
        // Their size, where they go and how they are drawn, then how they are coded.
        let coded =
            matches!(kind, 36 | 38 | 39) && body.get(17).is_some_and(|flags| flags & 1 == 1);
        if !coded {
            out.extend_from_slice(header);
            out.extend_from_slice(body);
            continue;
        }
        let side = |at: usize| Some(u32::from_be_bytes(body.get(at..at + 4)?.try_into().ok()?));
        let (width, height) = (side(0)?, side(4)?);
        regions.push(Coded {
            width,
            height,
            rows: &body[18..],
        });
        let kept = [&body[..18], &END_OF_ROWS].concat();
        out.extend_from_slice(&header[..header.len() - 4]);
        out.extend_from_slice(&u32::try_from(kept.len()).ok()?.to_be_bytes());
        out.extend_from_slice(&kept);
    }
    (!regions.is_empty()).then_some((out, regions))
}

/// What decoding the rows of `regions` works on, in pixels.
///
/// # Errors
/// [`Error::LimitExceeded`] for more than [`Limits::max_image_pixels`].
fn rows_work(regions: &[Coded<'_>], limits: &Limits) -> Result<u64> {
    let checks = Arc::new(AtomicU64::new(0));
    let mut work: u64 = 0;
    for region in regions {
        checks.store(0, Ordering::Relaxed);
        let (seen, bounds) = (Arc::clone(&checks), *limits);
        // A check at each row.
        let row = u64::from(region.width).max(ROW_AT_LEAST);
        let before = work;
        let cancel = move || {
            let rows = seen.fetch_add(1, Ordering::Relaxed);
            before.saturating_add(rows.saturating_mul(row)) > bounds.max_image_pixels
                || bounds.check_time().is_err()
        };
        let settings = hayro_ccitt::DecodeSettings {
            columns: region.width,
            rows: region.height,
            end_of_block: true,
            end_of_line: false,
            rows_are_byte_aligned: false,
            encoding: hayro_ccitt::EncodingMode::Group4,
            strict: false,
            cancel: Some(hayro_ccitt::CancelHandle::new(cancel)),
        };
        let _ = hayro_ccitt::decode(region.rows, &mut Rows, &settings);
        limits.check_time()?;
        work = work.saturating_add(checks.load(Ordering::Relaxed).saturating_mul(row));
        if work > limits.max_image_pixels {
            return Err(passed());
        }
    }
    Ok(work)
}

/// Rows decoded, which only their number matters for.
struct Rows;

impl hayro_ccitt::Decoder for Rows {
    fn push_row(&mut self, _: &[u32]) {}
}

/// The type of the segment at the start of `rest` and the bytes of its data, which its header is
/// taken from (ISO/IEC 14492, 7.2).
fn segment(rest: &mut &[u8]) -> Option<(u64, usize)> {
    let segment = number(rest, 4)?;
    let flags = number(rest, 1)?;
    let referred = match number(rest, 1)? >> 5 {
        count @ 0..=4 => count,
        _ => return None,
    };
    let reference = match segment {
        0..=256 => 1,
        257..=65536 => 2,
        _ => 4,
    };
    for _ in 0..referred {
        number(rest, reference)?;
    }
    number(rest, if flags & 0x40 == 0 { 1 } else { 4 })?;
    let length = number(rest, 4)?;
    // A length not known is written as the largest, which no data have.
    Some((flags & 0x3f, usize::try_from(length).ok()?))
}

/// The number the first `bytes` of `rest` are.
fn number(rest: &mut &[u8], bytes: usize) -> Option<u64> {
    let taken = rest.split_off(..bytes)?;
    Some(
        taken
            .iter()
            .fold(0, |all, byte| (all << 8) | u64::from(*byte)),
    )
}
